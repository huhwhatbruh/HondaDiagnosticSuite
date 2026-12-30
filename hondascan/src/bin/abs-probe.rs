//! Read-only ABS, EPS and TPMS probe.
use hondascan::probes::abs_probe::Timing;

const USAGE: &str = "usage: abs-probe ADAPTER [--extended-timing] [--log FILE]
  ADAPTER             raw CAN adapter spec as for hondascan -a
  --extended-timing   wait up to 1.75 s for each physical session, ping and DID response in steps 2 and 4
  --log FILE          record diagnostic frames locally";

fn parse(args: &[String]) -> Result<(&str, Timing, Option<&str>), &'static str> {
    let mut args = args.iter().map(String::as_str);
    let spec = args.next().filter(|s| !s.is_empty() && !s.starts_with('-')).ok_or("expected an adapter")?;
    let mut timing = Timing::Standard;
    let mut log = None;
    while let Some(arg) = args.next() {
        match arg {
            "--extended-timing" if timing == Timing::Standard => timing = Timing::Extended,
            "--log" if log.is_none() => {
                let path = args.next().filter(|s| !s.is_empty() && !s.starts_with("--")).ok_or("expected a file after --log")?;
                log = Some(path);
            }
            _ => return Err("unknown or repeated option"),
        }
    }
    Ok((spec, timing, log))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("--help" | "-h")) {
        println!("{USAGE}");
        return;
    }
    let (spec, timing, log) = parse(&args).unwrap_or_else(|e| {
        eprintln!("{e}\n{USAGE}");
        std::process::exit(2);
    });
    match timing.run(spec, log, &mut std::io::stdout()) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_is_opt_in_and_independent_of_log_order() {
        for (args, expected) in [
            ("fake", (Timing::Standard, None)),
            ("fake --log frames", (Timing::Standard, Some("frames"))),
            ("fake --extended-timing", (Timing::Extended, None)),
            ("fake --extended-timing --log frames", (Timing::Extended, Some("frames"))),
            ("fake --log frames --extended-timing", (Timing::Extended, Some("frames"))),
        ] {
            let args: Vec<_> = args.split_whitespace().map(String::from).collect();
            let (spec, timing, log) = parse(&args).unwrap();
            assert_eq!(spec, "fake");
            assert_eq!((timing, log), expected);
        }
    }

    #[test]
    fn malformed_options_fail_before_opening_anything() {
        for args in ["", "--extended-timing", "fake --log", "fake --log --extended-timing", "fake --extended", "fake --extended-timing --extended-timing", "fake --log a --log b"] {
            assert!(parse(&args.split_whitespace().map(String::from).collect::<Vec<_>>()).is_err(), "{args}");
        }
    }
}

//! `drive-series FRAMES.LOG [--system CANFI] [--address 0E] [SYMBOL ...]`: a recording's data-list replies as a time series.
use hondascan::db::Database;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut frames, mut system, mut address, mut symbols) = (None, "CANFI".to_string(), 0x0Eu32, vec![]);
    let mut review = false;
    let mut save = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--review" => review = true,
            "--save-review" => { review = true; save = true; }
            "--system" => {
                i += 1;
                system = args.get(i).cloned().unwrap_or_default();
            }
            "--address" => {
                i += 1;
                address = args.get(i).and_then(|s| u8::from_str_radix(s.trim_start_matches("0x"), 16).ok())
                    .map(u32::from).unwrap_or_else(|| {
                        eprintln!("--address requires a hexadecimal ECU address");
                        std::process::exit(2);
                    });
            }
            a if frames.is_none() => frames = Some(a.to_string()),
            a => symbols.push(a.to_string()),
        }
        i += 1;
    }
    let Some(frames) = frames else {
        eprintln!("usage: drive-series FRAMES.LOG [--address 0E] [--review | --save-review | --system CANFI SYMBOL ...]");
        std::process::exit(2);
    };
    let db = match Database::open(None) {
        Ok(d) => Arc::new(d),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    let result = if review {
        if system != "CANFI" || !symbols.is_empty() {
            eprintln!("--review takes CANFI data and no symbol list");
            std::process::exit(2);
        }
        if save {
            hondascan::probes::drive_series::save_review(&frames, db, address)
        } else {
            hondascan::probes::drive_series::review(&frames, db, address)
        }
    } else {
        hondascan::probes::drive_series::series(&frames, db, &system, address, &symbols)
    };
    match result {
        Ok(text) => print!("{text}"),
        Err(e) => {
            eprintln!("error: {frames}: {e}");
            std::process::exit(2);
        }
    }
}

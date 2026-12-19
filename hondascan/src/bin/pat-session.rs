//! `pat-session PORT [--ppid LIST] [--info72 PPID:PSN:BYTES[,..]] [--all] [--iso9141-init] [--baud N] [--cycles N]
//! [--interval-ms MS] [--log FILE] [--json] [-h|--help]`: read-only PAT INFO71/INFO72 probe over a serial K-line
//! cable (see probes/pat_session.rs).
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = hondascan::probes::pat_session::run(&args, &mut std::io::stdout()) {
        eprintln!("error: {e}");
        std::process::exit(2);
    }
}

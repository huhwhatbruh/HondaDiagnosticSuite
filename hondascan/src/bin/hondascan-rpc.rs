//! The desktop app's backend: JSON lines on stdin and stdout (rpc.rs).
//! With HONDASCAN_PHONE=addr:port it also serves the phone gateway (phone.rs).
use std::io::{BufReader, Write};
use std::sync::{Arc, Mutex};

fn compare(path: &std::path::Path) -> Result<(), String> {
    let db = Arc::new(hondascan::db::Database::open(None)?);
    let report = hondascan::probes::drive_series::compare(path, db).map_err(|e| e.to_string())?;
    serde_json::to_writer(std::io::stdout().lock(), &report).map_err(|e| e.to_string())
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == "--compare-drive") {
        let Some(path) = args.next() else { eprintln!("Missing drive log"); std::process::exit(2) };
        if let Err(e) = compare(std::path::Path::new(&path)) {
            eprintln!("{e}");
            std::process::exit(2);
        }
        return;
    }
    let out: Arc<Mutex<dyn Write + Send>> = Arc::new(Mutex::new(std::io::stdout()));
    let result = hondascan::phone::from_env(Box::new(BufReader::new(std::io::stdin())), out).and_then(|(inp, out)| hondascan::rpc::serve(inp, out, None, None));
    if let Err(e) = result {
        eprintln!("hondascan-rpc: {e}");
        std::process::exit(2);
    }
}

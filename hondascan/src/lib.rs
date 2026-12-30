pub mod abssim;
pub mod actservice;
pub mod actuator;
pub mod actuatorrun;
pub mod alerts;
pub mod audit;
pub mod backup;
#[cfg(target_os = "linux")]
pub mod ble;
#[cfg(unix)]
pub mod bonjour;
pub mod big;
pub mod cli;
pub mod cvtsim;
pub mod db;
pub mod dbcrypt;
pub mod diagh;
pub mod diagh_dtc;
pub mod edpssim;
pub mod epbpad;
pub mod epssim;
pub mod handback;
pub mod errlog;
pub mod hexfmt;
pub mod history;
pub mod honda;
pub mod ident;
pub mod idascam;
pub mod immobi;
pub mod immobirun;
pub mod immobisim;
pub mod journal;
pub mod kwp;
pub mod klineservice;
pub mod livedata;
pub mod localtime;
pub mod maintenance;
pub mod mapbaseline;
pub mod condition;
pub mod inference;
pub mod maps;
pub mod memory;
pub mod memservice;
pub mod monitor;
pub mod obd9141;
pub mod pat;
pub mod ramwatch;
pub mod phone;
mod power;
pub mod preflight;
pub mod probes;
pub mod recorder;
pub mod report;
pub mod rpc;
pub mod scfl;
pub mod scflsim;
pub mod seedkey;
pub mod selfcheck;
pub mod selftests;
pub mod share;
pub mod service;
mod service_demo;
mod service_check;
mod service_signals;
pub mod signalhelp;
pub mod sim;
pub mod simcapture;
pub mod simdrive;
pub mod store;
pub mod transport;
pub mod trip;
pub mod twin;
pub mod uds;
pub mod value;
pub mod write;
pub mod writerun;
pub mod writeservice;

/// A data file the program needs (the database, the GD101 driver source, the recorded-car profiles): the one packaged next to the
/// executable if there is one (hondascan-gui/src/bin/package.rs lays it out so), else the copy in this crate's source tree.
/// The source-tree fallback never fires in a real package (everything ships beside the executable), but it would
/// otherwise bake this machine's absolute build path into the shipped binary as a string literal — `env!()` is a
/// compile-time literal, so `remap-path-prefix` (which only rewrites compiler-diagnostic paths) does not touch it.
/// `package.rs` builds with `--cfg hondascan_packaged` to drop it instead.
pub fn resource(name: &str) -> std::path::PathBuf {
    // beside the executables, or in a macOS app's Contents/Resources (its executables are in Contents/MacOS)
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    let found = dir.and_then(|d| [d.join(name), d.join("../Resources").join(name)].into_iter().find(|p| p.exists()));
    found.unwrap_or_else(|| dev_source_dir().join(name))
}

#[cfg(hondascan_packaged)]
fn dev_source_dir() -> std::path::PathBuf {
    std::path::PathBuf::new() // never reached in a packaged build; see resource() above
}

#[cfg(not(hondascan_packaged))]
fn dev_source_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).into()
}

//! Runs QML test cases in Qt's own `qmltestrunner`: every file of `qml/` as the module `com.hondascan.app`, with a stand-in
//! `AppModel` in place of the Rust one. For behaviour only a QML run shows (`topbar_test`, `hold_test`). Needs the
//! `qmltestrunner` of the Qt the app is built with (`qmake -query QT_INSTALL_BINS`) and its QtTest module.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the build's Qt keeps its tools.
fn qt_runner() -> PathBuf {
    let qmakes = std::env::var("QMAKE").ok().into_iter().chain(["qmake6".to_string(), "qmake".to_string()]);
    for qmake in qmakes {
        let Ok(out) = Command::new(&qmake).args(["-query", "QT_INSTALL_BINS"]).output() else { continue };
        let runner = Path::new(String::from_utf8_lossy(&out.stdout).trim()).join(if cfg!(windows) { "qmltestrunner.exe" } else { "qmltestrunner" });
        if out.status.success() && runner.is_file() {
            return runner;
        }
    }
    panic!("no qmltestrunner beside Qt's tools (set QMAKE to the qmake of the Qt the app is built with)");
}

/// Run `cases` in `qmltestrunner` with every file of `qml/` as the module `com.hondascan.app` and `app_model` standing in for
/// the Rust `AppModel`; panics with the runner's output when a case fails.
pub(crate) fn run(name: &str, app_model: &str, cases_qml: &str) {
    let dir = std::env::temp_dir().join(format!("hondascan-gui-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let module = dir.join("com/hondascan/app");
    fs::create_dir_all(&module).unwrap();
    let mut qmldir = "module com.hondascan.app\nsingleton AppModel 1.0 AppModel.qml\n".to_string();
    for entry in fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/qml")).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let Some(name) = file.strip_suffix(".qml") else { continue };
        fs::copy(&path, module.join(&file)).unwrap();
        qmldir += &format!("{}{name} 1.0 {file}\n", if name == "Theme" { "singleton " } else { "" });
    }
    fs::write(module.join("qmldir"), qmldir).unwrap();
    fs::write(module.join("AppModel.qml"), app_model).unwrap();
    let cases = dir.join(format!("tst_{name}.qml"));
    fs::write(&cases, cases_qml).unwrap();
    let out = Command::new(qt_runner())
        .arg("-import").arg(&dir).arg("-input").arg(&cases).args(["-o", "-,txt"])
        .env("QT_QPA_PLATFORM", "offscreen").env("QT_FORCE_STDERR_LOGGING", "1").env("QML_DISABLE_DISK_CACHE", "1")
        .output().expect("qmltestrunner starts");
    let _ = fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

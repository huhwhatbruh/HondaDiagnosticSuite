# Contributing

Thanks for helping. The most useful contribution is still **a report from a car that has not been tried**: run a scan and a
code read, then open a [vehicle report](../../issues/new?template=vehicle_report.md). The wiki page
[Contributing a vehicle](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Contributing-a-Vehicle) says how.

## Before you change code

- **What can be sent to a car is allowlisted, and that is a promise.** The client refuses everything except a short allowlist of
  services, and the ones that change something need a confirmation. A change that widens what can be sent to a car needs an
  issue first, and will not be merged without a plan for checking it on a simulator that is at least as strict as the real ECU.
- **Nothing private in a pull request.** No VINs, no captures from your own car, no personal paths. A capture can be turned into a
  shareable simulator profile with `profile-from-capture ... --vin 00000000000000000`.
- **Say how you checked it.** The project's habit is to test against Honda's own code by execution rather than against
  expectations written by hand. If your change touches a converter, a rule or a decoder, say which check you ran.
- **One change per pull request.** A message that says what changed and why; keep unrelated formatting out of it.

## Layout

`hondascan/` is the Rust core: the `hondascan` command line, the `hondascan-rpc` backend and the library (database,
protocols, adapters, simulator, safety, audit). `hondascan-gui/` is the Qt 6 / QML desktop app; it talks to `hondascan-rpc`
over JSON lines and adds no diagnostics of its own. `docs/ARCHITECTURE.md` has the crate and module map and where each
kind of change belongs.

## Build and check

You need `rustup` (it installs the Rust version pinned in `rust-toolchain.toml`) and, for the GODIAG GD101's J2534 mode, a C
compiler. The vehicle database is in the repository.

```
cd hondascan
cargo run --release --bin hondascan -- -a sim scan   # the simulated car, no hardware needed
cargo test
cargo clippy --all-targets -- -D warnings
```

For the desktop app you also need **Qt 6.6 or newer** with its QML modules, and `qmake6` on `PATH` (the release is built
with Qt 6.8.3; on Debian/Ubuntu the distribution's Qt 6 packages or the official Qt installer both work, set `QMAKE` if your
qmake is somewhere else). From the repository root, build the RPC backend beside the desktop executable.

```
cargo build --manifest-path hondascan/Cargo.toml --release --target-dir target --bin hondascan-rpc
cargo run --manifest-path hondascan-gui/Cargo.toml --release --target-dir target
cd hondascan-gui
cargo test
cargo clippy --all-targets -- -D warnings
```

`cargo test` in the public tree runs the unit tests inside the crates. The larger end-to-end suite and the recorded-car
fixtures stay outside the public tree because they contain a real car's data; `hondascan -a sim scan`, plus the commands you
touched against `-a sim` (`scan`, `dtc`, `live`, `condition`, `selfcheck`), is the quick check that the simulator path works.
The GUI's front end is under active change, so open an issue before a large GUI pull request.

## Pull requests

There is no automatic CI, so the checks above run on your machine; please paste the result of `cargo test` and `cargo clippy`
in the description. A change to a protocol, a write path or the database must name its source (a firmware address, an HDS
function, a database table) in the module comment, as the existing code does.

## Conduct

Be kind and be specific. See [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md); security matters go through
[SECURITY.md](SECURITY.md), not a public issue.

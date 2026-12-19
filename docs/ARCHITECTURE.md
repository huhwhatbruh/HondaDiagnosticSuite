# Architecture

Two Rust crates, one Qt/QML front end, one vehicle database. Everything that decides what goes on the diagnostic bus lives
in `hondascan/`; the desktop app renders what the backend reports and adds no diagnostics of its own.

## Crates and binaries

| Path | What it is |
|---|---|
| `hondascan/` | The core library and its binaries: `hondascan` (command line), `hondascan-rpc` (JSON-lines backend for the desktop app), `build-db` (builds the database from the maintainer's private research CSVs), `hondascan-model` (the rule/converter model used by the project's differential checks), `profile-from-capture`, and the protocol probe tools |
| `hondascan-gui/` | The Qt 6 / QML desktop app (`hondascan-gui`): Rust logic in `src/` (cxx-qt bridge in `src/model.rs`), screens in `qml/` |
| `hondascan-gui/package/` | The packager that lays out an archive: executables, bundled Qt, database copy, udev rule, README, `VERSION` |
| `rust-toolchain.toml` | The Rust version the release is built and checked with |

Each crate is its own cargo workspace with its own `Cargo.lock`.

## Data flow

```
hondascan-gui  --JSON lines over stdin/stdout-->  hondascan-rpc
                                                      |
                                              service layer (service.rs, live data, history, writes, ...)
                                                      |
                                              transport layer (transport/)
                                                      |
                                     adapter: SocketCAN, slcan, serial, ELM327, J2534, M-VCI, sim, replay
                                                      |
                                                 the car / simulated car
```

- `hondascan/src/rpc.rs` is the method table the desktop app uses (`scan`, `dtcs`, `live`, `condition`, `write_functions`, `write_run`, `write_cancel`, ...).
- `hondascan/src/cli.rs` is the command-line front end; it calls the same library functions.
- `hondascan/src/transport/` holds the physical links: `socketcan.rs`, `can.rs`, `serial.rs`, `elm327.rs`, `elm_link.rs` /
  `elm_kline.rs`, `j2534.rs` (loads any vendor J2534 library; the GD101's native driver is `drivers/gd101_j2534.c`),
  `mvci.rs`, `isotp.rs`, `replay.rs`.
- `hondascan/src/uds.rs` is the UDS client (ISO 14229 over ISO-TP) with the service allowlist. `kwp.rs` and `obd9141.rs` cover
  K-line ISO 14230 / ISO 9141-2; `diagh.rs`, `pat.rs`, `immobi.rs`, `immobirun.rs`, `immobisim.rs` and `diagh_dtc.rs` hold the
  older Honda DIAG-H probe, read-only PAT decoder and offline immobilizer runner/simulator. `j2534.rs` also carries a J2534-2
  `HONDA_DIAGH` (0x800B) link for DIAG-H row 17.
- `sim.rs`, `simcapture.rs`, `simdrive.rs`, `cvtsim.rs` and the fakes are the simulated car and replay paths. They are
  deliberately stricter than the hardware (SocketCAN-like filtering, a 10-frame transmit queue, the ELM327's timeout, the
  ECU's refusal rules).

## Safety layering

Reads are the default. Anything that changes the car is a separate, narrow path:

- `hondascan/src/uds.rs` refuses any service or routine outside the allowlist before anything reaches the transport.
- Each write/actuator function is allowlisted per system and function and carries its own policy (`MemoryPolicy`,
  `IoPolicy`, `WritePolicy`) and Runner: `actuator.rs` / `actuatorrun.rs` / `actservice.rs`,
  `write.rs` / `writerun.rs` / `writeservice.rs`, `memory.rs` / `memservice.rs`.
- Every write carries `confirm: true`, a VIN match (`F190`), the conditions Honda's own tool checks (stationary, battery
  voltage, ignition/session state) and a time limit; control is handed back on success, error or disconnect.
- `audit.rs` writes an append-only JSON-lines record under the hondascan home (`audit/writes.jsonl`) and fsyncs the attempt
  before a frame goes out. `handback.rs` records an in-flight operation and, after a crash or killed process, re-verifies the
  VIN and the allowlist before handing control back.
- `preflight.rs` checks whether the adapter is simulated, the VIN matches and core CAN systems answered; `selfcheck.rs` runs
  the installation self-check (database, writable directories, bundled driver, serial ports, udev rule, compiler and any
  pending operation).

## Database

- `hondascan/data/hondascan.db` is the vehicle database: systems, ECU identifiers, trouble codes with Honda's description
  and help text, live signal definitions and converters, discovery rules and HDS tables. `hondascan/src/db.rs` opens it;
  `build-db` builds it; the schema and builders are in `hondascan/src/bin/build-db.rs` and `src/db.rs`.
- The released archives carry an encrypted copy (`dbcrypt.rs`; encryption is for integrity and packaging, not secrecy) and
  `release-key.txt` in the source opens it. The database is derived from Honda's diagnostic data and included for
  interoperability; the GPL covers the code, not Honda's rights in the original data.

## Verification

- **Vendor-differential checks** (outside this public tree, in the research workspace): the HDS `.umf` bytecode is
  decompiled and every in-scope function is run next to Honda's own interpreter; the unit converters and discovery rules are
  run against Honda's own code. The numbers are in the README.
- **In-tree tests:** unit tests inside the crates (`cargo test`), plus from the private workspace the integration suite with
  strict fakes and the frozen golden fixtures. The public tree keeps the simulator so every command can be exercised without
  a car: `hondascan -a sim scan`.
- **Release checks:** the release pipeline runs `cargo clippy --all-targets -- -D warnings` and the test suite for both
  crates and the packager, exports the public tree with a leak check, builds the archives in containers, and verifies the
  archives (hash, glibc ceiling, no private data, the simulated scan and a simulated `clear`). There is no CI; the pipeline is a
  script (`release.py`) run on the maintainer's machine before every release.

## Where to change what

| Change | Where |
|---|---|
| A new adapter or transport | `hondascan/src/transport/` (and `hondascan/src/cli.rs` / `hondascan-gui/src/adapters.rs` for selection) |
| A diagnostic service, decoder or DTC rule | `hondascan/src/uds.rs`, `kwp.rs`, `diagh*.rs`, `honda.rs`, `ident.rs` |
| A signal, converter, code text or discovery rule | the database (`hondascan/data/hondascan.db`) and `hondascan/src/db.rs`; attributes/converter logic in `value.rs` and `honda.rs` |
| A write or actuator function | the matching `*run.rs` / `*service.rs` pair, plus its fake in `sim.rs` and tests |
| A live-data screen or card | `hondascan-gui/src/*.rs` (state) and `hondascan-gui/qml/*.qml` (view); the bridge is `hondascan-gui/src/model.rs` |
| An archive layout or bundled file | `hondascan-gui/package/src/bin/package.rs` |
| Public documentation or release text | this repo's `public-export/overlay/` (in the maintainer's tree); the public repo is generated from it |

## Comments in the code

Module headers (`//!`) carry the design rationale and, for protocol facts, the source (firmware address, HDS function or
database table). Keep them current when changing behaviour; see `CONTRIBUTING.md`.

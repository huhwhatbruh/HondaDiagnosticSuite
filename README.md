# Honda Diagnostic Suite

[![Latest release](https://img.shields.io/github/v/release/huhwhatbruh/HondaDiagnosticSuite?color=e11d2e)](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases)
[![Downloads](https://img.shields.io/github/downloads/huhwhatbruh/HondaDiagnosticSuite/total)](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%20%7C%20macOS-informational)](#download)

**A dealer-level Honda diagnostic tool, built from Honda's own diagnostic data and checked against Honda's own code. Free and open source.**

HDS is the software Honda dealers use. It only runs on Windows. This tool reads and talks to the control units your Honda answers on, from
a cheap USB adapter, natively on Linux, Windows and macOS: no Wine, no subscription, no dealer software.

![Honda Diagnostic Suite desktop app: Overview](docs/screenshots/overview.png)

> **Every Honda is supported.** The scanner finds the control units a car answers on instead of checking a list of models, so any
> Honda that speaks the protocols it covers works. The tested list only records the cars it has actually been run on so far
> (confirmed on a 2015 Accord, K24W1, CVT), and every report improves it:
> **[open a vehicle report](../../issues/new?template=vehicle_report.md)** · [Supported vehicles](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Supported-Vehicles)

[Download v0.12.0](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/tag/v0.12.0) · [Getting started](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Getting-Started) · [Supported vehicles](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Supported-Vehicles) · [Adapters](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Adapters) · [FAQ](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/FAQ)

## What it does

- **Finds the car's control units, not just the emissions computer.** It asks for them the way Honda's own tool does, in under a
  second, and runs Honda's own rule program to name them. 182 systems are catalogued; what answers depends on the car (see
  [Supported vehicles](#supported-vehicles)).
- **36,000 of Honda's own trouble codes** with Honda's descriptions and repair-help text, not just the standard P-codes.
  Stored, pending and history codes, freeze frame, emissions readiness. `hondascan dtc` also prints the possible causes and
  details from Honda's help for each code under its description.
- **Live data a generic reader never shows.** Misfires counted per cylinder, knock retard in degrees, the valve-timing angle,
  fuel-learning trims, the CVT's shift state: 25,833 signal definitions, each converted with Honda's own formula. Gauges, plus an
  engine-map view built from what the car reports as you drive.
- **Every drive recorded.** Codes that came and went, fuel economy, misfires, knock, a health report against a saved baseline,
  export to JSON and a `.tar.gz` backup.
- **Performance screen.** 0-30, 0-60, 30-50 and 50-70 mph, eighth and quarter mile, 60-0 braking, a g-meter and a power estimate
  from airflow while the car is moving under load (idle and coasting show `—`, not idle airflow power). Runs start and stop by
  themselves; closed road or track only. Checked on the simulator, not yet on a car.
- **Native Linux.** The GODIAG GD101 in J2534 mode runs through a small C driver written for this project. SocketCAN, slcan,
  J2534, ELM327, XHorse M-VCI and clones are supported too.
- **Offline digital twin.** A stateful simulated 2015 Accord (engine/CVT, SRS, meter) is selectable as `sim:accord2015-twin`
  and can be driven from the `hondascan-twin` JSON-lines console: ignition, throttle, brake, gear and a shared K24W1/CVT plant
  update live-data values for the simulated bus.
- **Phone gateway.** The backend can answer a phone over Wi-Fi or Bluetooth; it is off by default and the phone app is not
  published. Read [Safety](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Safety#the-phone-gateway) first.

## Download

**[Latest release](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/tag/v0.12.0)** — every archive has a `.sha256` file beside it.

| Platform | Archive | Notes |
|---|---|---|
| Linux x86_64 | [`hondascan-0.12.0-linux-x86_64.tar.gz`](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/download/v0.12.0/hondascan-0.12.0-linux-x86_64.tar.gz) | Any Linux with glibc 2.35 or newer (`ldd --version`). Desktop app, `hondascan-rpc` and `hondascan` in one folder |
| Windows 64-bit | [`hondascan-0.12.0-windows-x86_64.zip`](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/download/v0.12.0/hondascan-0.12.0-windows-x86_64.zip) | Windows 10/11; desktop app (`hondascan-gui.exe`), CLI and Qt. **64-bit J2534 DLLs only** |
| Windows 32-bit | [`hondascan-0.12.0-windows-i686.zip`](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/download/v0.12.0/hondascan-0.12.0-windows-i686.zip) | Command line only, for **32-bit J2534 DLLs** (Qt 6 has no 32-bit Windows build) |
| macOS (Apple silicon) | `hondascan-<version>-macos.tar.gz` in the 0.8.2 release (the last macOS archive) | macOS 12+, `Hondascan.app`. Has run on Macs with ELM327 and XHorse M-VCI by users' reports. Signed ad hoc, not notarized: right-click the app, choose Open the first time |

**Windows:** the `.exe` files are not code-signed, so if SmartScreen warns choose **More info**, then **Run anyway**. **Linux:** copy
the udev rule and, for the GD101's J2534 mode, install a C compiler once — both are in
[Getting started](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Getting-Started).

### Quick start

```
tar xzf hondascan-0.12.0-linux-x86_64.tar.gz && cd hondascan-0.12.0-linux-x86_64
./hondascan -a sim scan                    # no car: the built-in simulated one
./hondascan -a socketcan:can0 scan         # on the car: find the control units
./hondascan -a socketcan:can0 dtc          # trouble codes, every system
./hondascan -a socketcan:can0 live PGM-FI  # live engine values with units
```

On Windows, unzip and run `hondascan-gui.exe` for the desktop app, or `hondascan.exe -a elm:COM5 scan` in a terminal. The desktop
app wraps the same scanner. Adapter names and set-up: [Adapters](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Adapters);
per-OS install steps and troubleshooting: [Getting started](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Getting-Started).

## Supported vehicles

Every Honda is supported: the scanner finds the control units a car answers on, so it is not limited to the models below. The
table records only the cars it has actually been run on; a car that is not listed is **untested, not unsupported**.

| Vehicle | Adapter | What works | Status |
|---|---|---|---|
| 2015 Honda Accord 2.4 L (K24W1), CVT | GODIAG GD101, J2534 | Engine/CVT, SRS, instrument cluster; codes, freeze frame, readiness, live data, recorded drives | **Confirmed** |
| 2014 Honda Odyssey 3.5 L V6 | GODIAG GD101, J2534 | Engine, transmission, ACM, airbags, camera; ABS/VSA, power steering and meter did not answer | Partial |
| 2015 Accord · 2015 Fit (JDM) · 2018 CR-V · 2018 Fit/Jazz · 2020 Clarity Fuel Cell · 2022 Civic · 2021 Civic | ELM327 (macOS/Linux/Windows), XHorse M-VCI (macOS/Linux), GODIAG GD101 | Engine, ABS, power steering, airbags, meter, gateway and more (Clarity: fuel-cell controllers; 2021 Civic: after the ELM327 retry); codes and live data (2015 Fit: ABS/VSA did not answer) | Reported |
| 2019 Civic Sport Plus 1.5 | ELM327 (Bluetooth) | Some data read; an ELM327 reply fix landed after that report and has not been re-tested | Partial |

"Confirmed" means it was run on a real car and the results were checked; "Reported" is a user report whose values have not been
checked; "Partial" means some systems answered and others did not. The table is the tested list so far, not the limit of what is
supported. Details, per-car notes and how to add yours:
[Supported vehicles](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Supported-Vehicles).

## Adapters

| Adapter | `-a` | Status |
|---|---|---|
| GODIAG GD101, J2534 mode | `gd101-j2534` | **Confirmed on a car** (Linux; Windows uses GODIAG's driver) |
| XHorse M-VCI (Mini-VCI) | `mvci` | Run on cars by contributors on macOS and Linux (clone); Windows not tried |
| ELM327 / OBDLink and clones | `elm:/dev/ttyUSB0` | Reported on several cars; clones vary |
| Any SAE J2534 pass-through | `j2534:LIB`, `j2534:NAME` | Supported; 64-bit DLLs with the 64-bit archive, 32-bit with the 32-bit one |
| SocketCAN / slcan | `socketcan:can0`, `slcan:DEV` | Supported; tested on the simulator |
| Generic OBD-II on K-line (older cars) | `elm-obd:PORT` | Tested on the simulator only |

Honda's own K-line (ISO 14230) and older DIAG-H links are in the source and simulator only; 113 of Honda's 182 systems use those
older links. A read-only probe for PAT (A/T, DIAG-H row 133) decodes the EAT-P018 packets and the observed ATF temperature
packet (PPID `0x21`) from captured frames (INFO71/INFO72 reads, a derived gear selector summary and 0x21 vehicle speed, and
a Linux/Windows (not macOS) `--iso9141-init` 5-baud slow init option for VAG KKL cables), and
`hondascan immobi` speaks DIAG-H to the immobilizer/key functions; both have
only run against fakes/captures, never on a car. Details: [Adapters](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Adapters).

## Safety and trust

- **Checked by execution against Honda's own code, not against expectations written by hand.** The diagnostic bytecode was
  decompiled and run next to Honda's own interpreter: 9,660 functions compared on 127,313 inputs, 0 mismatches. All 3,607 unit
  converters were run against Honda's conversion code: 67,553 runs, 0 mismatches. The wire layer was read from the adapter
  firmware, not guessed from captures.
- **Allowlisted.** The client sends a short list of diagnostic services and refuses everything else inside the program — never to
  "every control unit at once". The functions that change something (clearing codes, four actuator tests, fourteen writing functions)
  each need a confirmation, the car's VIN and the conditions Honda's own tool checks. The immobilizer/key functions also
  require confirmation and the car's VIN, and the public source has no seed/key calculation for them. **Only clearing codes
  has run on a real car**; the actuator tests, writing functions and immobilizer writes have never been run on one, so do
  not use them on yours. A clear removes the
  stored code, not the cause: if the fault is still present the module can set it again at once, and the command line
  re-reads the system right after a clear to tell you whether it came back. Details:
  [Safety](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Safety).
- **Private by default.** Nothing leaves your computer unless you choose to send a short, controlled report when something goes
  wrong; what it holds and what it never holds is in
  [Privacy](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Privacy).
- **Open source.** GPL-3.0-or-later, with the vehicle database included, so a clean clone builds and runs.

## Status

| | |
|---|---|
| **Works on a real car** | Scan of engine/CVT, SRS and instrument cluster; trouble codes, live data, freeze frame, emissions readiness, recorded drives, health report, JSON export, `.tar.gz` backup; clearing trouble codes. Confirmed on a 2015 Accord with the GD101 in J2534 mode; ELM327 and M-VCI reports on other cars |
| **Simulator only** | SocketCAN, slcan, K-line (ISO 14230), the four actuator tests and fourteen writing functions, the phone gateway |
| **Not covered** | ABS and power steering stay silent on the confirmed car (they answered on a 2015 Accord over ELM327 in a user report). 113 of 182 systems use K-line or Honda's older protocol; DIAG-H has a session probe and a read-only PAT (A/T) INFO71/INFO72 probe, both fake-tested only. This PCM refuses memory reads, so engine maps come from live data. Reflash is not built; immobilizer/key functions are source-only and fake-tested (the public source carries no seed/key calculation), and have never run on a car. Both Windows builds have run on a real Windows machine, one against a car; macOS reports exist; Linux is the best-tested |

## How it got here

I took HDS apart piece by piece, without installing Windows.

- **Honda's diagnostic logic is bytecode.** I wrote a decompiler for it: 139 modules, 10,021 functions, no opcode left undecoded.
  Every in-scope function was run next to Honda's own interpreter on 127,313 inputs. **9,660 compared, 0 mismatches.**
- **All 3,607 unit converters were run against Honda's own conversion code**: 67,553 runs, 0 mismatches.
- **The bus was read from the interface's firmware** with a disassembler (addressing, ISO-TP framing, bit rate, CAN address
  table), not guessed from captures.
- **The GD101's Windows driver was traced** and rewritten as a Linux J2534 library, tested against a fake that has the real
  device's 10-frame transmit queue.
- **The simulators are stricter than the hardware**, so bugs show up on the bench and not on your car.

Longer version, with field notes from the car: [How it was built](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/How-It-Was-Built).

## Screenshots

From the simulated car:

| | |
|---|---|
| ![Trouble codes](docs/screenshots/codes.png) | ![Live data](docs/screenshots/live.png) |
| Trouble codes with Honda's descriptions | Live engine data with units |

## Build from source

With `rustup` (it installs the version pinned in `rust-toolchain.toml`):

```
cd hondascan && cargo run --release --bin hondascan -- -a sim scan   # scanner, against the simulated car
cd hondascan-gui && cargo run --release                              # desktop app: Qt 6.6+ and qmake6 (release uses Qt 6.8.3)
```

To record your own car, run any command with `--log capture.log`; `profile-from-capture` turns the capture into a shareable
simulator profile and replaces your VIN: [Contributing a vehicle](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Contributing-a-Vehicle).
Checks, layout and how the pieces fit: [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Help wanted

- **More Hondas tested, any adapter.** A scan and a code read is already valuable: [Contributing a vehicle](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Contributing-a-Vehicle).
- **Windows testing.** Both builds have run on a real Windows, one against a car. A scan and a code read with the adapter you have, especially a 32-bit J2534 DLL with the 32-bit build, tells us what is left.
- **macOS.** The macOS archive has run on Macs with an XHorse M-VCI and with ELM327 adapters, as reported by the people who ran it. More reports are welcome.
- **Bugs and ideas:** the [issue tracker](../../issues) and [Discussions](../../discussions).

## Contributors

- [@Oddiesea](https://github.com/Oddiesea): macOS serial-port listing and the XHorse M-VCI adapter (`mvci:`), tested on a 2018 Fit/Jazz.
- [@JeremieConstant](https://github.com/JeremieConstant): the M-VCI firmware version in `hondascan adapter`, and simulator profiles from `--log` captures, tested on a 2011 CR-Z.

## License and disclaimer

Source: [GPL-3.0-or-later](LICENSE). The vehicle database is derived from Honda's diagnostic data and included for interoperability;
the GPL covers this project's code, not Honda's rights in the original. `hondascan/release-key.txt` opens the release's encrypted copy
of the same database. The binary releases are built from this source and carry the same license.

Independent project, **not affiliated with or endorsed by Honda Motor Co.** "Honda" and "HDS" are trademarks of their owners.
Provided as is, without warranty. Use it on your own vehicle, at your own risk.

*We all have a right to repair. Nothing on a car should be proprietary.*

# Honda Diagnostic Suite

[![Latest release](https://img.shields.io/github/v/release/huhwhatbruh/HondaDiagnosticSuite?color=e11d2e)](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases)
[![Downloads](https://img.shields.io/github/downloads/huhwhatbruh/HondaDiagnosticSuite/total)](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%20%7C%20macOS-informational)](#download)

**A dealer-level Honda diagnostic tool, built from Honda's own diagnostic data and checked against Honda's own code. Free and open source.**

HDS is the software Honda dealers use. It only runs on Windows. This tool reads and talks to the control units your Honda answers on, from
a cheap USB adapter, natively on Linux, Windows and macOS: no Wine, no subscription, no dealer software.

![Honda Diagnostic Suite desktop app: Overview](docs/screenshots/overview.png)

> **Your Honda can work even if it isn’t listed.** The scanner asks the car which control units respond.
> Coverage depends on the car, its diagnostic protocols and the adapter.
> [See verified results](#verified-vehicles) · [Submit a vehicle report](../../issues/new?template=vehicle_report.md)

[Download v0.18.0](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/tag/v0.18.0) · [Getting started](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Getting-Started) · [Verified Vehicles](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Verified-Vehicles) · [Adapters](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Adapters) · [FAQ](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/FAQ)

## What it does

- **Finds the car's control units, not just the emissions computer.** It asks for them the way Honda's own tool does, in under a
  second, and runs Honda's own rule program to name them. 182 systems are catalogued; what answers depends on the car (see
  [Verified Vehicles](#verified-vehicles)).
- **36,000 of Honda's own trouble codes** with Honda's descriptions and repair-help text, not just the standard P-codes.
  Stored, pending and history codes, freeze frame, emissions readiness. `hondascan dtc` also prints the possible causes and
  details from Honda's help for each code under its description.
- **Live data a generic reader never shows.** Misfires counted per cylinder, knock retard in degrees, the valve-timing angle,
  fuel-learning trims, the CVT's shift state: 25,833 signal definitions, each converted with Honda's own formula. Gauges, plus an
  engine-map view built from what the car reports as you drive.
- **Every drive recorded.** Codes that came and went, fuel economy, misfires, knock, a health report against a saved baseline,
  export to JSON and a `.tar.gz` backup.
- **Display units.** Choose Imperial (default) or Metric in the sidebar. The app remembers the choice. Metric shows km/h, °C, bar, kW, N·m and L/100 km. Saved reports retain their original units.
- **Performance screen.** Timed runs include 0–60 mph and the quarter mile in Imperial or 0–100 km/h and 400 m in Metric. Switching units cancels active runs. Closed road or track only. Live engine speed, road speed, temperatures and acceleration, with power and torque estimates from airflow under load.
- **Native Linux.** The GODIAG GD101 in J2534 mode runs through a small C driver written for this project. SocketCAN, slcan,
  J2534, ELM327, XHorse M-VCI and clones are supported too.
- **Offline digital twin.** A stateful simulated car (engine/CVT, SRS, meter) is selectable as `sim:accord2015-twin`
  and can be driven from the `hondascan-twin` JSON-lines console: ignition, throttle, brake, gear and a shared engine/CVT plant
  update live-data values for the simulated bus.
- **Phone gateway.** The backend can answer a phone over Wi-Fi or Bluetooth; it is off by default and the phone app is not
  published. Read [Safety](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Safety#the-phone-gateway) first.

### Reading learning and equipment signals

Choose **Explore offline service examples** on the welcome
screen or run `hondascan service-demo`. Select a service and a sample to compare how
HDS decisions depend on the readings. These examples use synthetic values and send
no vehicle requests. They cannot establish that a reset, learn or alignment succeeded.

The **Check supplied readings offline** field accepts the same input as
`hondascan service-check`. Edit the sample in the selected group. Use only the requested
values, without identifiers or full logs. Examples for the command line follow.

```sh
hondascan service-check reset declined P 0 0
hondascan service-check throttle P 800 0
hondascan service-check cvt 90 32 65 130 200 0
hondascan service-check camera dynamic 540060AA
hondascan service-check hood '?' 3 0
hondascan service-check pat 05 05 71 10 75
hondascan service-check wake 0E 30 53 60 D9
hondascan service-check reply 18DAF1B0 A860 7F 22 22
hondascan service-check reply 18DAF128 4000 7F 22 78 / 7F 22 31
hondascan service-check packet IDAS 62 A8 30 00 00 00 / 62 A8 30 00 01 00
```

In **Service packets**, select a group and replace the sample bytes with a complete
reassembled positive response beginning with `62`. Omit CAN headers, transport bytes
and padding. **Compare two replies** duplicates the reply after a slash. Replace the copy with a second observation for the same DID.
The viewer uses HDS packet lengths and the same signal converters as live monitoring
for CANFI, CANCVT, CANSRS and IDAS. The selected system and source of the bytes
are supplied by the operator. The values cannot verify a completed service procedure.

For `reply`, separate pending responses and the final observation with `/` for one
request. Only `7F 22 78` can precede another observation. For Element `pat` readings,
use `'>'` between complete replies of the same group (12, 21, B5 or B6). Quote the
separator in a shell to prevent output redirection.

The CVT sample uses coolant temperature in °C, two mode and elapsed-second pairs,
then the feedback flag after restart. The camera check takes HDS internal words.
Hood preparation uses decimal HDS values and `?` for a failed read. For the Element,
paste one full INFO71 response, a single cycle with `|` between responses, or a B6
frame followed by `/` and an E1 frame. The PAT probe prints an offline review input
and includes it under `cycle_reviews` in JSON. Review entries use the replies already
received. A missing or invalid frame cannot supply a reading from an earlier cycle.
The wake list models HDS fallback order only. For a CAN reply supply the physical
response ID, requested DID and reassembled UDS bytes. A negative response has no DID
echo, so use the request from the same exchange. No check opens a vehicle connection.

In **History**, open a finished session and choose **Recorded service readings**.
The CLI command `hondascan service-history SESSION` takes the local session number.
It opens history read-only and reports the last saved value and any numeric range
in source units. Readings may come from different times and cannot establish whether
a procedure completed. The control is hidden when there are no saved service readings.

**Service packets** also accepts space-separated physical response frames in
`ID#DATA` format. Include ISO-TP headers. Omit timestamps, requests and flow control.
For example, this synthetic two-frame observation shows the IDAS identification byte.

```sh
hondascan service-check packet IDAS '18DAF1B0#100B62A800000000 18DAF1B0#210030000000'
```

A leading ISO-TP response pending frame (`03 7F 22 78`) is accepted only before
the complete response from the same address. Pending frames do not identify the DID.
Keep each exchange separate. A830 includes signed camera temperature in degrees Celsius.

For paired CVT 2340 readings, the comparison flags an already-set PBFBSS and
reports the next PCLNERMD and PCLNERR after mode 132. It cannot verify a restart,
a new save or the cause of an abort. Element group 12 shaft speeds and group 21 VSP
use related HDS layouts and remain unverified on EAT-P018.

Compare two replies from the same address with `/`. In **Element A/T**, use
**Add Element sample** to duplicate the last frame and replace it with the next
complete reply. Use up to eight replies from one group within the input length limit.

In **Live data**, choose **Show service signals** in the desktop app or search by the HDS symbol. Pinned gauges continue to update unless paused. The service summary counts available
readings in open groups and indicates when updates are paused. The CLI equivalent
is `hondascan -a sim live CANFI --service`. Substitute CANCVT or CANSRS, or use
`hondascan -a sim:idas live IDAS --service`. Only matching groups from the default
data list are requested. A missing reading never confirms a service operation. Available signals depend on the control unit and the groups it answers.

| System | Signals | What they show |
|---|---|---|
| PGM-FI | `ABSTH`, `TH-1`, `TH-2`, `RELTHW`, `THICMD`, `TRGIDL`, `IDLING`, `IALSTAT`, `IDLBLC` | Throttle position, sensor A/B voltages and valve angle. Idle air learning and idle throttle position learning. Reading these values leaves the learned settings in place. |
| CVT | `NEW`, `BRKSW`, `ATPP`, `ATPN`, `ATPD`, `PBFBSS`, `PCLNMODE`, `PCLNERMD`, `PCLNERR` | Engine speed, brake and shift switches. Start clutch feedback status, current learning state and error code. The state alone cannot confirm that the result was saved. |
| SRS | `SRSEQPVAR8`, warning and safety plate angles in `8004`, hood counters and fault flags in `8008` | A positive equipment value directs HDS to SRS for pop-up hood diagnostics. A missing value leaves the controller unknown. |
| IDAS | `ECU-ID5`, `CAM_AIM_METHOD`, `CAM_TEMP`, `AIMSTATRADAR2`, `Direction` | Identification byte, camera menu method, radar status and radar adjustment direction. These readings cannot confirm camera calibration. |

Additional offline examples in the service viewer use simulated observations.

```sh
hondascan service-check cvt abort 132 10
hondascan service-check hood status 0 1
hondascan service-check camera states static 00 00 00 00 00 80 7F 00 00 00 / 00 00 00 00 00 A3 7F 00 00 00
```

The abort example takes a fresh decimal PCLNERR value or `?` after mode 132.
Hood status models the HDS upload decision separately from preparation. Supply
a second value only after zero. No upload takes place. Camera states use two
ten-byte HDS application buffers, one for preparation and one for the final
observation. Use `static` or `dynamic` to select the interpretation. Raw CAN
frames cannot be used as application buffers.

In the desktop service view, **Set reference** keeps the available readings from
open groups in memory. **Reference → current** compares them in the current display
units. A failed read shows as unavailable. **Clear reference**, leaving the filter
or closing the system discards the reference. With `live SYSTEM --service --watch 2`,
the CLI shows a changed reading beside its first valid value for that signal and DID.
The values can come from different polling cycles. Neither view verifies a write.

With repeated PAT cycles, `pat-session` compares adjacent complete 12, 21, B5 and B6
responses for the same group. JSON `cycle_comparisons` includes a pasteable
`service_check` input. A missing cycle breaks the comparison. B5 and B6 comparisons list changes in HDS fields linked to EAT-P018. Chassis scan results
distinguish ping-only communication from readable data and explain common refusals.

The following HDS application decisions were exercised offline with simulated
diagnostic calls. They describe the checks behind the examples.

- **ECM/PCM reset.** FICLEAR `ShiftCheck` and `CheckParam` check shift position,
  engine speed and vehicle speed. The offline sample requires confirmed Park or
  Neutral and both speeds at zero. `SendClearCommand2` couples reset with diagnostic
  data loss. A normal code clear cannot substitute for reset.
- **Throttle position.** PGM_FI_UTILS `EngNotRun` allows the initial reading and
  three rechecks. A later display reading cannot reverse a failed check. The
  PGMFI_INSP information screen alone cannot establish whether a value was saved.
- **Start clutch.** EAT_SOL_TST `CVT_SCFL.TestMode` checks stored and temporary
  faults, prior learning, temperature, brake and stop conditions. The offline
  example covers only the 80–105 °C range, separate 65 and 200 second mode
  windows and feedback after restart. It cannot establish persistence on a vehicle.
- **Pop-up hood.** Pop_Up_Hood `Preparation` retries failed or busy readings.
  The separate HDS discovery record in `sub_1830` includes a baud rate but
  cannot establish the physical protocol on a Legend. Direct PUH access stays disabled.

`live SYSTEM --signal NAME` selects an exact HDS symbol. Repeat
`--signal` to show several values. The scanner checks every name before polling and reads
each matching data group once per cycle. Use `--did` separately for an explicit group.
For example, these commands use the simulator. A simulated ECU may refuse a group.

```sh
hondascan -a sim live PGM-FI --signal IDLBLC --signal IALSTAT
hondascan -a sim live CVT --signal PBFBSS --signal PCLNMODE --signal PCLNERR
hondascan -a sim live SRS --signal SRSEQPVAR8
hondascan -a sim live 0x30 --did 4800
hondascan -a sim:idas live IDAS --signal CAM_AIM_METHOD --signal AIMSTATRADAR2
```

A response without signal definitions confirms communication only. Default IDAS polling
skips history groups `A860` and `A861`. Explicit reads still report any ECU refusal.
The `sim:idas` profile models the two history refusals and a returning B2A60-99 code
from issue #29. The aiming values are synthetic zeros. The profile cannot verify camera alignment.

## Download

**[Latest release](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/tag/v0.18.0)** — every archive has a `.sha256` file beside it.

| Platform | Archive | Notes |
|---|---|---|
| Linux x86_64 | [`hondascan-0.18.0-linux-x86_64.tar.gz`](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/download/v0.18.0/hondascan-0.18.0-linux-x86_64.tar.gz) | Any Linux with glibc 2.35 or newer (`ldd --version`). Desktop app, `hondascan-rpc` and `hondascan` in one folder |
| Windows 64-bit | [`hondascan-0.18.0-windows-x86_64.zip`](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/download/v0.18.0/hondascan-0.18.0-windows-x86_64.zip) | Windows 10/11; desktop app (`hondascan-gui.exe`), CLI and Qt. **64-bit J2534 DLLs only** |
| Windows 32-bit | [`hondascan-0.18.0-windows-i686.zip`](https://github.com/huhwhatbruh/HondaDiagnosticSuite/releases/download/v0.18.0/hondascan-0.18.0-windows-i686.zip) | Command line only, for **32-bit J2534 DLLs** (Qt 6 has no 32-bit Windows build) |
| macOS (Apple silicon) | `hondascan-<version>-macos.tar.gz` in the 0.8.2 release (the last macOS archive) | macOS 12+, `Hondascan.app`. Has run on Macs with ELM327 and XHorse M-VCI by users' reports. Signed ad hoc, not notarized: right-click the app, choose Open the first time |

**Windows:** the `.exe` files are not code-signed, so if SmartScreen warns choose **More info**, then **Run anyway**. **Linux:** copy
the udev rule and, for the GD101's J2534 mode, install a C compiler once — both are in
[Getting started](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Getting-Started).

### Quick start

```
tar xzf hondascan-0.18.0-linux-x86_64.tar.gz && cd hondascan-0.18.0-linux-x86_64
./hondascan -a sim scan                    # no car: the built-in simulated one
./hondascan -a socketcan:can0 scan         # on the car: find the control units
./hondascan -a socketcan:can0 dtc          # trouble codes, every system
./hondascan -a socketcan:can0 live PGM-FI  # live engine values with units
```

On Windows, unzip and run `hondascan-gui.exe` for the desktop app, or `hondascan.exe -a elm:COM5 scan` in a terminal. The desktop
app wraps the same scanner. Adapter names and set-up: [Adapters](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Adapters);
per-OS install steps and troubleshooting: [Getting started](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Getting-Started).

## Verified Vehicles

These results were checked on a physical car with the adapter shown. Only the listed functions were verified.
An unlisted model may work with the same diagnostic protocols.

| Vehicle | Adapter | What works | Status |
|---|---|---|---|
| 2015 Honda Accord 2.4 L (K24W1), CVT | GODIAG GD101, J2534 mode | Scan (engine/CVT, SRS, meter), trouble codes, freeze frame, emissions readiness, live data and recorded drives. The initial scans received no direct ABS or EPS replies; the new identification reads still need confirmation on this car | **Verified** |

### Partial scans and community reports

**Partial** means only some systems answered. **Reported** results come from users and have not been independently checked.

| Vehicle | Adapter | What works | Status |
|---|---|---|---|
| 2014 Honda Odyssey 3.5 L V6, automatic | GODIAG GD101, J2534 mode | Engine, transmission, ACM, airbags and camera; trouble codes, live data and two recorded drives (version 0.8.1). ABS/VSA, power steering and the meter did not answer | **Partial** |
| 2019 Honda Civic Sport Plus 1.5 L, manual (EU) | ELM327 (Bluetooth) | Some data read (version 0.3.1), not all. An ELM327 multi-frame reply fix landed in 0.4.0 and has not been re-tested on this car | **Partial** |
| 2018 Honda CR-V | ELM327 | Engine, CVT, ABS, power steering, airbags, instrument cluster and one unidentified control unit answered; trouble codes and data read with under 1% of reads failing (version 0.8.1, Linux) | Reported |
| 2017 Honda CR-V Touring (RW2, US) 1.5 L turbo, CVT | OBDLink EX (ELM327 v1.4b, FTDI), macOS | 10 control units including PGM-FI, CVT, E-DPS (AWD), ABS, power steering, airbags, meter, gateway and IDAS; 7,597 good reads, 38 rejected groups, none unanswered (source build `ca33524`, macOS 27.3). One confirmed IDAS code `B2A60-99` persisted after a user-run clear, and IDAS history groups `A860`/`A861` refused with NRC `0x22` ([issue #29](https://github.com/huhwhatbruh/HondaDiagnosticSuite/issues/29)) | Reported |
| 2018 Honda Fit/Jazz (UK) 1.3 L i-VTEC | XHorse M-VCI clone | Engine, ABS, power steering, airbags, instrument cluster and camera; trouble codes and live data (version 0.8.1, macOS, [issue #15](https://github.com/huhwhatbruh/HondaDiagnosticSuite/issues/15)). Recorded drives not tried. The adapter had to be plugged in before the app started; fixed in 0.8.2 | Reported |
| 2015 Honda Fit (JDM) 1.3 L (L13B), CVT | XHorse M-VCI clone (`mvci:`) | CVT/EVPS/PGM-FI, power steering, airbags, instrument cluster and BBC; no stored trouble codes; 470 live values, self-tests and a 38-minute drive (version 0.10.0, [issue #21](https://github.com/huhwhatbruh/HondaDiagnosticSuite/issues/21)). ABS/VSA did not answer; two 0.11.0 drives on [issue #27](https://github.com/huhwhatbruh/HondaDiagnosticSuite/issues/27) again had no stored codes and no ABS/VSA or TPMS frames. In 0.13.1, EPS returned 56 data bytes for DID `4800`. This confirms communication only. The scanner database has no signal definitions for this DID. ABS/VSA `4000` and TPMS `6000` remained silent | Reported |
| 2020 Honda Accord Hybrid | ELM327 | 15 entries including PGM-FI, transmission (EAT), ABS, power steering, airbags, instrument cluster, IDAS, AVAS and gateway; trouble codes and live data over four sessions (5,649 reads ok, 15 failed; some systems returned NRC `0x11`; version 0.8.3, Windows) | Reported |
| 2008 Honda Legend KB1 (EU) 3.5 L V6, 5-speed automatic, SH-AWD | Bluetooth ELM327 v2.1, macOS | Both METER initialization attempts failed in 0.11.1. Generic ISO 9141-2 engine data worked through direct adapter commands outside the scanner. No CAN scan or direct Pop-Up Hood query ([issue #28](https://github.com/huhwhatbruh/HondaDiagnosticSuite/issues/28)) | Reported |
| 2003 Honda Element AWD 2.4 L 4AT | VAG KKL (FTDI) with the source `pat-session` probe | Read-only PAT (A/T DIAG-H) probe: IDs, B5/B6 data, INFO72, selector sweep, thermal/ATF and HC23–HC39 probes; some readings are still unverified or pending independent checks ([issue #20](https://github.com/huhwhatbruh/HondaDiagnosticSuite/issues/20)). Source probe only, not in the desktop app | Reported |
| 2013 Honda Civic (FK, EU) 1.4 L petrol, 6-speed manual | Vgate iCar Pro Bluetooth 3.0 (ELM327) | PGM-FI (`R3R-G010`) and EVPS: scan, no stored trouble codes, 724 live values and a 95-minute / 46.5 km drive (version 0.11.1, Windows 11, [issue #25](https://github.com/huhwhatbruh/HondaDiagnosticSuite/issues/25)). ABS/VSA, EPS, SRS and METER did not answer the scan or wake-up | Reported |
| 2021 Honda Civic | ELM327 / GODIAG GD101, J2534 mode | PGM-FI, CVT, ABS, power steering, airbags, instrument cluster, IDAS and gateway answered across four sessions (34,040 reads ok, 61 failed; version 0.8.3, Linux). An earlier 0.5.0 ELM327 run hit `BUFFER FULL` on the engine, transmission and ABS | Reported |

See the [Verified Vehicles wiki](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Verified-Vehicles)
for individual scan results, known limits and how to add a report.

Reports from versions before 0.13.0 counted control-unit refusals and trailing timeouts as "failed" reads. Starting in
0.13.0, session summaries separate successful reads, refusals by the control unit, unanswered reads while the car is on,
and trailing timeouts when the car switches off.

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
a Linux/Windows (not macOS) `--iso9141-init` 5-baud slow init option for VAG KKL cables).
See [Adapters](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Adapters).

The `hondascan immobi` CLI is simulator-only. Use `hondascan immobi list` to see
the simulated operations. Only use synthetic input. The capture header omits command
arguments. An unmarked interrupted immobilizer record stays on hold. Simulator
recovery requires a marked simulator record, matching VIN, confirmation and a frame log.

The CLI scan and the desktop Health panel show recorded chassis checks when available.
A ping response establishes presence only. A negative response, an incomplete transfer
and a silent request have separate descriptions. TPMS remains optional.

### Optional probe timing

The read-only `abs-probe ADAPTER [--extended-timing] [--log FILE]` tool requires raw CAN.
With `--extended-timing`, gateway reads and the physical session, TesterPresent and DID
requests for ABS/VSA, EPS and TPMS wait up to 1.75 seconds for the first response.
This uses the longer HDS ISO15765 receive setting. Functional wake windows and sweeps
already exceed the 350 ms raw CAN setting and stay unchanged. Silent target DID reads
still get at most three attempts. The option affects only this probe. Keep frame logs private.

## Safety and trust

- **Checked by execution against Honda's own code, not against expectations written by hand.** The diagnostic bytecode was
  decompiled and run next to Honda's own interpreter: 9,660 functions compared on 127,313 inputs, 0 mismatches. All 3,607 unit
  converters were run against Honda's conversion code: 67,553 runs, 0 mismatches. The wire layer was read from the adapter
  firmware, not guessed from captures.
- **Allowlisted.** The client sends a short list of diagnostic services and refuses everything else inside the program — never to
  "every control unit at once". A code clear requires confirmation and targets one system.
  The four actuator tests and twenty-two writing functions require a virtual simulator bus.
  Confirmation and operating conditions still apply in simulation. Writing functions also
  require a matching VIN and frame logging. Immobilizer writes remain unverified and the
  public source has no seed/key calculation for them. **Only clearing codes has run on a real car**
  among these operations. A clear removes the
  stored code, not the cause: if the fault is still present the module can set it again at once, and the command line
  re-reads the system right after a clear to tell you whether it came back. Details:
  [Safety](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Safety).
- **Private by default.** Nothing leaves your computer unless you choose to send a short, controlled report when something goes
  wrong. Simulated and replay sessions are excluded; only completed adapter sessions contribute vehicle data. What a report
  holds and what it never holds is in
  [Privacy](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Privacy).
- **Open source.** GPL-3.0-or-later, with the vehicle database included, so a clean clone builds and runs.

## Status

| | |
|---|---|
| **Works on a real car** | Scan of engine/CVT, SRS and instrument cluster; trouble codes, live data, freeze frame, emissions readiness, recorded drives, health report, JSON export, `.tar.gz` backup; clearing trouble codes. Confirmed on a 2015 Accord with the GD101 in J2534 mode; ELM327 and M-VCI reports on other cars |
| **Simulator only** | SocketCAN, slcan, K-line (ISO 14230), the four actuator tests and twenty-two writing functions, the phone gateway |
| **Not covered** | The initial scans on the confirmed Accord received no direct ABS or power steering replies. The new direct reads still need confirmation on that car. 113 of 182 systems use K-line or Honda's older protocol; DIAG-H has a session probe and a read-only PAT (A/T) INFO71/INFO72 probe, with vehicle coverage listed in Verified Vehicles. This PCM refuses memory reads, so engine maps come from live data. Reflash is not built; the immobilizer CLI is simulator-only (the public source carries no seed/key calculation), and have never run on a car. Both Windows builds have run on a real Windows machine, one against a car; macOS reports exist; Linux is the best-tested |

## How it got here

- **Honda's diagnostic logic is bytecode.** The decompiler processed 139 modules and 10,021 functions and decoded every opcode.
  Every in-scope function was run next to Honda's own interpreter on 127,313 inputs. **9,660 compared, 0 mismatches.**
- **All 3,607 unit converters were run against Honda's own conversion code**: 67,553 runs, 0 mismatches.
- **The bus was read from the interface's firmware** with a disassembler (addressing, ISO-TP framing, bit rate, CAN address
  table), not guessed from captures.
- **The GD101's Windows driver was traced** and rewritten as a Linux J2534 library, tested against a fake that has the real
  device's 10-frame transmit queue.
- **The simulators are stricter than the hardware**, so bugs show up on the bench and not on your car.

For protocol details and test results, see [How it was built](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/How-It-Was-Built).

## Screenshots

From the simulated car:

| | |
|---|---|
| ![Trouble codes](docs/screenshots/codes.png) | ![Live data](docs/screenshots/live.png) |
| Trouble codes with Honda's descriptions | Live engine data with units |

## Build from source

Run these commands from the repository root with `rustup` installed. It selects the version pinned in `rust-toolchain.toml`.
To scan the simulated car without an adapter, run

```
cargo run --manifest-path hondascan/Cargo.toml --release --bin hondascan -- -a sim scan
```

The desktop app needs Qt 6.6+ and `qmake6` (the release uses Qt 6.8.3). Build its RPC backend in the same
output directory so the app can find it on startup.

```
cargo build --manifest-path hondascan/Cargo.toml --release --target-dir target --bin hondascan-rpc
cargo run --manifest-path hondascan-gui/Cargo.toml --release --target-dir target
```

To check a recorded CVT drive, open **History**, select a completed drive and choose
**Compare with simulator**. Use **Recorded peak** or **Largest error** to inspect matching readings.
Choose **High load · driver inputs** to compare RPM using speed, throttle and shift state. Gaps
between pulls stay blank. The summary includes the mean, 95th percentile and worst absolute error.
The main engine-speed chart can also use the recorded pulley ratio or ECU throttle command.
Wheel-speed readings relayed by the powertrain are counted separately
from direct ABS and EPS replies. A missing reply alone cannot establish a hardware fault.

To run the standalone review and simulator tools, build them from source with
`cargo build --manifest-path hondascan/Cargo.toml --release --bin drive-series --bin hondascan-twin`.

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

*This project supports the right to repair.*

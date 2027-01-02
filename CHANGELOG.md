# Changelog

All notable changes to the release. Format after [Keep a Changelog](https://keepachangelog.com/); versions follow
[Semantic Versioning](https://semver.org/) from 1.0.0 on. Each release's page has the archives and their checksums.

## [0.18.0]

### Added
- Compare Element group 12 shaft readings and show group 21 speed with an unverified mapping warning.
- Review idle targets, hood warning and safety plate angles, and signed camera temperature.
- Inspect CVT abort follow-up values and previously set feedback flags in paired 2340 replies.
- Accept leading ReadDataByIdentifier response pending frames in offline packet review.

### Fixed
- Skip `0x19` DTC reads for systems marked `DTC_READ_NOT_SUPPORTED` in HDS (`CANSBW` and `CANDCT`), reporting them as unsupported instead of `NRC 0x11` or silent ECUs.

## [0.17.0]

### Added
- Review saved service readings and numeric ranges in History or with
  `service-history SESSION`. Decode ordered CAN response frames offline and
  compare up to eight successive Element replies.
- Show throttle sensor voltages and valve angle, CVT switch states, SRS hood
  fault counters and IDAS identification and radar direction in service views.
- Compare mapped Element B5/B6 field changes and inspect simulated CVT aborts,
  camera status buffers and hood upload decisions offline.

## [0.16.0]

### Added
- Set a reference in the desktop service view and compare readings while
  monitoring. CLI service monitoring shows changes from each first valid reading.
- See engine speed, vehicle speed and CVT coolant condition messages where the
  HDS signal and unit match. Chassis results explain ping-only and refused reads.
- Review consecutive Element transmission observations in PAT probe output.
- Compare complete engine, CVT, SRS and IDAS service replies offline in the
  desktop app or with `hondascan service-check packet`.
- Review pending CAN reads followed by a final response and compare two
  Element INFO71 observations for group 21, B5 or B6.

### Fixed
- Rebuild the scanner database beside the active copy. Concurrent readers keep
  a complete database and a failed rebuild leaves the existing file intact.

## [0.15.0]

### Added
- Check supplied readings on the welcome screen or with `hondascan service-check`.
  The offline checker compares service decisions, validates Element INFO71 frames
  and distinguishes missing wake replies, pending responses and negative replies.
  No vehicle requests are sent.

- Read scoped engine, CVT, SRS and IDAS signals with `live SYSTEM --service`.
  The desktop service filter includes operating conditions and reports unavailable readings.
- Chassis check results remain in Health after a scan. The PAT probe groups
  Element readings by cycle for offline review.

### Fixed
- The immobilizer CLI requires the simulator and omits command arguments from
  capture headers. Recovery preserves unmarked records and requires confirmation,
  a matching VIN and frame logging. An unconfirmed cancellation keeps recovery pending.

## [0.14.0]

### Added
- **Offline service examples.** Compare simulated readings for ECM reset, throttle
  position, CVT learning, camera aiming and pop-up hood status on the welcome screen
  or with `hondascan service-demo`. No vehicle commands are sent.
- **Service signals.** Filter Live data to the learning and equipment signals available
  for PGM-FI, CVT, SRS and IDAS.
- **Live data.** Repeat `--signal NAME` to select exact HDS symbols. A successful explicit
  group read without signal definitions now reports that limitation (issue #27).
- **Element transmission probe (issue #20).** B5 summaries and JSON report the third
  pressure switch separately from the selector. Its behavior during shifts remains unverified.
- **IDAS simulator.** `sim:idas` models the returning camera code and history refusals from issue #29.
- **ABS probe timing (issue #27).** `abs-probe ADAPTER --extended-timing` allows 1.75 seconds
  for the first physical response in steps 2 and 4. Scanner and probe defaults are unchanged.
- **TPMS discovery (issue #27).** On supported CAN adapters, scans that include TPMS now
  check DID `6000` at `0x26` if the controller misses the presence check. The fallback
  order is EPS, TPMS, then ABS/VSA. TPMS remains optional in preflight.
- **Display units.** Choose Imperial (default) or Metric under Display in the sidebar.
  Metric uses bar, kW, N·m and L/100 km. Switching units cancels active timers and keeps completed times separate for each mode.
  Saved recordings and exported reports keep their original units.
- **Additional write functions.** Eight more writing functions, bringing the list from fourteen to twenty-two:
  steering end-position learning (`eps_stendlearn`, sequential field checks and a stored data snapshot),
  steering-angle sensor value clear (`eps_stangclr`, an exact data-record write confirmed by its positive
  acknowledgement and preceded by a stored snapshot), separate parking-brake pad exchange mode enter and leave
  (`epb_sep_pad_enter`/`epb_sep_pad_leave`, checked against wheel speeds, battery voltage and the brake-unit state
  before entry or exit), separate parking-brake sensor calibration (`epb_sep_sensor_calibrate`, checked against all
  four wheel speeds and preceded by a stored brake-unit snapshot), E-DPS longitudinal G-sensor neutral learning
  (`edps_g_sensor_learn`) and rear differential air purge (`edps_air_bleed`, checked against four wheel speeds,
  stored trouble codes and engine speed), and ABS/VSA all-sensor calibration (`abs_sensor_calibrate`, a clear then
  calibration sequence with an accepted clear-start response, a stored ABS data snapshot and failure error-bit
  decoding). The write runner now also supports compound request sequences with exact data-record writes, per-stage
  instructions from Honda's tool, accepted preparation responses, an optional prep stage before the main start and a
  separate failure status while polling. **Simulator only; none has run on a car.**
- **Live data.** Added names for idle and throttle learning, CVT start clutch feedback,
  SRS pop-up hood control and IDAS camera and radar signals. Camera aiming method describes
  menu availability. It cannot establish whether calibration succeeded.

### Fixed
- **Simulator restrictions.** The scanner checks for a virtual bus before starting
  actuator tests or writing functions, including direct diagnostic requests. Returning
  actuator control to the ECU remains available.
- **IDAS (issue #29).** Default live reads omit the two event history groups. Explicit
  group selection remains available.
- **Display units (issue #26).** Celsius readings stay in Celsius in metric mode.
  Unknown pressure signals show their readings without an intake pressure scale.
- **Write safeguards.** Cancellation or loss of frame logging blocks the next write stage.
  An unconfirmed return to the default session retains the recovery record and blocks another write.
- **UDS requests.** A clear uses its permission once. The client does not retry a clear, routine
  or data-record write after a lost acknowledgement.
- **Accord simulator.** Pressing the brake now changes the CVT brake switch while the service check line stays open.
- **ECU identification.** A short reply that omits a required ID byte now leaves the ECU ID
  and model blank. Systems with a single defined ID byte, including IDAS, still show that byte.
- **PAT transmission data.** INFO71 identification replies of unexpected length remain available
  as raw bytes. Model matching requires the five-byte ID.
- **Live readings.** Shorter replies clear missing readings while retaining their history.
  An interrupted acceleration signal clears the current reading and keeps its peak.
- **Drive journal.** A data group that times out and also receives a negative response
  now records the first occurrence of each failure type.

## [0.13.1]

### Fixed
- **Drive review.** The History screen identifies CVT replay by its function. Preflight
  now describes the VIN check as a comparison with the expected value.
- **Start Clutch Feedback Learn (source library).** Updated the prompts, timing and CVT
  fault checks to match HDS. The engine-running threshold is 300 rpm. Only the start
  request can use the temporary write permission.

## [0.13.0]

> **Christmas release.** Thank you to everyone who tested builds, sent vehicle reports and helped improve Honda Diagnostic Suite this year. Merry Christmas and happy holidays!

### Added
- **Recorded drive review.** Select a completed drive in History and choose **Compare with simulator**
  to inspect a CVT simulator replay. The charts show paired readings, a two-minute zoom, the
  recorded peak and the largest model error. The comparison runs separately from live scanning.
  In source builds, `drive-series FRAMES.LOG --save-review` saves an optional review next to the original summary.
- **Offline digital twin.** The replay and fidelity commands now accept raw capture logs. CVT
  shift-map and pedal inputs improve the engine-speed, airflow, cam angle and ignition estimates.
  The warm-up model uses the recorded outside temperature when available.
- **High-load CVT replay.** History separates the engine-speed estimate based on road speed,
  throttle history and shift state from reconstructions using a throttle command or pulley ratio.
  Replay models gradual climbs, kickdowns and throttle release, and aligns pulley readings within
  a single shift map. The high-load chart shows errors using driver inputs alone. Manual drives use
  the simulated transmission.
- **Verified Vehicles.** The README and wiki distinguish checked functions from partial scans
  and community reports. Unlisted models can also work with a compatible adapter and protocol.

### Fixed
- **Health reports.** A scan of selected systems, or a scan that could not identify the engine
  computer, can no longer give the whole car a healthy verdict. Saved reference snapshots retain
  the same coverage warning. A detected fault still calls for attention.
- **Drive data.** Unavailable wheel speeds are excluded from the agreement percentage and outlier
  count. The filter for high lambda readings at idle now keeps readings above 1,000 rpm visible.
- **Read outcomes are counted separately.** Session summaries now report `reads.ok`, `reads.failed` (reads that got
  no answer while the car was on), `reads.refused` (control-unit negative responses such as unsupported or
  security-protected groups) and `reads.car_off` (trailing timeouts excused when a session ended `car off`).
  `summary.md`, the desktop status and shared car reports use the same split, so normal refusals and power-off
  tails are no longer counted as failed reads. Older summaries with one failed total still display.
- **Chassis discovery.** CAN ELM327 and raw CAN adapters now check for missing EPS and ABS data
  after identifying controllers that answered the Honda wake request. Even in a single-system scan,
  another controller’s wake reply can establish that the bus is active. A silent direct read gets
  one retry if a fresh wake finds a responder. A refusal or interrupted transfer ends the check.
  A delayed reply to a different request can no longer confirm a presence check. An ABS or EPS
  controller that answers the ping but returns no identification data remains unavailable in
  preflight and scan results. A late ping cannot trigger a duplicate read after a refusal.
  Partial scans flag only systems you selected. The scan screen and session summary distinguish a
  refusal from silence and an incomplete transfer. Drive comparisons show wheel speeds reported
  through the powertrain separately from direct ABS and EPS replies.
  The overview keeps unavailable systems visible after the scan notice closes. Health reports
  and saved reference snapshots retain those gaps even when every responding system is clear.
- **Windows adapter discovery.** Driver lookup keeps the selected 32-bit or 64-bit registry view
  and prefers the DLL that matches the scanner process. If the serial port list is empty, the scanner
  checks USB COM names against live Windows mappings.
- **Opt-in reports.** Scans, ECU identities and trouble codes now come from completed adapter sessions.
  Simulated and replayed sessions stay out of reports even when they share a VIN with a real scan.
- **Vehicle coverage.** Corrected the 2020 Accord Hybrid entry and removed two unverified ELM327
  entries.
- **Simulated idle.** The stationary simulator demo now supplies warm idle readings. Its five scripted
  trouble codes remain visible without extra charging and fuel-trim warnings from empty fields.
- **Mileage.** Long, uninterrupted drives can use whole-kilometre odometer intervals to correct the
  speed integral. The simulator reports whole miles on the cluster and kilometres at the PCM.
- **Recording accuracy.** Capture replay discards broken frame sequences. When the injector signal is
  available, the airflow fuel estimate uses pulse width from the same engine reply to identify fuel cut.
- **Drive peaks.** Performance includes readings recorded before you opened the screen. New drive summaries
  in History show estimated peak horsepower and torque. Reset clears the display and keeps the saved drive intact.
- **ABS and EPS probe (issue #27).** Step 4 restores the default session, wakes each target and retries silent
  reads up to twice. It reports attempts separately and captures the full multi-frame exchange.
- **macOS K-line (issue #28).** Serial ports now request 10400 baud through IOSSIOSPEED. Slow initialization remains
  limited to Linux and Windows.
- **IDAS identity and help pages on 2017 CR-V (issue #29).** `read_ecu_info` now finds ECU ID signals named `ECU-IDn` as well as
  `ECUIDn`, so IDAS's `ECU-ID5` on DID `A800` byte 4 populates `ecu_id`. Signal help now also uses HDS's own screen link for
  a symbol (`signals.csv` -> `help_screens.csv`, resolved into the new `signal_help_links` table by `build-db`) when the symbol
  has no direct `<system prefix>_<symbol>` page: IDAS symbols with help rise from 57 to 368 (of 504 symbols), and 21 systems that
  previously showed no parameter help now show Honda's pages. Direct prefix pages still win. Databases without both
  `signal_help` and `signal_help_links` are refused with instructions to rebuild via `build-db`.
- **CLI `dtc` help text and `--mask` (issue #29).** Each trouble code's HDS help (possible failures, store unit and related
  sections) is printed below its description with the page key and repeated title/code headings removed, wrapped to 100 columns.
  Pages that only repeat the code and description are left out. `--mask` accepts hex (`0xFF`) and decimal (`255`) spellings of
  the status mask byte (0..=0xFF), as it already did on main.
- **Session refusals, drive summaries and wheel-speed outliers.** Groups refused with `NRC 0x33` (`securityAccessDenied`, e.g.
  `CANFI 2682`) are now cached for the session alongside `NRC 0x31` instead of being retried every 10 minutes. Key-off engine
  spin-down (`< 550 rpm`, stationary, zero injector pulse or fuel cut) is excluded from minimum running RPM and running battery
  voltage. Saturated wideband lift-off fuel-cut readings (`LAMBDA >= 1.35`) no longer skew idle map cells into false lean
  warnings. Full-rate drive reviews now list moving single-wheel speed outliers (`>= 4 km/h` from the median of the other three
  wheels in `2322`). The digital twin uses the two-parameter NTC Beta divider curve for `TA`, keeps `TA` synced during
  key-off cool-down, and updates `LTFT_MEAN` to the pooled mean (`1.0054`).
- **macOS clippy build (issue #29).** `hondascan-gui/src/bundled.rs` imports `std::path::Path` only where it is used
  (Linux or tests), so `cargo clippy --all-targets -- -D warnings` is clean on macOS.
- **Performance power estimate and simulated car drive/temperature.** Power now, Peak power and Peak torque only count
  readings while the car is moving (`VSP` above 0 km/h) and engine airflow is above 4.0 g/s, so parked idle (~4 g/s) and
  low-airflow coasting show `—`. Once injector pulse width has reported a positive value, a zero or missing pulse
  also suppresses the estimate. Speed, engine speed and airflow must come from the same response. Power now clears at idle
  while the peaks keep the pull until Reset. `sim:drive` now starts at the launch from 0 km/h (10 s into the 140 s cycle) and
  reports CVT fluid temperature on `0x2301`/`0x2311` warming from ambient instead of `-40 °F`; default `sim` reports ambient
  CVT fluid temperature too. (The cycle segments and simulated drive golden values are unchanged.)

## [0.12.0]

### Added
- **Offline digital twin (`sim:accord2015-twin`, `hondascan-twin`).** Added a stateful simulated CAN vehicle built with a
  0x0E PCM (PGM-FI + CVT), 0x53 SRS and 0x60 meter: identities, DID refusals, DTC masks/records and a
  shared engine/CVT plant driving the live-data DIDs (speed, rpm, temperatures, trims, VTC, odometer/trip). The
  `sim:accord2015-twin` profile is selectable in the app, and `hondascan-twin` exposes the plant over JSON lines
  (`state`, `step`, `auto`, `ignition`, `throttle`, `brake`, `gear`, `drive`, `values`, `reset`, `quit`). Older simulator
  profiles are unchanged; model constants are labelled placeholders and this is an offline simulator,
  not a car measurement.

### Changed
- **PAT probe notes and `--all` list updated from issue #20 HC37-HC39.** `pat-session --all` now includes `0x24`, `0xB0`,
  `0xB7`, `0xC0` and `0xE1`; the decode notes record `0x20` empty again at warm idle and `0x24`/`0xB0`/`0xC0` empty at KOEO,
  `0xB7` empty at KOEO, `0xE1`'s 10-byte reply with all seven mapped fields zero and unmapped bytes 8/9 matching B6
  `ODOMTR_B` in the paired capture (masked in the public CSV), the `0x21` thermal curve through 59/61/68/69 degC and
  30/30 `NEB <= NEW < NEB + 50 RPM` `0x12` samples including HC37/HC39. Read-only INFO71 only; no new wire frames.

## [0.11.1]

### Fixed
- **The download table's macOS row names the last macOS archive.** It said "in the previous release", but no release since
  0.8.2 has built a macOS archive; the README and the wiki's Getting started page now say the archive is in the 0.8.2 release.

## [0.11.0]

### Added
- **PAT INFO72 reads, gear selector and vehicle speed summaries.** `pat-session --info72 PPID:PSN:BYTES[,..]` sends HDS's
  INFO72 form `45 07 72 <ppid> <psn> <bytes> <checksum>` and parses `05 <len> 72 <ppid> <psn> <payload> <checksum>`, replaying
  the issue #20 captures (`00:00:05` returns the 5-byte A/T ID, `00:00:16` returns 22 bytes, `01:00:05`/`17:00:05`/`18:00:16`
  return valid empty replies). The neighboring PAT layouts 0x22/0x72 (0x21 plus SHD) and 0x25/0x75 (0x22 without SHE) are
  decoded from HDS's tables and marked unverified; the issue #20 HC24 probe returned valid empty replies on all four. The
  unlinked 0x60/0x61/0x62 layouts (transmission speeds VNC/VNM km/h, two-byte NEW/Nc/NM RPM, shift state SO, positions
  ATPDRV/ATNP/ATPR; same shapes as the EAT-P022/P023-linked 0x10/0x11/0x12 tables) are decoded from HDS's stored converter
  coefficients and marked unverified, with a `Transmission:` summary line; HC23 probed 0x60/0x61 empty, and 0x62 repeated the
  same stored-snapshot-style 20-byte record (consistent with the prior P0420 freeze frame, not live B5 Park; origin
  unverified; the contributor's NM/Nc ratio check corroborates the RPM decoding; 0x62 stayed byte-identical in HC30 and
  HC31.1, and its 22 signals are HDS `freeze=1` duplicates shared with `0x60`/`0x61` that `tblHipSignal` groups with 38
  freeze=1 PAT signals, while no freeze=1 PAT signal links to an ECU and no HDS table links 0x62 to P0420/freeze blocks/
  snapshot data; origin still unverified). The EAT-P022/P023-linked 0x12 layout (same 20-byte shape) is also decoded
  unverified: HC30-HC32 returned dynamic 20-byte payloads on the EAT-P018, with big-endian 16-bit NEW/Nc/NM at offsets
  14/16/18 tracking idle
  engine/mainshaft RPM while Nc and 0x21 VSP stayed zero (independent validation pending). HC33 added 210 more `0x12`
  samples (idle means 1355/1292, 944/874, 780/712, 721/655 engine/mainshaft; `0x62` matched HC24, `0x74`/`0xFE` empty)
  and 214 B5 replies corroborating `ACC_B` (byte 5 bit 0x02, "A/C Clutch": 0/106 with A/C off, 50/106 with A/C on).
  HC35 (KOEO Park) added a raw `0x12` payload decoding ECT 68 degC with zero RPM words; 24 NEB/NEW samples across
  HC28-HC35 satisfy NEB <= NEW < NEB + 50 RPM; `0x20` returned a valid empty reply at KOEO (warm-idle repeat pending);
  the `0x21` thermal curve now includes 29/30/31 degC and HC35's 44 degC / 1.902 V. Unverified `0x20` (same shape as
  `0x70`, linked to EAT-P022/P023, with VSP and LCA), `0x24` (nine signal-linked fields; overlapping/unlinked rows
  omitted), and the `0xB0`/`0xC0` switch/indicator pages (47/31 fields) are also decoded. Candidate unlinked layouts
  0x70/0x74/0xFE/0xFF (0x70 includes the LCA torque-converter clutch solenoid; 0xFF has the DRVNC/DRVNM shaft-speed and
  DRLC/DRSH freeze-data-style fields; 0xFE is a DTC record header; 0x74 has no direct shaft-speed/lock-up field) are
  also decoded unverified; HC30/HC31.1 probed all four and got valid empty replies. The 0xFE/0xFF rows define the 42
  signals of PAT's two `tblSnapshotPacket` rows 337/338 (PVT repeats them at rows 424/425) and link to no ECU, so they
  look like snapshot/freeze-data packet definitions rather than live EAT-P018 PPIDs. B5 output now includes a derived
  `Gear selector` line (P/R/N/D/2/1 from the HDS EAT-P018 switch and indicator names; the issue #20 selector sweep
  matched all 16 B5 replies, with `od_indicator_on` reporting `AINDOD_B` for D with O/D OFF), and
  0x21 prints an unverified `Vehicle speed` line from its VSP field.
  `pat-session --iso9141-init` adds the ISO 9141-2 5-baud slow init at 0x33 (0x55, 08 08/94 94, ~KB2, 0xCC) via serial break,
  on Linux and Windows (not macOS), and skips the HDS wake blob for dumb VAG KKL cables; mock-tested only. Still capture/fake-tested only; never
  run on a car.

### Fixed
- **`abs-probe` now reads multi-frame DID answers correctly.** Its physical DID step only counted single-frame replies and
  sent no flow control, so a multi-frame positive response (for example EPS `22 4800`, a 59-byte reply on the 2015 Fit
  report) was printed as `silent`; the gateway and ABS/EPS/TPMS DIDs are 56-byte packets in HDS too. It now reads them
  over the ISO-TP link and reports a positive length, negative response or timeout.
- **A live-data group is no longer read twice back to back on slow adapters.** The monitor could read a group whose own
  exchange had finished before its next interval was up, just before the app's queued live request read it again
  (about 1.9% of reads on the 2015 Fit report). A batch now counts as read when it is delivered, and the monitor skips
  the groups of the next queued live request.
- **Slow adapters now complete the periodic full data snapshot.** When the regular live-data watch list was always
  overdue (a 2015 Fit on an XHorse M-VCI answered about 6 requests/s while the watch list asked for ~11 reads/s),
  the monitor's idle-slot path never ran, so a 38-minute session took no full snapshot and read only 22 of 94
  signal-bearing data-list groups. One snapshot group now runs at least once a second while watch or trouble-code
  reads are due; fast adapters keep the idle-slot behavior.
- **The drive summary no longer calls ERUNTM engine-spinning time.** It is labeled `PCM Eng Run Time (ERUNTM)`,
  because on the 2015 Fit it kept counting through a 119-second idle-stop engine-off interval.
- **Car-off read timeouts are explained in the session summary.** When a session ends with `car off` and trailing
  unanswered reads are removed from `unanswered`, `summary.json` now records `car_off_timeouts` (omitted when zero)
  and `summary.md` appends `(N at car off)` to the failed-read count, keeping `reads.failed` as the total.
- **JDM chassis numbers in `F190` are recorded as separate read-only metadata.** When no 17-character ISO 3779 VIN
  is returned, a valid length-prefixed, zero-padded JDM chassis number (such as `GK3-1234567`) is saved as `chassis`
  in `summary.json` and shown in the `summary.md` header while `vin` stays `UNKNOWN`. The strict 17-character VIN
  guard used by write, hand-back, and immobilizer gates is unchanged.
- **Interrupted or failed immobilizer writes hand the unit back.** After a learning mode was sent, any failure now sends
  HDS's Cancellation (`0x35`) before the row-17 stop, and replies are accepted only from the immobilizer module (`0xD8`).
  `hondascan immobi recover --port PORT|j2534:LIB|sim --yes` checks the pending record's VIN through the PCM, sends
  Cancellation and the stop, writes the interrupted result and hand-back records, and clears the pending record left by a
  killed process. Still fake/simulator-tested only; never run on a car.

## [0.10.0]

### Added
- **Read-only PAT (A/T) probe over the K-line (Honda DIAG-H row 133).** `pat-session PORT [--ppid 00,21,B5,B6] [--all]
  [--baud 10400] [--cycles N] [--interval-ms MS] [--log FILE] [--json]` wakes the transmission computer at HDS's 10400-baud
  ISO_K rate, sends only `45 05 71 <ppid> <checksum>` INFO71 reads, decodes the HDS EAT-P018 (`28030*0100`) signals on
  PPIDs `0xB5`/`0xB6` and the observed `0x21` ATF temperature fields, then stops the link. Text output prints
  `ATF temperature: ... degC (sensor ... V)`, and `--cycles`/`--interval-ms` poll it for warm-up checks, sending the
  row's keep-awake between cycles (and re-waking if it goes unanswered). `0x21` matched the three thermal captures in
  issue 20 (16, 49 and 67 °C) but has no independent thermometer reference yet; `0x71` and `0xE2` stay marked
  unverified, `0xC5` is raw-only, and valid empty replies are reported as empty. 10400 baud is implemented on Linux
  through `termios2` `BOTHER` and set directly in Windows's DCB `BaudRate`; macOS refuses 10400 instead of silently
  keeping another speed. Tested against captured frames and strict fakes; never run on a car.
- **Two more CVT inclination-sensor learn steps and two more meter maintenance resets**, bringing the writing functions
  from ten to fourteen: `cvt_isl_learn_two_1` and `cvt_isl_learn_two_2` (stage two, routine `0x1149`, across an ignition
  cycle) and `meter_maint_6`/`meter_maint_7` (US smart-maintenance items 6 and 7, routines `0x7027`/`0x7028`, refused by
  the car unless its enable bit is set). **Never run on a car.**
- **Immobilizer/key functions in the source, offline only.** `hondascan immobi list|read|run` and `diagh-session` row 17
  cover the IMM3 immobilizer (`0xD8`) reads and the Add 1 Key / Rewrite Keys / All Keys Lost learning flow through a
  serial K-line cable or a J2534-2 `HONDA_DIAGH` (`0x800B`) device, with a strict simulator for tests. The public source
  does not include the seed/key calculation, so real-car unlocking is unavailable in a build from this source (the
  offline simulator uses the already-unlocked type 3 seed instead); the runner is tested against the simulator/fake
  only and has never run on a car.

### Fixed
- **A CAN-bus scan failure on an older K-line car now says so.** The command line's ELM327 error names the
  `-a elm-obd:PORT obd` K-line hint, and the app shows a clearer "No CAN bus answered" banner for 15 seconds. The adapter
  search also keeps the first informative reply when later baud rates answer with NUL or nothing, instead of reporting
  the last empty attempt.
- **Trouble-code descriptions prefer the matching system's entry** instead of a generic "Do not diagnose, proceed to
  troubleshoot DTCs or symptoms" placeholder from another system (for example CANEPS `P0203` now describes the injector
  circuit).
- **Expected condition-screen errors no longer fill the error log**: checking conditions before a recorded session exists
  or without the car's VIN still shows its message but is not recorded as a fault.

### Changed
- `diagh-session` accepts protocol rows 17 (immobilizer) and 133 (PAT), and the `immobi` command uses the same DIAG-H
  line through a serial K-line cable or a J2534-2 `HONDA_DIAGH` (`0x800B`) device.
- A write or immobilizer run is refused before anything is sent when the `--log` frame capture is detached or already
  at its size cap; the error now says which.

## [0.9.1]

### Fixed
- **After `clear`, the command line re-reads the system and says when a code is already back.** A module can accept the
  clear and set the code again at once because the fault is still present (the IDAS camera code in issue 19); the output
  now says so instead of leaving it looking like the clear failed, and the K-line clear path does the same. The list under
  `dtc` is worded "self-tests not completed yet: not stored trouble codes".

## [0.9.0]

### Added
- **Performance screen** in the app: 0-30, 0-60, 30-50 and 50-70 mph, eighth and quarter mile, and 60-0 braking distance, each
  starting and stopping by itself; speed and engine-speed dials; a g-meter (ABS accelerometers where the car's ABS answers,
  otherwise from the speed signal); a power and torque estimate from airflow; coolant, intake air and CVT fluid temperature.
  Read only. Checked on the simulator, not yet on a car.
- **A new look in the desktop app:** Day ("Championship White") and Night ("Crystal Black") themes, Night by default and an
  Auto / Day / Night choice in the sidebar; square corners, 1 px rules, tabular figures, and Honda red as the one brand colour.
  Every state is colour, shape and word, and contrast was measured to WCAG 2.2. The confirmation for tests and writes is now a
  1.2-second hold (the tick box stays): holding fires nothing, releasing early cancels.
- **Actuator tests stop when the engine computer refuses them.** Before the test and at every refresh it reads Honda's own
  rejection signals (`PGM-FI,EXECMD` and `SDARJC`, DID `0x267F`), as HDS's `SftRejection` does; a car that does not answer them
  gets no test. Still simulator only; nothing has been sent to a car.
- Public docs: a new README with screenshots and tables for verified vehicles and adapter compatibility, `docs/ARCHITECTURE.md`, expanded
  `CONTRIBUTING.md` (Qt 6.6+ steps), and `SECURITY.md` and `CODE_OF_CONDUCT.md` restored.

### Fixed
- **The recorded history keeps samples of what the app is showing.** Data the app was reading live was left out of the
  session's samples for as long as it was on screen (statistics and the drive summary were not affected).
- **J2534 on Windows loads a vendor DLL with its own folder on the dependency search path** (`LOAD_WITH_ALTERED_SEARCH_PATH`), so
  a DLL whose companion DLLs sit beside it (Xhorse `HONDAJ2534.dll`, GODIAG `GODIAG_PT32.dll`) loads instead of failing with
  "LoadLibraryExW failed".

## [0.8.3]

### Fixed
- **`profile-from-capture` reads `hondascan --log` captures** (issue 17, by [@JeremieConstant](https://github.com/JeremieConstant)).
  Before, a log made with `--log` gave an empty profile without a message; only the app's recordings worked. A capture with the ELM
  adapter's dialogue in it is still read as an ELM capture, so requests that got no answer stay listed as silent.
- **`hondascan adapter` shows the XHorse M-VCI's firmware version** (issue 16, by [@JeremieConstant](https://github.com/JeremieConstant)),
  for example `MvciBus (raw CAN, hondascan ISO-TP): XHorse M-VCI J2534 MINIV1.03`.
- The source tree now carries `rust-toolchain.toml`, so building from source uses the Rust version the release was built and checked with,
  as the README and CONTRIBUTING.md already said.

## [0.8.2]

### Fixed
- **An adapter plugged in after the app started now shows in the adapter list** (issue 15, reported by
  [@Oddiesea](https://github.com/Oddiesea)). The list looks at the serial ports again each time it is opened; before, it only knew the ones
  present at start-up. This was the same for every serial adapter on every system, not something the M-VCI or macOS did.
- **`dtc` and `health` list each code once.** Where two systems share one controller (EVPS and PGM-FI at 0x10), the command line printed the
  same list twice. Self-tests that have not finished this drive (status 0x40) are now shown apart from trouble codes, as the app already did.
- **Unfinished self-tests no longer block a write.** Only confirmed, pending and failed-since-clear codes still refuse it.
- **The data list no longer shows freeze-frame copies of live signals** (a throttle sensor reading 324 V, a pedal at 1,353 %): HDS leaves
  those 36 signals out of its data list, and so does hondascan now.
- The freeze frame names the code it was stored for (`P16BB-00`), not a number.
- Cam timing is not called normal when the command and angle never moved in the whole session; it reads "insufficient".
- An interrupted session (crash, power loss) now updates `vehicle.md` and its own summary when it is closed.
- The first reply after a module wakes up (coolant -40, fuel level 0) is not counted in minimums, trends or alerts; the cranking voltage is.

### Changed
- Engine data is read before the modules are identified at the start of a session, so the cranking dip is recorded.
- The transmission and the engine mount are read once a second while monitoring, not only in the 10-minute snapshot.
- A data group the car refuses as out of range is asked once per session, not again at every snapshot.
- The ACM shows its ECU ID and the SRS its maker; ten-byte ECU IDs are read in their numbered order.
- Session notes give one line per knock and fuel-trim signal instead of one per engine-speed cell, and the misfire note no longer lists rpm
  values it could not stand behind.

## [0.8.1]

### Changed
- **The macOS archive is `hondascan-0.8.1-macos.tar.gz`** (it was `hondascan-0.8.0-darwin-aarch64.tar.gz`): the name says macOS, the same way the
  others say Linux and Windows. It is still `Hondascan.app` for Apple silicon, macOS 12 or newer, and still not started on a Mac yet.
- The README, the wiki and the program's own package text now say Linux, Windows and macOS everywhere they named the platforms.

## [0.8.0]

### Added
- **A macOS archive for Apple silicon**, `hondascan-0.8.0-darwin-aarch64.tar.gz`: `Hondascan.app` (macOS 12 or newer) with the desktop app, its Qt
  and the command line inside. It is cross-built and checked by structure (every executable has an arm64 slice and a signature, every
  framework it loads is inside), **but nobody has started it on a Mac yet**. It is signed ad hoc and not notarized, so macOS asks before the
  first start. Serial speeds above 230400 baud on macOS are unconfirmed.
- **macOS lists USB serial ports, and the XHorse M-VCI (Mini-VCI) cable works as an adapter** (`mvci:`), by
  [@Oddiesea](https://github.com/Oddiesea). The picker reads the USB tree with `ioreg` and lists the `/dev/cu.*` device with the
  same vendor id, product id and product name Linux gives. The M-VCI is opened as raw 29-bit CAN at 500 kbit/s through
  [rmvci](https://github.com/FletcherD/rmvci), with hondascan's own ISO-TP on top; it is recognised by the USB product name
  `M-VCI`, not the FTDI ids that ELM327 cables share. Tested on a 2018 Fit/Jazz with an XHorse MVCI PRO J2534 clone.

## [0.7.0]

### Added
- **Brake pad maintenance mode for cars with an electric parking brake in the VSA/ABS unit** (suggested by a 2019 Odyssey owner
  replacing rear pads). Two new writing functions, `epb_pad_enter` and `epb_pad_leave`, do what Honda's diagnostic software does:
  they put the parking brake into pad-change mode and back to normal. Like every writing function they need your confirmation
  and the car's VIN, the battery must be above 10 V, and the car must answer the check Honda's software makes before it offers
  the function. Tested against a simulated car only; it has not been run on a real car yet. Cars with a separate parking brake
  unit are not covered.

## [0.6.2]

### Changed
- **The sidebar no longer has a "Share car details" tick box.** The question is asked once, the first time the app opens.
  Change the answer any time with `hondascan share on` / `off`.

## [0.6.1]

### Added
- **Opt-in problem report.** The first time the app opens, it asks whether to send a short report when something goes wrong,
  or when a car works for the first time (at most five a day): the errors the app ran into, the car's make, model and year from
  the VIN, the control units that answered, trouble codes and how the scan went. Never the VIN, port names, folders, driving
  data or anything personal. Nothing is sent unless you press Share; change it any time with
  `hondascan share on` / `off`, and see the exact report with `hondascan share preview`. Details on the
  [Privacy](https://github.com/huhwhatbruh/HondaDiagnosticSuite/wiki/Privacy) page.

### Changed
- **Live data with a system screen open is read once, not twice.** The Engine and Transmission cards on the Overview kept
  polling the same values as the open system screen of that control unit, so the adapter asked for them twice. The cards
  now leave those to the screen while it is open. On a slow adapter (ELM327) the screen updates faster.

### Fixed
- **A long session in which a control unit stopped answering kept growing in memory.** The recorder kept one entry per
  unanswered read; it now keeps a count per value.

### Removed
- The program-reflash groundwork added in 0.6.0. It was never wired to a command, and its frames were later found not to
  match what Honda's own tool sends. hondascan does not reprogram control units: it no longer enters the programming session
  or sends any program-download service.

## [0.6.0]

### Added
- The program-reflash wire sequence (unlock, erase, per-block transfer, finish) and a strict simulated control unit to test it
  against. Not wired to any command yet, and nothing has been sent to a real control unit.

### Fixed
- **Phone gateway: a request the phone was told had failed could still run later.** An actuator test started while a scan held
  the backend got a timeout answer and then ran up to a minute afterwards. Requests now carry an expiry and are dropped when it
  passes. A start that timed out is also covered by the stop-when-the-phone-goes-quiet rule.
- **Phone gateway: clearing trouble codes is held for a real car by the backend**, on the adapter connected at that moment, not on
  a cached snapshot; a clear goes only to a system the scan found.
- **Phone gateway: guessing the pairing code from many addresses at once** is held to 20 wrong codes a minute in total, and a phone
  that has already paired keeps its link meanwhile. The code is still sent unencrypted over Wi-Fi and Bluetooth: use the gateway
  only on a network you control, and set `HONDASCAN_PHONE_BLE=off` if you do not need Bluetooth.
- **GODIAG GD101 J2534 driver:** an empty frame from the adapter is skipped instead of being read as a stale command byte, and a
  failed baud-rate switch is reported instead of leaving the adapter in its ELM mode.
- **Write audit trail:** the outcome (cancelled, unconfirmed, error) no longer depends on the wording of an error message.

## [0.5.1]

### Fixed
- **ELM327 adapters: `Could not read: 1902ff: BUFFERFULL`.** Control units with long trouble-code lists (engine, transmission and
  ABS on a 2021 Civic) overran the adapter's buffer. The request is now asked again with the control unit told to send its frames
  further apart (up to 40 ms). Not yet tried on a real adapter.

### Added
- **Engine condition** (command line `condition`, desktop app Health screen): the newest recorded drive is compared with the car's
  own earlier drives, per operating regime, and unusual readings are listed with the trouble-code reasoning behind them.

## [0.5.0]

### Changed
- **The release is no longer read-only.** Clearing trouble codes, four actuator tests (radiator fan, A/C compressor clutch, 12 V
  battery fan, EVAP purge solenoid) and eight writing functions (the VTC learn, the first stage of the CVT inclination-sensor learn, the instrument
  cluster's maintenance resets) are in the release, each allowlisted per system, behind a confirmation at every step, with a
  time limit and control handed back to the control unit at the end. Only clearing codes has been run on a car; the actuator
  tests and the writing functions have not, so do not use them on yours. The desktop app shows the Tests and Writes tabs.
- Both Windows builds have run on a real Windows machine, one of them against a car.

## [0.4.0]

### Added
- A new desktop app (Qt): dials that sweep at key-on, a Honda-red accent, a black matte look, dialogs over a blurred app. The 64-bit
  Windows zip carries it with its Qt libraries. The 32-bit Windows zip is the command line only (Qt 6 has no 32-bit Windows build).
  Not yet run on a real Windows machine or a car.
- A build recipe for a macOS (Apple silicon) version of the app. No macOS archive was published, and it has **never been started on a Mac**.
- `hondascan preflight`: before a drive, checks that the adapter is real, the VIN is the one expected and the engine, ABS/VSA,
  power steering, SRS and meter computers answer. Exit code 1 if one does not.
- The scan sends the all-ECU wakeup that Honda's own tool sends (`3E 00` to `0x18DBEFF1`) before it asks each address, over raw
  CAN adapters. Whether it wakes ABS and power steering on a real car has not been tried.
- A session summary says "NOT ANSWERING" when a core system was silent, and the app shows a "SIMULATED CAR" badge.

### Changed
- ELM327 adapters: a damaged multi-frame reply (a frame missing, a line with extra or missing characters) is now refused and asked
  again with more time between the ECU's frames (5, 10, then 20 ms), where before a line with extra bytes was taken as data and
  a reply missing its last frame was dropped as "no answer" (public issue 9). Whether the longer spacing cures a given clone is
  unconfirmed; if the serial or Bluetooth link itself corrupts text, a wired adapter is the fix.
- A simulated adapter is never saved as the next adapter to open.
- Builds and tests are faster (nextest, a lighter SQLite in debug builds).

## [0.3.1]

### Added
- A 32-bit Windows archive (`windows-i686`), for 32-bit J2534 DLLs.
- A first probe of Honda's older K-line protocol (DIAG-H) in the source: `cargo run --bin diagh-session` wakes a system over a serial
  K-line cable, keeps it awake and stops it. Not in the release archives; only run against simulators.

## [0.3.0] - 2026-10-27

### Changed
- Trouble codes are read when you ask. A scan no longer reads them: the Overview's Trouble codes card has a **Read codes** button
  that opens a dialog where you tick the systems. A system that was not read shows as "Not read", never as clean.

## [0.2.1]

### Fixed
- Windows: light-grey edges and a white search box when Windows was in light mode.

## [0.2.0]

### Added
- A native Windows build (64-bit zip of `.exe` files).

## [0.1.3] - 2026-10-24

### Added
- `elm-obd`: generic OBD-II for cars before about 2008, read-only. Only run against a simulator.

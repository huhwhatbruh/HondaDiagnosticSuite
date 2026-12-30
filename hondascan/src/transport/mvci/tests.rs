use super::*;

use crate::probes::abs_probe::{Probe, ReadOutcome};
use crate::transport::{Adapter, RawCanAdapter};
use crate::uds::UdsClient;
use rmvci_core::codec::{frame, inner};
use rmvci_core::transport::mock::{MockClock, MockTransport, Step};
use rmvci_core::transport::Transport;
use rmvci_core::{DeviceConfig, ProtocolId::Can as CAN, TransportError};

const TX: u32 = 0x18DA28F1;
const RX: u32 = 0x18DAF128;
const DID: [u8; 3] = [0x22, 0x40, 0];
const SYNTHETIC: [u8; 8] = [0x5a; 8];

#[test]
fn the_mailbox_filter_is_exactly_the_honda_response_ids() {
    let (lo, hi) = (
        MAILBOX_PATTERN & MAILBOX_MASK,
        MAILBOX_PATTERN | !MAILBOX_MASK,
    );
    assert_eq!((lo, hi), (0x18DA_F100, 0x18DA_F1FF));
}

fn wire(data: &[u8]) -> Vec<u8> {
    frame::encode_encrypted(&SYNTHETIC, data).unwrap()
}

fn exchange(cmd: &[u8], reply: &[u8]) -> Step {
    Step::exchange(wire(cmd), wire(reply))
}

fn ack(cmd: &[u8]) -> Step {
    exchange(cmd, &[2, 0, cmd[2], 0])
}

fn request(payload: &[u8]) -> Step {
    request_to(TX, payload)
}

fn request_to(tx: u32, payload: &[u8]) -> Step {
    assert!((1..=7).contains(&payload.len()));
    let mut data = tx.to_be_bytes().to_vec();
    data.push(payload.len() as u8);
    data.extend(payload);
    data.resize(12, 0x55);
    ack(&inner::write_msg(CAN, 0x100, &data).unwrap())
}

fn poll(status: u32, id: u32, payload: &[u8]) -> Step {
    assert!((1..=7).contains(&payload.len()));
    let mut data = [0x55; 8];
    data[0] = payload.len() as u8;
    data[1..=payload.len()].copy_from_slice(payload);
    raw_poll(status, id, data)
}

fn raw_poll(status: u32, id: u32, data: [u8; 8]) -> Step {
    assert!((0x18DAF100..=0x18DAF1FF).contains(&id));
    let mut reply = vec![21, 0, 9];
    reply.extend(status.to_le_bytes());
    reply.extend([0; 4]);
    reply.extend(id.to_be_bytes());
    reply.extend(data);
    exchange(&inner::read_poll(CAN), &reply)
}

fn empty() -> Step {
    exchange(&inner::read_poll(CAN), &[2, 0, 9, 0x10])
}

// A single slow empty-buffer transaction leaves less than 50 ms in the
// initial 150 ms window. Later frames are queued on the adapter side,
// outside the host serial buffer that rmvci purges before each command.
struct Cable {
    mock: MockTransport,
    slow_empty: bool,
    delay_header: bool,
}

impl Transport for Cable {
    fn write_all(&mut self, buf: &[u8]) -> Result<(), TransportError> {
        if self.slow_empty && buf == wire(&inner::read_poll(CAN)) {
            self.delay_header = true;
            self.slow_empty = false;
        }
        self.mock.write_all(buf)
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, TransportError> {
        if std::mem::take(&mut self.delay_header) {
            assert!((Duration::from_millis(45)..=Duration::from_millis(150)).contains(&timeout));
            std::thread::sleep(timeout.saturating_sub(Duration::from_millis(25)));
        }
        self.mock.read(buf, timeout)
    }

    fn purge_rx(&mut self) -> Result<(), TransportError> {
        self.mock.purge_rx()
    }

    fn set_modem(&mut self, dtr: bool, rts: bool) -> Result<(), TransportError> {
        self.mock.set_modem(dtr, rts)
    }
}

fn exercise(script: Vec<Step>, slow_empty: bool, test: impl FnOnce(Arc<MvciBus>)) {
    let mut challenge = vec![9, 0, 1];
    challenge.extend(SYNTHETIC);
    let mut steps = vec![
        Step::exchange(frame::encode_plain(&[]).unwrap(), vec![]),
        Step::exchange(
            frame::encode_plain(&inner::identify()).unwrap(),
            frame::encode_plain(&challenge).unwrap(),
        ),
        exchange(&inner::read_version(), &[2, 0, 3, b'X']),
        ack(&inner::connect(CAN, 0x100, 500_000)),
        ack(&inner::start_filter(
            CAN,
            0xe7a00,
            1,
            &[255, 255, 255, 0],
            &[0x18, 0xda, 0xf1, 0],
            None,
            4,
        )
        .unwrap()),
    ];
    steps.extend(script);
    steps.push(ack(&inner::disconnect(CAN)));
    steps.push(ack(&inner::session_close()));
    let count = steps.len();
    let mock = MockTransport::new(steps);
    let events = mock.events();
    let cfg = DeviceConfig {
        clock: Arc::new(MockClock::default()),
        ..Default::default()
    };
    let device = Device::open_transport(
        Cable {
            mock,
            slow_empty,
            delay_header: false,
        },
        cfg,
    )
    .unwrap();
    let bus = Arc::new(MvciBus::from_device(device, None).unwrap());
    test(bus.clone());
    bus.close();
    assert_eq!(MockTransport::writes(&events).len(), count);
}

#[test]
fn one_filter_survives_multiple_listeners_and_queued_noise() {
    exercise(
        vec![
            request(&DID),
            empty(),
            poll(0x102, RX, &[0x62, 0x40, 0, 1]),
            poll(0x100, 0x18DAF1EF, &[0x62, 0x40, 0, 2]),
            poll(0x100, RX, &[0x62, 0x48, 0, 3]),
            poll(0, RX, &[0x62, 0x40, 0, 4]),
        ],
        false,
        |bus| {
            bus.listen(0x18DAF130);
            let p = Probe::new(Arc::new(RawCanAdapter::new(bus, "fake")));
            assert_eq!(
                p.read_did(TX, RX, 0x4000, 0.5).unwrap(),
                ReadOutcome::Positive(vec![0x62, 0x40, 0, 4])
            );
        },
    );
}

#[test]
fn below_floor_leaves_a_queued_abs_reply_for_the_next_poll() {
    exercise(vec![poll(0x100, RX, &[0x7e, 0])], false, |bus| {
        assert!(bus.recv(0.049).is_none());
        let f = bus.recv(0.25).unwrap();
        assert_eq!(f.can_id, RX);
        assert!(f.extended);
        assert_eq!(&f.data[..3], &[2, 0x7e, 0]);
    });
}

#[test]
fn identical_retry_can_consume_the_first_requests_late_reply() {
    // The second transmission generates no reply. A delayed first response
    // has the same address, service and DID as a genuine second response.
    exercise(
        vec![
            request(&DID),
            empty(),
            request(&DID),
            poll(0x100, RX, &[0x62, 0x40, 0, 7]),
        ],
        true,
        |bus| {
            let mut client = UdsClient::new(RawCanAdapter::new(bus, "fake").link(TX, RX));
            assert_eq!(client.read_did(0x4000).unwrap(), [7]);
        },
    );
}

#[test]
fn intervening_ping_consumes_a_late_abs_response_but_the_log_retains_it() {
    // Use a short first window to reproduce the end of a silent attempt.
    exercise(
        vec![
            request(&DID),
            empty(),
            request(&[0x3e, 0]),
            poll(0x100, RX, &[0x62, 0x40, 0, 7]),
            poll(0x100, RX, &[0x7e, 0]),
            request(&DID),
            poll(0x100, RX, &[0x7f, 0x22, 0x31]),
        ],
        true,
        |bus| {
            let dir =
                std::env::temp_dir().join(format!("mvci-ping-{}-{}", std::process::id(), now()));
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join("frames.log");
            let log = Arc::new(CaptureLog::at(&path).unwrap());
            *bus.core.log.lock().unwrap() = Some(log.clone());
            let p = Probe::new(Arc::new(RawCanAdapter::new(bus, "fake")));
            assert_eq!(
                p.read_did(TX, RX, 0x4000, 0.15).unwrap(),
                ReadOutcome::Silent
            );
            assert_eq!(
                p.read(TX, RX, &[0x3e, 0], 0.5).unwrap(),
                ReadOutcome::Positive(vec![0x7e, 0])
            );
            assert_eq!(
                p.read_did(TX, RX, 0x4000, 0.5).unwrap(),
                ReadOutcome::Negative(0x31)
            );
            log.detach();
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::remove_file(path).unwrap();
            std::fs::remove_dir(dir).unwrap();
            let lines: Vec<_> = text.lines().collect();
            assert_eq!(lines.len(), 6);
            assert!(lines[1].contains("18DA28F1#023E00"));
            assert!(lines[2].contains("18DAF128#0462400007") && lines[2].ends_with("; RX"));
            assert!(lines[3].contains("18DAF128#027E00"));
        },
    );
}

#[test]
fn gateway_negative_response_echoes_the_service_but_no_did() {
    // The two step-2 gateway reads share one physical address. A late
    // rejection of C000 cannot be distinguished from a rejection of C010.
    let (tx, rx) = (0x18daeff1, 0x18daf1ef);
    exercise(
        vec![
            request_to(tx, &[0x22, 0xc0, 0]),
            empty(),
            request_to(tx, &[0x22, 0xc0, 0x10]),
            poll(0x100, rx, &[0x7f, 0x22, 0x31]),
        ],
        true,
        |bus| {
            let p = Probe::new(Arc::new(RawCanAdapter::new(bus, "fake")));
            assert_eq!(
                p.read_did(tx, rx, 0xc000, 0.15).unwrap(),
                ReadOutcome::Silent
            );
            assert_eq!(
                p.read_did(tx, rx, 0xc010, 0.5).unwrap(),
                ReadOutcome::Negative(0x31)
            );
        },
    );
}

#[test]
fn malformed_poll_reply_ends_the_wait_like_silence() {
    // A ReadMsg declaring more data than arrived is a codec error.
    // The CanBus receive API has no distinct error result.
    exercise(
        vec![
            request(&DID),
            exchange(&inner::read_poll(CAN), &[21, 0, 9, 0]),
            poll(0x100, RX, &[0x62, 0x40, 0, 7]),
        ],
        false,
        |bus| {
            let p = Probe::new(Arc::new(RawCanAdapter::new(bus.clone(), "fake")));
            assert_eq!(
                p.read_did(TX, RX, 0x4000, 0.5).unwrap(),
                ReadOutcome::Silent
            );
            assert_eq!(bus.recv(0.25).unwrap().can_id, RX);
        },
    );
}

#[test]
fn late_abs_first_frame_gets_flow_control_even_during_tester_present() {
    // ISO-TP reassembles before UDS checks the service. A late first frame
    // on the right address can therefore trigger CTS during a ping.
    let cts = inner::write_msg(
        CAN,
        0x100,
        &[
            0x18, 0xda, 0x28, 0xf1, 0x30, 0, 0, 0x55, 0x55, 0x55, 0x55, 0x55,
        ],
    )
    .unwrap();
    exercise(
        vec![
            request(&DID),
            empty(),
            request(&[0x3e, 0]),
            raw_poll(0x100, RX, [0x10, 8, 0x62, 0x40, 0, 1, 2, 3]),
            ack(&cts),
            raw_poll(0x100, RX, [0x21, 4, 5, 0x55, 0x55, 0x55, 0x55, 0x55]),
            poll(0x100, RX, &[0x7e, 0]),
        ],
        true,
        |bus| {
            let p = Probe::new(Arc::new(RawCanAdapter::new(bus, "fake")));
            assert_eq!(
                p.read_did(TX, RX, 0x4000, 0.15).unwrap(),
                ReadOutcome::Silent
            );
            assert_eq!(
                p.read(TX, RX, &[0x3e, 0], 0.5).unwrap(),
                ReadOutcome::Positive(vec![0x7e, 0])
            );
        },
    );
}

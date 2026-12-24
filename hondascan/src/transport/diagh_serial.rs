//! Honda DIAG-H on a plain serial port: a USB-to-K-line cable at 9600 8N1, no J2534 id and no ELM involved. The baud is the one
//! HDS and the VCM firmware use for DIAG-H (README, "K-line systems": DiagHConnect 0x2580 = 9600; `test.dll` connects the DiagH ids
//! at 0x2580). Wake-up is HDS's stored message per row (`diagh::Profile`), sent as bytes; HDS's interface also sends an H/99 pulse
//! first unless the row turns `ESTABLISH_MODE_H99` off, and this layer does not (README, "vhonda_properties"). The DIAG-H
//! physical layer (`PHYSICAL_LAYER` = `DIAG_H` = 0) is DLC pin 14 by default (`DIAG_H_PIN`, whose `vhonda_properties.htm`
//! list is scoped to "the DIAG H line" only). `PHYSICAL_LAYER` = `ISO_K` = 1 rows use standard K-line pin 7 at their ISO_K
//! baud: `CM.DetermineSystem` sets `sysdata +44 = 1` and `+48 = baud` when the record's `+8` is 0 and `+12` (ISO_K baud)
//! is nonzero (`CM.pseudo.txt` 3075-3125); `Pop_Up_Hood` `sub_1830` calls it for PUH with `+8 = 0`, `+12 = 0x28A0`
//! (10400). This layer only moves bytes; `diagh::HalfDuplexLink` checks the echo a one-wire cable returns.
//!
//! `SerialLine::iso9141_slow_init` is the optional ISO 9141-2 5-baud slow init (Linux TIOCSBRK/TIOCCBRK, Windows
//! SetCommBreak/ClearCommBreak; serial break toggled at 200 ms per bit) that a dumb VAG KKL cable needs before the INFO
//! requests: address 0x33 at 5 baud, then 0x55, two key bytes (08 08 or 94 94), ~KB2 and inverted address (~0x33 = 0xCC)
//! at 10400 baud (ISO 9141-2 W1..W5; GitHub issue #20's VAG KKL trace).
use super::serial::SerialPort;
use crate::diagh::RawLine;
use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

pub const BAUD: u32 = 9600;

/// ISO 9141-2 5-baud init address (functional OBD address).
pub const SLOW_INIT_ADDRESS: u8 = 0x33;
const SLOW_INIT_BIT_MS: u64 = 200;
const SLOW_INIT_IDLE_MS: u64 = 300; // W5: idle before the address byte
const SLOW_INIT_W4_MS: u64 = 30; // between KB2 and the tester's ~KB2; ISO W4 is 25..50 ms
const SLOW_INIT_W1_TIMEOUT_S: f64 = 0.35; // sync 0x55 after W1 (20..300 ms)
const SLOW_INIT_W2_W3_TIMEOUT_S: f64 = 0.05; // each key byte (W2/W3 up to 20 ms)
const SLOW_INIT_W5_TIMEOUT_S: f64 = 0.30; // inverted address after ~KB2

/// What the ECU answered to an ISO 9141-2 slow init.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlowInit {
    pub address: u8,
    pub kb1: u8,
    pub kb2: u8,
    pub echo_bytes: usize,
}

impl SlowInit {
    /// The ECU's "ready to communicate" byte: the address inverted (~0x33 = 0xCC).
    pub fn ready_byte(&self) -> u8 {
        !self.address
    }
}

/// The 5-baud address waveform as (break on, ms) per bit: start bit (K low), 8 data bits LSB first (a 1 bit is K high,
/// a 0 bit is K low), stop bit (K high). 0x33 gives on 200, off 400, on 400, off 400, on 400, off 200 ms.
pub fn slow_init_bits(address: u8) -> [(bool, u32); 10] {
    let mut bits = [(false, SLOW_INIT_BIT_MS as u32); 10];
    bits[0] = (true, SLOW_INIT_BIT_MS as u32); // start bit = break on (line low)
    for (i, slot) in bits.iter_mut().enumerate().take(9).skip(1) {
        let one = (address >> (i - 1)) & 1 == 1;
        *slot = (!one, SLOW_INIT_BIT_MS as u32); // data 1 = break off (line high), 0 = break on
    }
    bits[9] = (false, SLOW_INIT_BIT_MS as u32); // stop bit
    bits
}

trait SlowInitPort {
    fn set_break(&self, on: bool) -> io::Result<()>;
    fn flush_input(&self) -> io::Result<()>;
    fn write(&self, data: &[u8]) -> io::Result<()>;
    fn read(&self, timeout: f64) -> Vec<u8>;
}

impl SlowInitPort for SerialPort {
    fn set_break(&self, on: bool) -> io::Result<()> {
        SerialPort::set_break(self, on)
    }
    fn flush_input(&self) -> io::Result<()> {
        SerialPort::flush_input(self)
    }
    fn write(&self, data: &[u8]) -> io::Result<()> {
        SerialPort::write(self, data, 1.0)
    }
    fn read(&self, timeout: f64) -> Vec<u8> {
        SerialPort::read(self, timeout)
    }
}

struct SlowReader<'a, P: SlowInitPort> {
    port: &'a P,
    buf: VecDeque<u8>,
}

impl<P: SlowInitPort> SlowReader<'_, P> {
    fn read_byte(&mut self, timeout: f64, what: &str) -> io::Result<u8> {
        let end = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        loop {
            if let Some(b) = self.buf.pop_front() {
                return Ok(b);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, format!("ISO 9141-2 slow init: {what} timed out")));
            }
            let got = self.port.read(left.as_secs_f64());
            if !got.is_empty() {
                self.buf.extend(got);
            }
        }
    }
}

fn slow_init_on<P: SlowInitPort>(port: &P, delay: &mut dyn FnMut(u64), address: u8) -> io::Result<SlowInit> {
    let result = (|| -> io::Result<SlowInit> {
        delay(SLOW_INIT_IDLE_MS);
        for (on, ms) in slow_init_bits(address) {
            port.set_break(on)?;
            delay(ms as u64);
        }
        // Stop bit just finished (line high). Drop break residue and the echo of the slow bits before the handshake.
        port.flush_input()?;
        let mut reader = SlowReader { port, buf: VecDeque::new() };
        let sync = reader.read_byte(SLOW_INIT_W1_TIMEOUT_S, "sync byte 0x55 within W1")?;
        if sync != 0x55 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("ISO 9141-2 slow init: sync byte was 0x{sync:02X}, expected 0x55"),
            ));
        }
        let kb1 = reader.read_byte(SLOW_INIT_W2_W3_TIMEOUT_S, "key byte 1 within W2")?;
        let kb2 = reader.read_byte(SLOW_INIT_W2_W3_TIMEOUT_S, "key byte 2 within W3")?;
        if kb1 != kb2 || !matches!(kb1, 0x08 | 0x94) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("ISO 9141-2 slow init: key bytes 0x{kb1:02X} 0x{kb2:02X} (expected 08 08 or 94 94)"),
            ));
        }
        delay(SLOW_INIT_W4_MS);
        let echo_byte = !kb2;
        port.write(&[echo_byte])?;
        let ready = !address;
        let end = Instant::now() + Duration::from_secs_f64(SLOW_INIT_W5_TIMEOUT_S);
        let mut echoes = 0usize;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("ISO 9141-2 slow init: no inverted address 0x{ready:02X} within W5"),
                ));
            }
            let b = reader.read_byte(left.as_secs_f64(), "inverted address 0xCC within W5")?;
            if b == echo_byte {
                echoes += 1; // one-wire cable echoes the tester's ~KB2
            } else if b == ready {
                return Ok(SlowInit { address, kb1, kb2, echo_bytes: echoes });
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("ISO 9141-2 slow init: expected inverted address 0x{ready:02X}, got 0x{b:02X}"),
                ));
            }
        }
    })();
    let _ = port.set_break(false); // never leave the K-line held low, even after a failed handshake
    result
}

pub struct SerialLine {
    port: SerialPort,
    pending: VecDeque<u8>, // the port may return more than one message's worth at a time
}

impl SerialLine {
    pub fn open(path: &str) -> io::Result<SerialLine> {
        Self::open_baud(path, BAUD)
    }

    /// Open the DIAG-H line at an explicit baud (PAT / row 133 uses HDS's 10400 ISO_K rate).
    pub fn open_baud(path: &str, baud: u32) -> io::Result<SerialLine> {
        Ok(SerialLine { port: SerialPort::open(path, baud)?, pending: VecDeque::new() })
    }

    pub fn lost(&self) -> bool {
        self.port.lost()
    }

    /// ISO 9141-2 5-baud slow init at 0x33 on the opened line (which must be at 10400 baud for the handshake): a VAG KKL
    /// needs this before INFO71/INFO72 reads. Linux and Windows (macOS refuses); no bytes are sent on the 10400-baud line
    /// after `~KB2` is answered except the handshake.
    pub fn iso9141_slow_init(&mut self) -> io::Result<SlowInit> {
        self.pending.clear();
        let mut delay = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
        slow_init_on(&self.port, &mut delay, SLOW_INIT_ADDRESS)
    }
}

impl RawLine for SerialLine {
    /// A failed write shows up as a missing echo (HalfDuplexLink) or a missing reply, so it is not reported twice here.
    fn write(&mut self, data: &[u8]) {
        let _ = self.port.write(data, 1.0);
    }

    fn read(&mut self, n: usize, timeout: f64) -> Vec<u8> {
        let end = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        while self.pending.len() < n && !self.port.lost() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            self.pending.extend(self.port.read(left.as_secs_f64()));
        }
        let k = n.min(self.pending.len());
        self.pending.drain(..k).collect()
    }
}

impl Drop for SerialLine {
    fn drop(&mut self) {
        self.port.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct MockPort {
        breaks: RefCell<Vec<bool>>,
        flushed: Cell<usize>,
        writes: RefCell<Vec<u8>>,
        reads: RefCell<VecDeque<Vec<u8>>>,
    }

    impl MockPort {
        fn new(reads: &[&[u8]]) -> MockPort {
            MockPort {
                breaks: RefCell::new(vec![]),
                flushed: Cell::new(0),
                writes: RefCell::new(vec![]),
                reads: RefCell::new(reads.iter().map(|r| r.to_vec()).collect()),
            }
        }
    }

    impl SlowInitPort for MockPort {
        fn set_break(&self, on: bool) -> io::Result<()> {
            self.breaks.borrow_mut().push(on);
            Ok(())
        }
        fn flush_input(&self) -> io::Result<()> {
            self.flushed.set(self.flushed.get() + 1);
            Ok(())
        }
        fn write(&self, data: &[u8]) -> io::Result<()> {
            self.writes.borrow_mut().extend_from_slice(data);
            Ok(())
        }
        fn read(&self, _timeout: f64) -> Vec<u8> {
            self.reads.borrow_mut().pop_front().unwrap_or_default()
        }
    }

    #[test]
    fn slow_init_bits_match_iso9141_address_33() {
        let bits = slow_init_bits(0x33);
        let ons: Vec<bool> = bits.iter().map(|b| b.0).collect();
        assert_eq!(ons, vec![true, false, false, true, true, false, false, true, true, false]);
        assert!(bits.iter().all(|b| b.1 == 200));
        // 0x33 LSB first: start low, 1,1,0,0,1,1,0,0, stop high -> merged on 200, off 400, on 400, off 400, on 400, off 200.
        let mut merged: Vec<(bool, u32)> = vec![];
        for &(on, ms) in &bits {
            if let Some(last) = merged.last_mut() {
                if last.0 == on {
                    last.1 += ms;
                    continue;
                }
            }
            merged.push((on, ms));
        }
        assert_eq!(merged, vec![(true, 200), (false, 400), (true, 400), (false, 400), (true, 400), (false, 200)]);
    }

    #[test]
    fn slow_init_accepts_echo_and_08_key_bytes_without_sleeping_in_the_test() {
        let port = MockPort::new(&[&[0x55, 0x08, 0x08], &[0xF7, 0xCC]]);
        let mut delays = vec![];
        let init = slow_init_on(&port, &mut |ms| delays.push(ms), 0x33).unwrap();
        assert_eq!(init, SlowInit { address: 0x33, kb1: 0x08, kb2: 0x08, echo_bytes: 1 });
        assert_eq!(init.ready_byte(), 0xCC);
        assert_eq!(port.writes.borrow().as_slice(), &[0xF7]);
        assert_eq!(port.flushed.get(), 1);
        let mut want_delays = vec![300u64];
        want_delays.extend(slow_init_bits(0x33).iter().map(|b| b.1 as u64));
        want_delays.push(30);
        assert_eq!(delays, want_delays);
        let mut want_breaks: Vec<bool> = slow_init_bits(0x33).iter().map(|b| b.0).collect();
        want_breaks.push(false); // always released after the handshake
        assert_eq!(*port.breaks.borrow(), want_breaks);
    }

    #[test]
    fn slow_init_accepts_94_key_bytes_without_echo() {
        let port = MockPort::new(&[&[0x55, 0x94, 0x94], &[0xCC]]);
        let init = slow_init_on(&port, &mut |_| {}, 0x33).unwrap();
        assert_eq!(init, SlowInit { address: 0x33, kb1: 0x94, kb2: 0x94, echo_bytes: 0 });
        assert_eq!(port.writes.borrow().as_slice(), &[0x6B]);
    }

    #[test]
    fn slow_init_refuses_wrong_sync_and_key_bytes_and_releases_break() {
        let port = MockPort::new(&[&[0x54]]);
        let err = slow_init_on(&port, &mut |_| {}, 0x33).unwrap_err().to_string();
        assert!(err.contains("sync byte was 0x54"), "{err}");
        assert_eq!(port.breaks.borrow().last(), Some(&false));
        let port = MockPort::new(&[&[0x55, 0x08, 0x94]]);
        let err = slow_init_on(&port, &mut |_| {}, 0x33).unwrap_err().to_string();
        assert!(err.contains("key bytes 0x08 0x94"), "{err}");
        assert_eq!(port.breaks.borrow().last(), Some(&false));
        let port = MockPort::new(&[&[0x55, 0x08, 0x08], &[0xCD]]);
        let err = slow_init_on(&port, &mut |_| {}, 0x33).unwrap_err().to_string();
        assert!(err.contains("expected inverted address 0xCC, got 0xCD"), "{err}");
        assert_eq!(port.breaks.borrow().last(), Some(&false));
    }
}

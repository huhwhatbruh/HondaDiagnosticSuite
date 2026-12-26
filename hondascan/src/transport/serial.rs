//! A raw serial port: termios on Unix, the Win32 comm API on Windows. One reader per port (a second one takes replies meant
//! for us and puts the adapter out of step), `read` returns what arrived within a timeout, `write` all of it or a timeout.
use super::can::secs;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

// 10400 is the K-line rate HDS uses for PAT (`VEHICLE.sub_1f94` sets ISO_K/0x28A0; README "K-line systems").
const BAUDS: [u32; 11] = [9600, 10400, 38400, 57600, 115200, 230400, 460800, 500000, 921600, 1000000, 2000000];

/// The port is held by another program.
pub fn busy() -> io::Error {
    #[cfg(unix)]
    return io::Error::from_raw_os_error(libc::EBUSY);
    #[cfg(windows)]
    return io::Error::from_raw_os_error(windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED as i32);
}

/// Windows opens a port that another program holds with ERROR_ACCESS_DENIED, or ERROR_SHARING_VIOLATION.
pub fn is_busy(e: &io::Error) -> bool {
    #[cfg(unix)]
    return e.raw_os_error() == Some(libc::EBUSY);
    #[cfg(windows)]
    return matches!(e.raw_os_error(), Some(5) | Some(32));
}

pub struct SerialPort {
    #[cfg(unix)]
    fd: libc::c_int,
    #[cfg(windows)]
    handle: isize,
    lost: AtomicBool,
}

impl SerialPort {
    pub fn supported_baud(baud: u32) -> bool {
        BAUDS.contains(&baud)
    }

    pub fn bauds() -> Vec<u32> {
        BAUDS.to_vec()
    }

    /// the port is gone: poll says HUP/ERR or a read hit EOF (Windows: a read or write failed).
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    fn lose(&self) {
        self.lost.store(true, Ordering::Relaxed);
    }
}

#[cfg(unix)]
mod sys {
    use super::*;

    /// OS family for baud planning, passed explicitly so unit tests on one Unix can check every Unix's plan.
    #[cfg_attr(not(test), allow(dead_code))] // `current()` builds one per target; unit tests build all three
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum BaudOs {
        Linux,
        MacOs,
        OtherUnix,
    }

    impl BaudOs {
        fn current() -> BaudOs {
            #[cfg(target_os = "linux")]
            {
                BaudOs::Linux
            }
            #[cfg(target_os = "macos")]
            {
                BaudOs::MacOs
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            {
                BaudOs::OtherUnix
            }
        }
    }

    /// How `open` applies a supported baud rate. `Standard` and `LinuxBother` do their whole setup in one call;
    /// `MacOsIoctl` applies `fallback` through termios + `tcsetattr` FIRST and only then issues `IOSSIOSPEED` for `baud`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum BaudPlan {
        Standard(libc::speed_t),
        LinuxBother(u32),
        MacOsIoctl { fallback: libc::speed_t, baud: u32 },
    }

    /// Pure baud plan (no fd touched): `None` means unsupported on that OS and `open` refuses it before opening the port.
    fn baud_plan(baud: u32, os: BaudOs) -> Option<BaudPlan> {
        Some(match baud {
            9600 => BaudPlan::Standard(libc::B9600),
            38400 => BaudPlan::Standard(libc::B38400),
            57600 => BaudPlan::Standard(libc::B57600),
            115200 => BaudPlan::Standard(libc::B115200),
            230400 => BaudPlan::Standard(libc::B230400),
            10400 => match os {
                // Linux termios has no B10400; open() uses termios2 BOTHER for it.
                BaudOs::Linux => BaudPlan::LinuxBother(10400),
                // macOS has no B10400 either; IOSSIOSPEED (`_IOW('T', 2, speed_t)`, `<IOKit/serial/ioss.h>`) sets both speeds
                // to an arbitrary rate after tcsetattr set a standard fallback. Refusing was the old fallback behaviour.
                BaudOs::MacOs => BaudPlan::MacOsIoctl { fallback: libc::B9600, baud: 10400 },
                // Other BSDs have no verified non-standard-baud path here: keep refusing 10400 rather than leaving the old speed.
                BaudOs::OtherUnix => return None,
            },
            #[cfg(target_os = "linux")]
            460800 => BaudPlan::Standard(libc::B460800),
            #[cfg(target_os = "linux")]
            500000 => BaudPlan::Standard(libc::B500000),
            #[cfg(target_os = "linux")]
            921600 => BaudPlan::Standard(libc::B921600),
            #[cfg(target_os = "linux")]
            1000000 => BaudPlan::Standard(libc::B1000000),
            #[cfg(target_os = "linux")]
            2000000 => BaudPlan::Standard(libc::B2000000),
            // The BSDs and macOS have no B constants above 230400: there speed_t is the baud rate itself.
            #[cfg(not(target_os = "linux"))]
            460800 | 500000 | 921600 | 1000000 | 2000000 => BaudPlan::Standard(baud.into()),
            _ => return None,
        })
    }

    /// Darwin `_IOW('T', 2, speed_t)` from `<sys/ttycom.h>` via `<sys/ioccom.h>` (`IOSerialFamily` `ioss.h`):
    /// `_IOC(IOC_IN, 'T', 2, sizeof(speed_t))` with `IOC_IN = 0x8000_0000`, `IOCPARM_MASK = 0x1fff`, group in bits 8..15,
    /// number in bits 0..7 and length in bits 16..28. For `speed_t` of 8 bytes (LP64 macOS, `libc::speed_t = c_ulong`) this is
    /// `0x8008_5402` (`IOSSIOSPEED_64`); for 4 bytes it is `0x8004_5402` (`IOSSIOSPEED_32`). Both are accepted by
    /// `IOSerialBSDClient::iossioctl` (`IOSSIOSPEED_32` / `IOSSIOSPEED_64` cases); we pass a native `speed_t` with the matching
    /// native length in the command, as Apple's own `IOSerialTestLib.c` `_testIOSSIOSPEEDIoctl` does (`ioctl(fd, IOSSIOSPEED, &speed)`).
    #[cfg(any(target_os = "macos", test))]
    const fn iossiospeed_for(speed_size: usize) -> libc::c_ulong {
        const IOC_IN: libc::c_ulong = 0x8000_0000;
        const IOCPARM_MASK: usize = 0x1fff;
        IOC_IN | (((speed_size & IOCPARM_MASK) as libc::c_ulong) << 16) | ((b'T' as libc::c_ulong) << 8) | 2
    }

    #[cfg(target_os = "macos")]
    const IOSSIOSPEED: libc::c_ulong = iossiospeed_for(std::mem::size_of::<libc::speed_t>());

    /// Linux `struct termios2` (asm-generic): the kernel's custom-baud interface (same ioctls as `probes/gd101_hello.rs`).
    #[cfg(target_os = "linux")]
    #[repr(C)]
    #[derive(Default)]
    struct Termios2 {
        iflag: u32,
        oflag: u32,
        cflag: u32,
        lflag: u32,
        line: u8,
        cc: [u8; 19],
        ispeed: u32,
        ospeed: u32,
    }

    #[cfg(target_os = "linux")]
    fn set_custom_baud(fd: libc::c_int, baud: u32) -> io::Result<()> {
        const TCGETS2: libc::c_ulong = 0x802C542A;
        const TCSETS2: libc::c_ulong = 0x402C542B;
        const BOTHER: u32 = 0o010000;
        const CBAUD: u32 = 0o010017;
        let mut t = Termios2::default();
        if unsafe { libc::ioctl(fd, TCGETS2, &mut t as *mut Termios2) } < 0 {
            return Err(io::Error::last_os_error());
        }
        t.cflag = (t.cflag & !(CBAUD | libc::CSIZE | libc::PARENB | libc::CSTOPB | libc::CRTSCTS))
            | BOTHER | libc::CS8 | libc::CREAD | libc::CLOCAL;
        (t.iflag, t.oflag, t.lflag, t.cc) = (0, 0, 0, [0; 19]);
        (t.ispeed, t.ospeed) = (baud, baud);
        if unsafe { libc::ioctl(fd, TCSETS2, &t as *const Termios2) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// 8N1 raw (no parity, one stop bit, no flow control: `CS8 | CREAD | CLOCAL`, raw input/output/local flags) at a standard speed.
    fn set_termios_speed(fd: libc::c_int, speed: libc::speed_t) -> io::Result<()> {
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut t) != 0 {
                return Err(io::Error::last_os_error());
            }
            t.c_iflag = 0;
            t.c_oflag = 0;
            t.c_cflag = libc::CS8 | libc::CREAD | libc::CLOCAL;
            t.c_lflag = 0; // raw
            if libc::cfsetspeed(&mut t, speed) != 0 {
                return Err(io::Error::last_os_error());
            }
            t.c_cc[libc::VMIN] = 0;
            t.c_cc[libc::VTIME] = 0;
            if libc::tcsetattr(fd, libc::TCSANOW, &t) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    /// macOS `IOSSIOSPEED` ioctl with a native `speed_t`: sets BOTH input and output speed (`IOSerialBSDClient.cpp` sets
    /// `tp->t_ispeed = tp->t_ospeed = speed` and emits `PD_E_DATA_RATE`). Must run AFTER `tcsetattr` succeeded: a later
    /// `tcsetattr` with the termios speed would overwrite the custom rate (also why `serialport` runs it after `tcsetattr`).
    #[cfg(target_os = "macos")]
    fn set_iossiospeed(fd: libc::c_int, baud: u32) -> io::Result<()> {
        let speed: libc::speed_t = baud.into();
        if unsafe { libc::ioctl(fd, IOSSIOSPEED, &speed as *const libc::speed_t) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    impl SerialPort {
        pub fn open(path: &str, baud: u32) -> io::Result<SerialPort> {
            let plan = baud_plan(baud, BaudOs::current()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("unsupported baud {baud}")))?;
            let c = std::ffi::CString::new(path).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            unsafe {
                // one reader only: a second one (another hondascan, ModemManager probing with AT commands) takes replies
                // meant for us and puts the adapter out of step. TIOCEXCL refuses later opens, flock another hondascan.
                let fd = libc::open(c.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK);
                if fd < 0 {
                    let e = io::Error::last_os_error();
                    return Err(if is_busy(&e) { busy() } else { e });
                }
                if libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) < 0 || libc::ioctl(fd, libc::TIOCEXCL as _) < 0 {
                    libc::close(fd);
                    return Err(busy());
                }
                let configured = match plan {
                    BaudPlan::Standard(speed) => set_termios_speed(fd, speed),
                    BaudPlan::LinuxBother(baud) => {
                        #[cfg(target_os = "linux")]
                        {
                            set_custom_baud(fd, baud)
                        }
                        #[cfg(not(target_os = "linux"))]
                        {
                            Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unsupported baud {baud}")))
                        }
                    }
                    BaudPlan::MacOsIoctl { fallback, baud } => {
                        #[cfg(target_os = "macos")]
                        {
                            // Documented Apple order: fallback termios + tcsetattr first, then IOSSIOSPEED. 8N1 c_cflag is set above.
                            set_termios_speed(fd, fallback).and_then(|()| set_iossiospeed(fd, baud))
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            let _ = (fallback, baud);
                            Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unsupported baud {baud}")))
                        }
                    }
                };
                if let Err(e) = configured {
                    libc::ioctl(fd, libc::TIOCNXCL as _);
                    libc::close(fd);
                    return Err(e);
                }
                libc::tcflush(fd, libc::TCIOFLUSH);
                Ok(SerialPort { fd, lost: AtomicBool::new(false) })
            }
        }

        /// All of `data`, or ETIMEDOUT when the device takes nothing for `timeout`.
        pub fn write(&self, data: &[u8], timeout: f64) -> io::Result<()> {
            let end = Instant::now() + secs(timeout);
            let mut rest = data;
            while !rest.is_empty() {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::Error::from_raw_os_error(libc::ETIMEDOUT));
                }
                let mut p = libc::pollfd { fd: self.fd, events: libc::POLLOUT, revents: 0 };
                unsafe { libc::poll(&mut p, 1, left.as_millis().max(1) as i32) };
                let n = unsafe { libc::write(self.fd, rest.as_ptr() as *const _, rest.len()) };
                if n < 0 {
                    if io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock {
                        std::thread::sleep(std::time::Duration::from_millis(10)); // writable per poll, then EAGAIN: wait again
                        continue;
                    }
                    return Err(io::Error::last_os_error());
                }
                rest = &rest[n as usize..];
            }
            Ok(())
        }

        /// Bytes that arrived within `timeout`, or empty. USB CDC ports can report readable and then fail with EAGAIN;
        /// that is "nothing yet", not an error, and not lost: only HUP/ERR from the poll or EOF from the read set `lost`.
        pub fn read(&self, timeout: f64) -> Vec<u8> {
            let mut p = libc::pollfd { fd: self.fd, events: libc::POLLIN, revents: 0 };
            let ms = (timeout.max(0.0) * 1000.0).ceil().min(i32::MAX as f64) as i32;
            if unsafe { libc::poll(&mut p, 1, ms) } <= 0 {
                return vec![];
            }
            if p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                self.lose(); // unplugged, or the driver gave the port up
                return vec![];
            }
            let mut buf = [0u8; 4096];
            let n = unsafe { libc::read(self.fd, buf.as_mut_ptr() as *mut _, buf.len()) };
            if n > 0 { buf[..n as usize].to_vec() } else if n == 0 {
                self.lose(); // EOF: the adapter is gone
                vec![]
            } else if matches!(io::Error::last_os_error().kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) {
                vec![] // nothing yet, as before
            } else {
                self.lose();
                vec![]
            }
        }

        /// Start/stop a break (TX held low), the USB K-line adapter's 5-baud slow-init bit-bang on Linux.
        #[cfg(target_os = "linux")]
        pub fn set_break(&self, on: bool) -> io::Result<()> {
            let req = if on { libc::TIOCSBRK } else { libc::TIOCCBRK };
            if unsafe { libc::ioctl(self.fd, req as _) } < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        #[cfg(not(target_os = "linux"))]
        pub fn set_break(&self, _on: bool) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "ISO 9141-2 slow init is implemented on Linux and Windows only"))
        }

        /// Drop bytes already received (break residue and echoes) before the 10400-baud handshake.
        #[cfg(target_os = "linux")]
        pub fn flush_input(&self) -> io::Result<()> {
            if unsafe { libc::tcflush(self.fd, libc::TCIFLUSH) } != 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        #[cfg(not(target_os = "linux"))]
        pub fn flush_input(&self) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "ISO 9141-2 slow init is implemented on Linux and Windows only"))
        }

        pub fn close(&self) {
            unsafe {
                libc::ioctl(self.fd, libc::TIOCNXCL as _); // the flag outlives us while another fd is open (a pty)
                libc::close(self.fd);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn baud_plans_match_each_unixs_10400_mechanism() {
            assert_eq!(baud_plan(10400, BaudOs::Linux), Some(BaudPlan::LinuxBother(10400)));
            assert_eq!(baud_plan(10400, BaudOs::MacOs), Some(BaudPlan::MacOsIoctl { fallback: libc::B9600, baud: 10400 }));
            // Unverified on the other BSDs: keep the previous refusal instead of guessing an ioctl.
            assert_eq!(baud_plan(10400, BaudOs::OtherUnix), None);
            #[cfg(target_os = "macos")]
            assert_eq!(libc::B9600, 9600); // Darwin termios.h: B constants equal the numeric baud rate
        }

        #[test]
        fn iossiospeed_matches_the_darwin_ioccom_encoding() {
            // XNU bsd/sys/ioccom.h: _IOW('T', 2, speed_t) = IOC_IN(0x8000_0000) | (sizeof(speed_t) << 16) | ('T' << 8) | 2.
            // IOSerialFamily ioss.h also names these explicitly as IOSSIOSPEED_64 and IOSSIOSPEED_32; iossioctl handles both.
            assert_eq!(iossiospeed_for(8), 0x8008_5402);
            assert_eq!(iossiospeed_for(4), 0x8004_5402);
            #[cfg(target_os = "macos")]
            {
                // libc crate on Apple: `pub type speed_t = c_ulong` (src/unix/bsd/apple/mod.rs) -> 8 bytes on LP64 macOS.
                assert_eq!(std::mem::size_of::<libc::speed_t>(), 8);
                assert_eq!(IOSSIOSPEED, 0x8008_5402);
            }
        }

        #[test]
        fn standard_bauds_keep_their_b_constants() {
            for (b, c) in [
                (9600u32, libc::B9600),
                (38400, libc::B38400),
                (57600, libc::B57600),
                (115200, libc::B115200),
                (230400, libc::B230400),
            ] {
                for os in [BaudOs::Linux, BaudOs::MacOs, BaudOs::OtherUnix] {
                    assert_eq!(baud_plan(b, os), Some(BaudPlan::Standard(c)));
                }
            }
        }

        #[test]
        fn unsupported_bauds_are_none_on_every_plan_target() {
            for os in [BaudOs::Linux, BaudOs::MacOs, BaudOs::OtherUnix] {
                for b in [0u32, 1, 9601, 19200, 10401, 12345, 50_000_000, u32::MAX] {
                    assert_eq!(baud_plan(b, os), None, "baud {b} on {os:?} should be None");
                }
            }
            // 19200 is not in BAUDS either: the public list and plan agree.
            for b in 0u32..=20_000u32 {
                assert_eq!(baud_plan(b, BaudOs::Linux).is_some(), SerialPort::supported_baud(b), "mismatch at {b}");
            }
        }

        #[test]
        fn open_refuses_unsupported_baud_before_touching_the_device_path() {
            for b in [0u32, 19200, 12345] {
                let e = SerialPort::open("/nonexistent/hondascan-serial-test-port", b).err().expect("unsupported baud must fail");
                assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
                assert_eq!(e.to_string(), format!("unsupported baud {b}"));
            }
            // 10400 passes the Linux baud gate (so a missing device fails with NotFound, not InvalidInput).
            let e = SerialPort::open("/nonexistent/hondascan-serial-test-port", 10400).err().expect("missing path must fail");
            assert_eq!(e.kind(), io::ErrorKind::NotFound);
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use windows_sys::Win32::Devices::Communication::{ClearCommBreak, GetCommState, PurgeComm, SetCommBreak, SetCommState, SetCommTimeouts, COMMTIMEOUTS, DCB, PURGE_RXCLEAR, PURGE_TXCLEAR};
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING};

    /// How long one ReadFile / WriteFile waits. `read` and `write` repeat until their own deadline, so the timeouts set on
    /// the handle once at open are the same for both and never change while another thread is inside a call.
    const SLICE_MS: u32 = 5;
    const DCB_BINARY: u32 = 1; // fBinary
    const DCB_DTR_ENABLE: u32 = 1 << 4; // fDtrControl = DTR_CONTROL_ENABLE: a Unix open raises DTR and RTS too
    const DCB_RTS_ENABLE: u32 = 1 << 12; // fRtsControl = RTS_CONTROL_ENABLE

    /// COM10 and up only open as `\\.\COM10`; the prefix does no harm on the lower numbers.
    fn device_path(path: &str) -> String {
        if path.starts_with(r"\\") { path.to_string() } else { format!(r"\\.\{path}") }
    }

    impl SerialPort {
        fn raw(&self) -> windows_sys::Win32::Foundation::HANDLE {
            self.handle as windows_sys::Win32::Foundation::HANDLE
        }

        pub fn open(path: &str, baud: u32) -> io::Result<SerialPort> {
            if !SerialPort::supported_baud(baud) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unsupported baud {baud}")));
            }
            let wide: Vec<u16> = device_path(path).encode_utf16().chain(Some(0)).collect();
            // share mode 0: nobody else may open the port while we hold it (the Windows counterpart of TIOCEXCL + flock)
            let h = unsafe { CreateFileW(wide.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, std::ptr::null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut()) };
            if h == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let port = SerialPort { handle: h as isize, lost: AtomicBool::new(false) };
            let configured = unsafe {
                let mut dcb: DCB = std::mem::zeroed();
                dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
                let mut ok = GetCommState(h, &mut dcb) != 0;
                dcb.BaudRate = baud;
                dcb.ByteSize = 8;
                dcb.Parity = 0; // NOPARITY
                dcb.StopBits = 0; // ONESTOPBIT
                dcb._bitfield = DCB_BINARY | DCB_DTR_ENABLE | DCB_RTS_ENABLE; // no flow control, no software handshake, no parity check
                ok &= SetCommState(h, &dcb) != 0;
                // ReadIntervalTimeout and Multiplier MAXDWORD with a constant: return at once with what is there, else wait
                // up to the constant for the first byte
                let t = COMMTIMEOUTS { ReadIntervalTimeout: u32::MAX, ReadTotalTimeoutMultiplier: u32::MAX, ReadTotalTimeoutConstant: SLICE_MS, WriteTotalTimeoutMultiplier: 0, WriteTotalTimeoutConstant: SLICE_MS };
                ok &= SetCommTimeouts(h, &t) != 0;
                ok
            };
            if !configured {
                let e = io::Error::last_os_error();
                port.close();
                return Err(e);
            }
            unsafe { PurgeComm(h, PURGE_RXCLEAR | PURGE_TXCLEAR) };
            Ok(port)
        }

        /// All of `data`, or a TimedOut error when the device takes nothing for `timeout`.
        pub fn write(&self, data: &[u8], timeout: f64) -> io::Result<()> {
            let end = Instant::now() + secs(timeout);
            let mut rest = data;
            while !rest.is_empty() {
                if end.saturating_duration_since(Instant::now()).is_zero() {
                    return Err(io::Error::from(io::ErrorKind::TimedOut));
                }
                let mut n = 0u32;
                let ok = unsafe { WriteFile(self.raw(), rest.as_ptr(), rest.len().min(u32::MAX as usize) as u32, &mut n, std::ptr::null_mut()) };
                if ok == 0 {
                    self.lose();
                    return Err(io::Error::last_os_error());
                }
                rest = &rest[n as usize..]; // fewer than asked when the write timed out: ask again until the deadline
            }
            Ok(())
        }

        /// Bytes that arrived within `timeout`, or empty. A failed read means the adapter is gone (unplugged USB serial).
        pub fn read(&self, timeout: f64) -> Vec<u8> {
            let end = Instant::now() + secs(timeout);
            let mut buf = [0u8; 4096];
            loop {
                let mut n = 0u32;
                let ok = unsafe { ReadFile(self.raw(), buf.as_mut_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()) };
                if ok == 0 {
                    self.lose();
                    return vec![];
                }
                if n > 0 {
                    return buf[..n as usize].to_vec();
                }
                if Instant::now() >= end {
                    return vec![];
                }
            }
        }

        /// Start/stop a break (TX held low), the USB K-line adapter's 5-baud slow-init bit-bang on Windows.
        pub fn set_break(&self, on: bool) -> io::Result<()> {
            let ok = unsafe { if on { SetCommBreak(self.raw()) } else { ClearCommBreak(self.raw()) } };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        /// Drop bytes already received (break residue and echoes) before the 10400-baud handshake.
        pub fn flush_input(&self) -> io::Result<()> {
            if unsafe { PurgeComm(self.raw(), PURGE_RXCLEAR) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        pub fn close(&self) {
            unsafe { CloseHandle(self.raw()) };
        }
    }
}

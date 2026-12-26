//! SAE J2534-1 (PassThru) devices through a native shared library. Port of hondascan/transport/j2534.py.
//!
//! The device is used as a raw CAN interface: a CAN channel (protocol 5, 29-bit ids, 500 kbit/s) with a pass filter on HDS's
//! receive mailbox 0x18DAF100 / 0x1FFFFF00, and hondascan's own ISO-TP on top. The frames are then byte-identical to the other raw
//! adapters (0x55 padding, flow control 30 00 00), and the capture log and replay work unchanged. The device's own ISO 15765 layer
//! is not used: it would hide the frames and pad them with its own byte.
//!
//! The library must export the J2534 C API. On Linux that is a shared library with the C calling convention; for the GODIAG GD101
//! it is hondascan's own driver, gd101_j2534.c (C: it is a C API; `gd101_library()` builds it once with the system C compiler),
//! and other devices with a Linux J2534 library work as `j2534:/path/to/lib.so`. On Windows it is the maker's J2534 DLL, named by
//! path or by the name it registered under HKLM\SOFTWARE\PassThruSupport.04.04 (`registered_libraries()`). The function types are
//! `extern "system"`: stdcall on 32-bit Windows, where the J2534 DLLs use it, and the plain C convention everywhere else (x86_64 has
//! one, so stdcall and C are the same there). Most of those DLLs are 32-bit and load only into a 32-bit hondascan.
use super::can::{now, BusCore, CanBus, CanFrame, CaptureLog, CAN_EFF_MASK};
use crate::diagh::{DiagHError, DiagHLink};
use std::ffi::{c_char, c_long, c_ulong, c_void};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PROTOCOL_CAN: c_ulong = 5;
/// SAE J2534-2/4_0500 HONDA_DIAGH (`0x800B`): Honda's single-wire 9600 baud DIAG-H line, no 5-baud/fast init.
pub const PROTOCOL_HONDA_DIAGH: c_ulong = 0x800B;
/// J2534 connect flag: the VCI neither generates nor verifies the ISO 9141/14230 checksum (HDS connects DIAG-H with it).
pub const ISO9141_NO_CHECKSUM: c_ulong = 0x200;
/// J2534 connect flag: 29-bit CAN ids (CAN only; forbidden for HONDA_DIAGH).
pub const CAN_29BIT_ID: c_ulong = 0x100;
pub const TX_MSG_TYPE: c_ulong = 0x01; // RxStatus: our own transmission echoed back
pub const START_OF_MESSAGE: c_ulong = 0x02; // RxStatus: an indication that a frame has begun, no data
pub const PASS_FILTER: c_ulong = 1;
pub const IOCTL_READ_VBATT: c_ulong = 3;
pub const IOCTL_SET_CONFIG: c_ulong = 2;
/// SET_CONFIG parameter (J2534-2): the DLC pins of a `_PS` protocol, primary pin in bits 15-8.
pub const J1962_PINS: c_ulong = 0x8001;
/// Largest DIAG-H message this link carries (the `PASSTHRU_MSG` data buffer).
pub const DIAGH_MAX: usize = 4128;
pub const STATUS_NOERROR: c_long = 0;
pub const ERR_TIMEOUT: u32 = 0x09;
pub const ERR_BUFFER_EMPTY: u32 = 0x10;

pub fn error_name(code: u32) -> Option<&'static str> {
    Some(match code {
        0x01 => "ERR_NOT_SUPPORTED", 0x02 => "ERR_INVALID_CHANNEL_ID", 0x03 => "ERR_INVALID_PROTOCOL_ID", 0x04 => "ERR_NULL_PARAMETER",
        0x05 => "ERR_INVALID_IOCTL_VALUE", 0x06 => "ERR_INVALID_FLAGS", 0x07 => "ERR_FAILED", 0x08 => "ERR_DEVICE_NOT_CONNECTED",
        0x09 => "ERR_TIMEOUT", 0x0A => "ERR_INVALID_MSG", 0x0B => "ERR_INVALID_TIME_INTERVAL", 0x0C => "ERR_EXCEEDED_LIMIT",
        0x0D => "ERR_INVALID_MSG_ID", 0x0E => "ERR_DEVICE_IN_USE", 0x0F => "ERR_INVALID_IOCTL_ID", 0x10 => "ERR_BUFFER_EMPTY",
        0x11 => "ERR_BUFFER_FULL", 0x12 => "ERR_BUFFER_OVERFLOW", 0x13 => "ERR_PIN_INVALID", 0x14 => "ERR_CHANNEL_IN_USE",
        0x15 => "ERR_MSG_PROTOCOL_ID", 0x16 => "ERR_INVALID_FILTER_ID", 0x17 => "ERR_NO_FLOW_CONTROL", 0x18 => "ERR_NOT_UNIQUE",
        0x19 => "ERR_INVALID_BAUDRATE", 0x1A => "ERR_INVALID_DEVICE_ID",
        _ => return None,
    })
}

/// A failed PassThru call (Python's J2534Error, an OSError).
#[derive(Debug, Clone)]
pub struct J2534Error {
    pub code: u32,
    pub message: String,
}

impl J2534Error {
    pub fn new(call: &str, code: u32, text: &str) -> J2534Error {
        let name = error_name(code).map_or_else(|| format!("error 0x{code:02X}"), String::from);
        J2534Error { code, message: format!("{call}: {name}{}", if text.is_empty() { String::new() } else { format!(" {text}") }) }
    }

    pub fn other(message: impl Into<String>) -> J2534Error {
        J2534Error { code: 0, message: message.into() }
    }
}

impl std::fmt::Display for J2534Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for J2534Error {}

impl From<J2534Error> for io::Error {
    fn from(e: J2534Error) -> Self {
        io::Error::other(e)
    }
}

#[repr(C)]
pub struct PassThruMsg {
    pub protocol_id: c_ulong,
    pub rx_status: c_ulong,
    pub tx_flags: c_ulong,
    pub timestamp: c_ulong,
    pub data_size: c_ulong,
    pub extra_data_index: c_ulong,
    pub data: [u8; 4128],
}

impl PassThruMsg {
    pub fn empty() -> Box<PassThruMsg> {
        Box::new(PassThruMsg { protocol_id: 0, rx_status: 0, tx_flags: 0, timestamp: 0, data_size: 0, extra_data_index: 0, data: [0; 4128] })
    }

    pub fn can(can_id: u32, data: &[u8], flags: c_ulong) -> Box<PassThruMsg> {
        let mut m = PassThruMsg::empty();
        m.protocol_id = PROTOCOL_CAN;
        m.tx_flags = flags;
        let mut raw = can_id.to_be_bytes().to_vec();
        raw.extend(data);
        m.data[..raw.len()].copy_from_slice(&raw);
        m.data_size = raw.len() as c_ulong;
        m
    }

    /// One HONDA_DIAGH message: the complete DIAG-H bytes (header, data, checksum) in `Data`, TxFlags 0.
    pub fn diagh(message: &[u8]) -> Result<Box<PassThruMsg>, J2534Error> {
        if !(3..=DIAGH_MAX).contains(&message.len()) {
            return Err(J2534Error::other(format!("DIAG-H message length {} is outside 3..={DIAGH_MAX}", message.len())));
        }
        let mut m = PassThruMsg::empty();
        m.protocol_id = PROTOCOL_HONDA_DIAGH;
        m.tx_flags = 0;
        m.data[..message.len()].copy_from_slice(message);
        m.data_size = message.len() as c_ulong;
        Ok(m)
    }
}

type Open = unsafe extern "system" fn(*const c_void, *mut c_ulong) -> c_long;
type Close = unsafe extern "system" fn(c_ulong) -> c_long;
type Connect = unsafe extern "system" fn(c_ulong, c_ulong, c_ulong, c_ulong, *mut c_ulong) -> c_long;
type Rw = unsafe extern "system" fn(c_ulong, *mut PassThruMsg, *mut c_ulong, c_ulong) -> c_long;
type StartFilter = unsafe extern "system" fn(c_ulong, c_ulong, *mut PassThruMsg, *mut PassThruMsg, *mut PassThruMsg, *mut c_ulong) -> c_long;
type StopFilter = unsafe extern "system" fn(c_ulong, c_ulong) -> c_long;
type Ioctl = unsafe extern "system" fn(c_ulong, c_ulong, *mut c_void, *mut c_void) -> c_long;
type ReadVersion = unsafe extern "system" fn(c_ulong, *mut c_char, *mut c_char, *mut c_char) -> c_long;
type LastError = unsafe extern "system" fn(*mut c_char) -> c_long;

/// The PassThru functions of one library; every call returns J2534Error on a non-zero status.
pub struct J2534Library {
    pub path: String,
    _lib: libloading::Library, // keeps the code mapped for the function pointers below
    open: Open,
    close: Close,
    connect: Connect,
    disconnect: Close,
    read: Rw,
    write: Rw,
    start_filter: StartFilter,
    stop_filter: StopFilter,
    ioctl: Ioctl,
    read_version: ReadVersion,
    last_error: LastError,
}

fn buf_text(b: &[c_char]) -> String {
    let bytes: Vec<u8> = b.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    bytes.iter().map(|x| if *x < 0x80 { *x as char } else { '\u{fffd}' }).collect()
}

impl J2534Library {
    pub fn load(path: &str) -> Result<J2534Library, J2534Error> {
        unsafe {
            // A vendor J2534 DLL (Xhorse HONDAJ2534.dll, GODIAG_PT32.dll, ...) often depends on its own runtime DLLs
            // in the same folder; a plain LoadLibraryExW (flag 0) resolves those dependencies only on the standard
            // search path, so loading one from e.g. C:\ProgramData\Xhorse\Apps\HONDA\ fails with ERROR_MOD_NOT_FOUND,
            // surfaced as "LoadLibraryExW failed". LOAD_WITH_ALTERED_SEARCH_PATH starts the dependency search in the
            // loaded DLL's own directory, so its siblings resolve. On other platforms Library::new is the dlopen path.
            #[cfg(windows)]
            let lib = {
                use libloading::os::windows::{Library as WinLib, LOAD_WITH_ALTERED_SEARCH_PATH};
                WinLib::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH).map(libloading::Library::from)
            };
            #[cfg(not(windows))]
            let lib = libloading::Library::new(path);
            let lib = lib.map_err(|e| J2534Error::other(format!("{path}: {e}{}", wrong_bitness_hint(&e))))?;
            macro_rules! sym {
                ($name:literal, $t:ty) => {
                    *lib.get::<$t>(concat!($name, "\0").as_bytes()).map_err(|e| J2534Error::other(format!("{path}: {e}")))?
                };
            }
            Ok(J2534Library {
                path: path.into(),
                open: sym!("PassThruOpen", Open),
                close: sym!("PassThruClose", Close),
                connect: sym!("PassThruConnect", Connect),
                disconnect: sym!("PassThruDisconnect", Close),
                read: sym!("PassThruReadMsgs", Rw),
                write: sym!("PassThruWriteMsgs", Rw),
                start_filter: sym!("PassThruStartMsgFilter", StartFilter),
                stop_filter: sym!("PassThruStopMsgFilter", StopFilter),
                ioctl: sym!("PassThruIoctl", Ioctl),
                read_version: sym!("PassThruReadVersion", ReadVersion),
                last_error: sym!("PassThruGetLastError", LastError),
                _lib: lib,
            })
        }
    }

    fn last_error(&self) -> String {
        let mut buf = [0 as c_char; 80];
        if unsafe { (self.last_error)(buf.as_mut_ptr()) } == STATUS_NOERROR { buf_text(&buf) } else { String::new() }
    }

    fn check(&self, name: &str, code: c_long) -> Result<(), J2534Error> {
        if code == STATUS_NOERROR { Ok(()) } else { Err(J2534Error::new(name, code as u32, &self.last_error())) }
    }

    pub fn open(&self, name: Option<&str>) -> Result<c_ulong, J2534Error> {
        let cname = name.map(|n| std::ffi::CString::new(n).unwrap_or_default());
        let mut dev: c_ulong = 0;
        let p = cname.as_ref().map_or(std::ptr::null(), |c| c.as_ptr() as *const c_void);
        self.check("PassThruOpen", unsafe { (self.open)(p, &mut dev) })?;
        Ok(dev)
    }

    pub fn close(&self, dev: c_ulong) -> Result<(), J2534Error> {
        self.check("PassThruClose", unsafe { (self.close)(dev) })
    }

    pub fn connect(&self, dev: c_ulong, protocol: c_ulong, flags: c_ulong, baud: c_ulong) -> Result<c_ulong, J2534Error> {
        let mut ch: c_ulong = 0;
        self.check("PassThruConnect", unsafe { (self.connect)(dev, protocol, flags, baud, &mut ch) })?;
        Ok(ch)
    }

    pub fn disconnect(&self, ch: c_ulong) -> Result<(), J2534Error> {
        self.check("PassThruDisconnect", unsafe { (self.disconnect)(ch) })
    }

    /// Reads up to one message; returns how many arrived (0 or 1).
    pub fn read_msgs(&self, ch: c_ulong, msg: &mut PassThruMsg, timeout_ms: c_ulong) -> Result<c_ulong, J2534Error> {
        let mut n: c_ulong = 1;
        self.check("PassThruReadMsgs", unsafe { (self.read)(ch, msg, &mut n, timeout_ms) })?;
        Ok(n)
    }

    pub fn write_msgs(&self, ch: c_ulong, msg: &mut PassThruMsg, timeout_ms: c_ulong) -> Result<(), J2534Error> {
        let mut n: c_ulong = 1;
        self.check("PassThruWriteMsgs", unsafe { (self.write)(ch, msg, &mut n, timeout_ms) })?;
        if n == 1 { Ok(()) } else { Err(J2534Error::other("PassThruWriteMsgs reported success but sent no message")) }
    }

    pub fn start_msg_filter(&self, ch: c_ulong, kind: c_ulong, mask: &mut PassThruMsg, pattern: &mut PassThruMsg) -> Result<c_ulong, J2534Error> {
        let mut id: c_ulong = 0;
        self.check("PassThruStartMsgFilter", unsafe { (self.start_filter)(ch, kind, mask, pattern, std::ptr::null_mut(), &mut id) })?;
        Ok(id)
    }

    pub fn stop_msg_filter(&self, ch: c_ulong, id: c_ulong) -> Result<(), J2534Error> {
        self.check("PassThruStopMsgFilter", unsafe { (self.stop_filter)(ch, id) })
    }

    pub fn read_version(&self, dev: c_ulong) -> Result<(String, String, String), J2534Error> {
        let (mut fw, mut dll, mut api) = ([0 as c_char; 80], [0 as c_char; 80], [0 as c_char; 80]);
        self.check("PassThruReadVersion", unsafe { (self.read_version)(dev, fw.as_mut_ptr(), dll.as_mut_ptr(), api.as_mut_ptr()) })?;
        Ok((buf_text(&fw), buf_text(&dll), buf_text(&api)))
    }

    /// `SET_CONFIG` with `(parameter, value)` pairs.
    pub fn set_config(&self, ch: c_ulong, params: &[(c_ulong, c_ulong)]) -> Result<(), J2534Error> {
        let mut items: Vec<[c_ulong; 2]> = params.iter().map(|&(p, v)| [p, v]).collect();
        #[repr(C)]
        struct SconfigList {
            num: c_ulong,
            ptr: *mut [c_ulong; 2],
        }
        let mut list = SconfigList { num: items.len() as c_ulong, ptr: items.as_mut_ptr() };
        self.check("PassThruIoctl", unsafe { (self.ioctl)(ch, IOCTL_SET_CONFIG, &mut list as *mut SconfigList as *mut c_void, std::ptr::null_mut()) })
    }

    pub fn read_vbatt(&self, ch: c_ulong) -> Result<c_ulong, J2534Error> {
        let mut mv: c_ulong = 0;
        self.check("PassThruIoctl", unsafe { (self.ioctl)(ch, IOCTL_READ_VBATT, std::ptr::null_mut(), &mut mv as *mut c_ulong as *mut c_void) })?;
        Ok(mv)
    }
}

/// Windows refuses to load a DLL of the other bitness (ERROR_BAD_EXE_FORMAT, 193).
fn wrong_bitness_hint(e: &libloading::Error) -> &'static str {
    if cfg!(windows) && e.to_string().contains("193") { " (a 32-bit J2534 DLL loads only into the 32-bit hondascan, a 64-bit one only into the 64-bit)" } else { "" }
}

// A registered name may have two DLLs. Both name lookup and gd101_library
// take the first match, so prefer the backend's own registry view.
#[cfg(any(windows, test))]
fn libraries_by_view(native64: bool, mut read: impl FnMut(bool) -> Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for view64 in [native64, !native64] {
        for (name, lib) in read(view64) {
            if !lib.trim().is_empty() && !out.iter().any(|(_, l)| l.eq_ignore_ascii_case(&lib)) {
                out.push((name, lib));
            }
        }
    }
    out
}

#[test]
fn windows_j2534_prefers_native_view_and_keeps_other_only_devices() {
    let read = |view64| vec![
        ("GODIAG".into(), if view64 { "PT64.dll" } else { "PT32.dll" }.into()),
        ("shared".into(), if view64 { "Other.dll" } else { "OTHER.DLL" }.into()),
        ("empty".into(), String::new()),
    ];
    let x86 = libraries_by_view(false, read);
    assert_eq!(x86.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["PT32.dll", "OTHER.DLL", "PT64.dll"]);
    assert_eq!(libraries_by_view(true, read)[0].1, "PT64.dll");
    let only32 = libraries_by_view(true, |view64| if view64 { vec![] } else { read(false) });
    assert_eq!(only32[0].1, "PT32.dll");
}

/// [(name, library path)] of the J2534 devices installed on this machine (Windows registry, 04.04 API, both views).
#[cfg(windows)]
pub fn registered_libraries() -> Vec<(String, String)> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    libraries_by_view(cfg!(target_pointer_width = "64"), |view64| {
        // Use the same WOW64 view for every open, including the vendor subkey.
        let flags = KEY_READ | if view64 { KEY_WOW64_64KEY } else { KEY_WOW64_32KEY };
        let Ok(root) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(r"SOFTWARE\PassThruSupport.04.04", flags) else { return vec![] };
        root.enum_keys().filter_map(Result::ok).filter_map(|vendor| {
            let k = root.open_subkey_with_flags(&vendor, flags).ok()?;
            let lib = k.get_value::<String, _>("FunctionLibrary").ok()?;
            let name = k.get_value::<String, _>("Name").unwrap_or(vendor);
            Some((name, lib))
        }).collect()
    })
}

#[cfg(not(windows))]
pub fn registered_libraries() -> Vec<(String, String)> {
    vec![]
}

/// The library for `j2534:ARG`: a path that exists, else the registered device whose name contains ARG (case-insensitive).
pub fn resolve_library(arg: &str) -> String {
    if Path::new(arg).exists() {
        return arg.to_string();
    }
    let want = arg.to_lowercase();
    registered_libraries().into_iter().find(|(name, _)| name.to_lowercase().contains(&want)).map_or_else(|| arg.to_string(), |(_, lib)| lib)
}

/// Where the GD101 driver's C source is.
pub fn gd101_source() -> PathBuf {
    if let Ok(p) = std::env::var("HONDASCAN_GD101_SRC") {
        return p.into();
    }
    crate::resource("drivers/gd101_j2534.c")
}

/// The GD101 driver: a prebuilt libgd101_j2534.so beside the executable, else built from gd101_j2534.c with the system C compiler and cached until the source changes.
#[cfg(windows)]
pub fn gd101_library() -> Result<PathBuf, J2534Error> {
    // the maker's DLL (GODIAG_PT32.dll) registers itself when its driver package is installed
    registered_libraries()
        .into_iter()
        .find(|(name, lib)| [name, lib].iter().any(|t| ["gd101", "godiag"].iter().any(|k| t.to_lowercase().contains(k))))
        .map(|(_, lib)| PathBuf::from(lib))
        .ok_or_else(|| J2534Error::other(r"no GODIAG GD101 J2534 DLL is registered: install GODIAG's driver package, or give the DLL as j2534:C:\path\to\GODIAG_PT32.dll"))
}

#[cfg(not(windows))]
pub fn gd101_library() -> Result<PathBuf, J2534Error> {
    // an image without a C compiler ships the driver built beside the executable
    let prebuilt = crate::resource("libgd101_j2534.so");
    if prebuilt.is_file() {
        return Ok(prebuilt);
    }
    let src = gd101_source();
    let cache = std::env::var("XDG_CACHE_HOME").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".cache")).join("hondascan");
    let lib = cache.join("libgd101_j2534.so");
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if !lib.exists() || mtime(&lib) < mtime(&src) {
        let cc = ["cc", "gcc", "clang"].iter().find(|c| which(c).is_some()).ok_or_else(|| J2534Error::other("the GD101 J2534 driver needs a C compiler (cc, gcc or clang) to build once"))?;
        std::fs::create_dir_all(&cache).map_err(|e| J2534Error::other(e.to_string()))?;
        let tmp = cache.join(format!("libgd101_j2534.so.{}.tmp", std::process::id()));
        let st = std::process::Command::new(cc)
            .args(["-shared", "-fPIC", "-O2", "-fstack-protector-strong", "-D_FORTIFY_SOURCE=2", "-Wl,-z,relro,-z,now", "-o"])
            .arg(&tmp)
            .arg(&src)
            .status()
            .map_err(|e| J2534Error::other(e.to_string()))?;
        if !st.success() {
            return Err(J2534Error::other(format!("building the GD101 driver failed ({st})")));
        }
        std::fs::rename(&tmp, &lib).map_err(|e| J2534Error::other(e.to_string()))?;
    }
    Ok(lib)
}

#[cfg(not(windows))]
fn which(cmd: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(cmd)).find(|f| f.is_file()))
}

/// One raw CAN channel on a J2534 device. Receive filtering is the device's pass filter on 0x18DAF1xx (HDS's own mailbox) plus
/// the per-id selection every CanBus does.
pub struct J2534CanBus {
    core: BusCore,
    pub api: J2534Library,
    device: c_ulong,
    channel: c_ulong,
    /// A hard read error (not a timeout): Python raises it from recv; here the next send reports it.
    pending_error: Mutex<Option<J2534Error>>,
}

impl J2534CanBus {
    pub fn open(library: &str, bitrate: u32, log: Option<Arc<CaptureLog>>, name: Option<&str>) -> Result<J2534CanBus, J2534Error> {
        let api = J2534Library::load(library)?;
        let device = api.open(name)?;
        let r = (|| -> Result<c_ulong, J2534Error> {
            let channel = api.connect(device, PROTOCOL_CAN, CAN_29BIT_ID, bitrate as c_ulong)?;
            let (mut mask, mut pattern) = (PassThruMsg::can(0x1FFFFF00, &[], CAN_29BIT_ID), PassThruMsg::can(0x18DAF100, &[], CAN_29BIT_ID));
            api.start_msg_filter(channel, PASS_FILTER, &mut mask, &mut pattern)?;
            Ok(channel)
        })();
        match r {
            Ok(channel) => Ok(J2534CanBus { core: BusCore::with_log(log), api, device, channel, pending_error: Mutex::new(None) }),
            Err(e) => {
                let _ = api.close(device);
                Err(e)
            }
        }
    }

    pub fn version(&self) -> Result<(String, String, String), J2534Error> {
        self.api.read_version(self.device)
    }

    pub fn voltage(&self) -> Result<f64, J2534Error> {
        Ok(self.api.read_vbatt(self.channel)? as f64 / 1000.0)
    }
}

impl CanBus for J2534CanBus {
    fn core(&self) -> &BusCore {
        &self.core
    }

    fn send_raw(&self, frame: &CanFrame) -> io::Result<()> {
        if let Some(e) = self.pending_error.lock().unwrap().take() {
            return Err(e.into());
        }
        let mut msg = PassThruMsg::can(frame.can_id & CAN_EFF_MASK, &frame.data, if frame.extended { CAN_29BIT_ID } else { 0 });
        self.api.write_msgs(self.channel, &mut msg, 100).map_err(Into::into)
    }

    fn recv_raw(&self, timeout: f64) -> Option<CanFrame> {
        let end = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        let mut msg = PassThruMsg::empty();
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_secs_f64();
            if left <= 0.0 {
                return None;
            }
            let n = match self.api.read_msgs(self.channel, &mut msg, ((left * 1000.0) as c_ulong).max(1)) {
                Ok(n) => n,
                Err(e) if e.code == ERR_TIMEOUT || e.code == ERR_BUFFER_EMPTY => continue,
                Err(e) => {
                    *self.pending_error.lock().unwrap() = Some(e);
                    return None;
                }
            };
            if n == 0 || msg.rx_status & TX_MSG_TYPE != 0 || msg.data_size < 4 {
                continue;
            }
            let size = (msg.data_size as usize).min(msg.data.len());
            let raw = &msg.data[..size];
            let can_id = u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]);
            if self.ids().is_empty() || self.ids().contains(&can_id) {
                return Some(CanFrame { can_id, data: raw[4..size.min(12)].to_vec(), extended: msg.rx_status & CAN_29BIT_ID != 0, timestamp: now() });
            }
        }
    }

    fn describe(&self) -> Option<String> {
        let (fw, dll, api) = self.version().ok()?;
        Some(format!("J2534 {}: firmware {fw}, library {dll}, API {api}; battery {} V", self.api.path, crate::journal::py(&serde_json::json!(self.voltage().ok()?))))
    }

    fn close(&self) {
        let _ = self.api.disconnect(self.channel);
        let _ = self.api.close(self.device);
    }
}

/// A HONDA_DIAGH link through a J2534 library/device that implements SAE J2534-2 `HONDA_DIAGH_PS` (protocol `0x800B`),
/// the way HDS drives a generic J2534 device and the VCM firmware serves it (README, "K-line systems"):
/// - `PassThruConnect(0x800B, ISO9141_NO_CHECKSUM, 9600)`: HDS's own support probe `V.CheckSupport(0)` (`test.dll`
///   FUN_10016a5a) is exactly that call, and the VCM's `DiagHConnect` (0x080F23E8) sets 9600 baud;
/// - `SET_CONFIG J1962_PINS` = pin << 8: the VCM's `SetConfigData` (0x080EB572) accepts pin 1 or 14 only, and no read or
///   write works before it (measured against Honda's VCM firmware, `--vsub-config 0x8001=0x0100`);
/// - a pass filter with a one-byte mask 00 / pattern 00: without a filter the VCM's `ReadMsgs` never returns a frame
///   (same harness, `--vsub-filter`).
///
/// `Data` carries the complete DIAG-H message (header, data, checksum; with flag 0x200 the checksum is the host's job) and
/// `TxFlags` is 0; a received frame comes back with its checksum byte. Pinned by `tests/j2534_diagh.rs` against the fake C
/// library, which refuses each of the steps above when skipped. Whether any adapter other than Honda's own VCM accepts
/// `0x800B` is unchecked: hondascan's native GD101 driver connects raw CAN only, and GODIAG's DLL has not been asked
/// (README, "K-line systems": the GD101 answer is one `PassThruConnect` return code, not obtained).
pub struct J2534DiagHLink {
    api: J2534Library,
    device: c_ulong,
    channel: c_ulong,
}

impl J2534DiagHLink {
    /// `pin`: the DLC pin of the DIAG-H line, 1 or 14 (the IMM3 unit is on 14, `immobi.rs`).
    pub fn open(library: &str, device_name: Option<&str>, pin: u8) -> Result<J2534DiagHLink, J2534Error> {
        if pin != 1 && pin != 14 {
            return Err(J2534Error::other(format!("DIAG-H pin {pin}: HONDA_DIAGH_PS accepts DLC pin 1 or 14")));
        }
        let api = J2534Library::load(library)?;
        let device = api.open(device_name)?;
        let channel = match api.connect(device, PROTOCOL_HONDA_DIAGH, ISO9141_NO_CHECKSUM, 9600) {
            Ok(ch) => ch,
            Err(e) => {
                let _ = api.close(device);
                return Err(J2534Error {
                    code: e.code,
                    message: format!("{} (HONDA_DIAGH needs a J2534 device implementing SAE J2534-2 protocol 0x800B)", e.message),
                });
            }
        };
        // From here on `link` owns the channel: its Drop disconnects and closes on any error below.
        let link = J2534DiagHLink { api, device, channel };
        link.api.set_config(channel, &[(J1962_PINS, (pin as c_ulong) << 8)])?;
        let (mut mask, mut pattern) = (PassThruMsg::empty(), PassThruMsg::empty());
        for m in [&mut mask, &mut pattern] {
            m.protocol_id = PROTOCOL_HONDA_DIAGH;
            m.data_size = 1;
        }
        link.api.start_msg_filter(channel, PASS_FILTER, &mut mask, &mut pattern)?;
        Ok(link)
    }
}

impl DiagHLink for J2534DiagHLink {
    fn send(&mut self, message: &[u8]) -> Result<(), DiagHError> {
        let mut msg = PassThruMsg::diagh(message).map_err(|e| DiagHError::Error(e.to_string()))?;
        self.api.write_msgs(self.channel, &mut msg, 1000).map_err(|e| DiagHError::Error(e.to_string()))
    }

    /// The next frame from the ECU within `timeout` seconds; our own echo (`TX_MSG_TYPE`, if the device loops back) and
    /// start-of-message indications are skipped.
    fn recv(&mut self, timeout: f64) -> Result<Option<Vec<u8>>, DiagHError> {
        let seconds = if timeout.is_nan() { 0.0 } else { timeout.clamp(0.0, 3600.0) };
        let deadline = Instant::now() + Duration::from_secs_f64(seconds);
        loop {
            // Some vendor DLLs treat 0 ms as "wait forever"; never pass 0 (the CAN path clamps the same way).
            let left = deadline.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000).min(c_ulong::MAX as u128).max(1) as c_ulong;
            let mut msg = PassThruMsg::empty();
            match self.api.read_msgs(self.channel, &mut msg, left) {
                // A library that returns at once with nothing must not turn this loop into a busy wait.
                Ok(0) => std::thread::sleep(Duration::from_millis(1)),
                Ok(_) if msg.rx_status & (TX_MSG_TYPE | START_OF_MESSAGE) != 0 => {}
                Ok(_) => {
                    if msg.protocol_id != PROTOCOL_HONDA_DIAGH {
                        return Err(DiagHError::Error(format!("PassThruReadMsgs returned protocol 0x{:X}, not HONDA_DIAGH 0x800B", msg.protocol_id)));
                    }
                    let n = msg.data_size as usize;
                    if !(3..=DIAGH_MAX).contains(&n) {
                        return Err(DiagHError::Error(format!("PassThruReadMsgs returned DataSize {n}, outside 3..={DIAGH_MAX}")));
                    }
                    return Ok(Some(msg.data[..n].to_vec()));
                }
                Err(e) if e.code == ERR_TIMEOUT || e.code == ERR_BUFFER_EMPTY => {}
                Err(e) => return Err(DiagHError::Error(e.to_string())),
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }
}

impl Drop for J2534DiagHLink {
    fn drop(&mut self) {
        let _ = self.api.disconnect(self.channel);
        let _ = self.api.close(self.device);
    }
}

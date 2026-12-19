//! The USB connection, through the kernel's usblp driver: a Silhouette
//! shows up as a printer, /dev/usb/lpN. No libusb needed; access comes
//! from the udev rule (packaging/linux/70-silhouette-cutters.rules).

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::commands::{ETX, INITIALIZE, STATUS, TOOL_SETUP, VERSION};
use super::{Model, Tool, model_for, parse_tool_setup};

const SYSFS_PRINTERS: &str = "/sys/class/usbmisc";
const POLL: Duration = Duration::from_millis(10);
/// How long a write may wait for the cutter to take the data.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
pub const QUERY_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum DeviceError {
    /// No permission to open the device node.
    Permission(PathBuf),
    /// Someone else has it open (another program, or another job).
    Busy(PathBuf),
    /// Unplugged or switched off.
    Gone,
    /// No (complete) answer in time.
    Timeout,
    Io(std::io::Error),
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeviceError::Permission(path) => write!(f, "no permission to open {}", path.display()),
            DeviceError::Busy(path) => write!(f, "{} is in use by another program", path.display()),
            DeviceError::Gone => write!(f, "the cutter was disconnected"),
            DeviceError::Timeout => write!(f, "the cutter does not answer"),
            DeviceError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DeviceError {}

impl DeviceError {
    fn from_io(error: std::io::Error, path: &Path) -> Self {
        match error.kind() {
            ErrorKind::PermissionDenied => DeviceError::Permission(path.to_path_buf()),
            ErrorKind::ResourceBusy => DeviceError::Busy(path.to_path_buf()),
            ErrorKind::NotFound => DeviceError::Gone,
            _ => match error.raw_os_error() {
                Some(libc::ENODEV)
                | Some(libc::ENXIO)
                | Some(libc::EIO)
                | Some(libc::ESHUTDOWN) => DeviceError::Gone,
                _ => DeviceError::Io(error),
            },
        }
    }
}

/// A Silhouette (or other Graphtec) found on USB.
#[derive(Clone, Debug, PartialEq)]
pub struct CutterInfo {
    pub path: PathBuf,
    pub vendor: u16,
    pub product: u16,
    pub serial: Option<String>,
}

impl CutterInfo {
    pub fn model(&self) -> Option<&'static Model> {
        model_for(self.vendor, self.product)
    }

    /// Model name, or the USB id of an unknown one.
    pub fn name(&self) -> String {
        self.model().map_or_else(
            || format!("{:04x}:{:04x}", self.vendor, self.product),
            |m| m.name.to_string(),
        )
    }
}

fn read_hex(path: &Path) -> Option<u16> {
    u16::from_str_radix(std::fs::read_to_string(path).ok()?.trim(), 16).ok()
}

/// Cutters attached as USB printers, by their vendor id.
pub fn find_cutters() -> Vec<CutterInfo> {
    find_cutters_in(Path::new(SYSFS_PRINTERS), Path::new("/dev/usb"))
}

fn find_cutters_in(sysfs: &Path, dev: &Path) -> Vec<CutterInfo> {
    let Ok(entries) = std::fs::read_dir(sysfs) else {
        return Vec::new();
    };
    let mut found: Vec<CutterInfo> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("lp") {
                return None;
            }
            // .../usbmisc/lp0/device is the USB interface; its parent the device.
            let usb_device = entry.path().join("device").join("..");
            let vendor = read_hex(&usb_device.join("idVendor"))?;
            let product = read_hex(&usb_device.join("idProduct"))?;
            if vendor != super::VENDOR_GRAPHTEC && vendor != super::VENDOR_CAMEO5_ALPHA {
                return None;
            }
            let serial = std::fs::read_to_string(usb_device.join("serial"))
                .ok()
                .map(|s| s.trim().to_string());
            Some(CutterInfo {
                path: dev.join(&name),
                vendor,
                product,
                serial,
            })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// With SSL_DEVICE_LOG=<file> set, everything sent to and read from the
/// cutter is appended to that file, one line per transfer ("|" is ETX).
fn log_traffic(direction: &str, bytes: &[u8]) {
    static LOG: std::sync::LazyLock<Option<std::sync::Mutex<File>>> =
        std::sync::LazyLock::new(|| {
            let path = std::env::var_os("SSL_DEVICE_LOG")?;
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()?;
            Some(std::sync::Mutex::new(file))
        });
    let Some(log) = LOG.as_ref() else {
        return;
    };
    let text: String = bytes
        .iter()
        .map(|b| match *b {
            ETX => "|".to_string(),
            0x1b => "<ESC>".to_string(),
            32..=126 => (*b as char).to_string(),
            other => format!("<{other:02x}>"),
        })
        .collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let line = format!(
        "{}.{:03} {direction} {text}\n",
        now.as_secs(),
        now.subsec_millis()
    );
    let _ = log.lock().unwrap().write_all(line.as_bytes());
}

/// The cutter's state, from ESC ENQ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Ready,
    Moving,
    /// No mat or media loaded.
    Unloaded,
    Other(String),
}

impl Status {
    pub fn parse(response: &str) -> Status {
        match response.trim() {
            "0" => Status::Ready,
            "1" => Status::Moving,
            "2" => Status::Unloaded,
            other => Status::Other(other.to_string()),
        }
    }
}

/// What the job needs of a connection; a fake one stands in for tests.
pub trait Link: Send {
    fn send(&mut self, bytes: &[u8]) -> Result<(), DeviceError>;
    /// One ETX-terminated answer, without the ETX.
    fn receive(&mut self, timeout: Duration) -> Result<String, DeviceError>;
    /// Throw away anything unread.
    fn discard_input(&mut self);

    fn query(&mut self, command: &[u8]) -> Result<String, DeviceError> {
        self.discard_input();
        self.send(command)?;
        self.receive(QUERY_TIMEOUT)
    }

    fn status(&mut self) -> Result<Status, DeviceError> {
        Ok(Status::parse(&self.query(STATUS)?))
    }
}

/// An open connection to a cutter.
pub struct Cutter {
    file: File,
    path: PathBuf,
    pub info: CutterInfo,
}

impl Cutter {
    pub fn open(info: &CutterInfo) -> Result<Cutter, DeviceError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&info.path)
            .map_err(|e| DeviceError::from_io(e, &info.path))?;
        Ok(Cutter {
            file,
            path: info.path.clone(),
            info: info.clone(),
        })
    }

    pub fn initialize(&mut self) -> Result<(), DeviceError> {
        self.send(INITIALIZE)
    }

    pub fn version(&mut self) -> Result<String, DeviceError> {
        Ok(self.query(VERSION)?.trim().to_string())
    }

    /// The tools in the holders (Cameo 4 and later; empty for others).
    pub fn tools(&mut self) -> Result<Vec<Tool>, DeviceError> {
        Ok(parse_tool_setup(&self.query(TOOL_SETUP)?))
    }
}

impl Link for Cutter {
    fn send(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
        log_traffic(">", bytes);
        let mut rest = bytes;
        let mut deadline = Instant::now() + WRITE_TIMEOUT;
        while !rest.is_empty() {
            match self.file.write(rest) {
                Ok(0) => return Err(DeviceError::Gone),
                Ok(n) => {
                    rest = &rest[n..];
                    deadline = Instant::now() + WRITE_TIMEOUT;
                }
                Err(e)
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted =>
                {
                    if Instant::now() > deadline {
                        return Err(DeviceError::Timeout);
                    }
                    std::thread::sleep(POLL);
                }
                Err(e) => return Err(DeviceError::from_io(e, &self.path)),
            }
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Result<String, DeviceError> {
        let deadline = Instant::now() + timeout;
        let mut answer = Vec::new();
        let mut buffer = [0u8; 64];
        loop {
            match self.file.read(&mut buffer) {
                Ok(n) if n > 0 => {
                    answer.extend(&buffer[..n]);
                    if let Some(end) = answer.iter().position(|b| *b == ETX) {
                        answer.truncate(end);
                        log_traffic("<", &answer);
                        return Ok(String::from_utf8_lossy(&answer).into_owned());
                    }
                    continue;
                }
                Ok(_) => {}
                Err(e)
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(DeviceError::from_io(e, &self.path)),
            }
            if Instant::now() > deadline {
                log_traffic("<", b"(timeout)");
                return Err(DeviceError::Timeout);
            }
            std::thread::sleep(POLL);
        }
    }

    fn discard_input(&mut self) {
        let mut buffer = [0u8; 64];
        while matches!(self.file.read(&mut buffer), Ok(n) if n > 0) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_graphtec_printers_in_sysfs() {
        let dir = tempfile::tempdir().unwrap();
        let add = |name: &str, vendor: &str, product: &str| {
            let device = dir.path().join("devices").join(name);
            let interface = device.join("if");
            std::fs::create_dir_all(&interface).unwrap();
            std::fs::write(device.join("idVendor"), format!("{vendor}\n")).unwrap();
            std::fs::write(device.join("idProduct"), format!("{product}\n")).unwrap();
            std::fs::write(device.join("serial"), "TEST0001\n").unwrap();
            let class = dir.path().join("usbmisc").join(name);
            std::fs::create_dir_all(&class).unwrap();
            std::os::unix::fs::symlink(&interface, class.join("device")).unwrap();
        };
        add("lp1", "0b4d", "1137");
        add("lp0", "04b8", "0005"); // a real printer
        add("hiddev0", "0b4d", "1137");
        let found = find_cutters_in(&dir.path().join("usbmisc"), Path::new("/dev/usb"));
        assert_eq!(
            found,
            vec![CutterInfo {
                path: PathBuf::from("/dev/usb/lp1"),
                vendor: 0x0b4d,
                product: 0x1137,
                serial: Some("TEST0001".into()),
            }]
        );
        assert_eq!(found[0].name(), "Silhouette Cameo 4");
    }

    #[test]
    fn status_answers() {
        assert_eq!(Status::parse("0"), Status::Ready);
        assert_eq!(Status::parse("    1"), Status::Moving);
        assert_eq!(Status::parse("2"), Status::Unloaded);
        assert_eq!(Status::parse("3"), Status::Other("3".into()));
    }
}

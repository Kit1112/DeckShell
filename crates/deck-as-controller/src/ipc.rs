//! Versioned, length-prefixed JSON over a local Unix stream.
use std::fmt;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::str::FromStr;
use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::profiles::Profile;

pub const SOCKET: &str = "/run/deckshell-controller-ipc/controller.sock";
pub const INPUT_JOURNAL: &str = "/run/deckshell-controller/input.json";
pub const SCREEN_JOURNAL: &str = "/run/deckshell-controller/screen.json";
pub const VERSION: u16 = 1;
pub const MAX_FRAME: usize = 32768;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address(pub [u8; 6]);

impl FromStr for Address {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut bytes = [0; 6];
        let parts: Vec<_> = s.split(':').collect();
        if parts.len() != 6
            || parts
                .iter()
                .any(|p| p.len() != 2 || !p.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("invalid Bluetooth address");
        }
        for (out, part) in bytes.iter_mut().zip(parts) {
            *out = u8::from_str_radix(part, 16).map_err(|_| "invalid Bluetooth address")?;
        }
        Ok(Self(bytes))
    }
}
impl TryFrom<String> for Address {
    type Error = &'static str;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}
impl From<Address> for String {
    fn from(addr: Address) -> Self {
        addr.to_string()
    }
}
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02X}:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{g:02X}")
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Bluetooth,
    Usb,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub screen_off: bool,
    pub keep_awake: bool,
    pub pad_haptics: bool,
    pub qam_to_host: bool,
    pub switch_deck_layout: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            screen_off: true,
            keep_awake: true,
            pad_haptics: true,
            qam_to_host: false,
            switch_deck_layout: false,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub version: u16,
    #[serde(flatten)]
    pub operation: Operation,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Status,
    Start {
        transport: Transport,
        profile: Profile,
        #[serde(default)]
        options: Options,
    },
    Stop,
    SetOptions {
        options: Options,
    },
    Pair,
    Connect {
        address: Address,
    },
    Forget {
        address: Address,
    },
    ToggleScreen,
    SetScreen {
        off: bool,
    },
    PrepareUsbMode {
        enabled: bool,
    },
    ConfirmUsbMode {
        token: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Host {
    pub address: Address,
    pub name: String,
    pub profile: Profile,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsbMode {
    pub bios: String,
    pub active: bool,
    pub configured: Option<bool>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Status {
    pub transport: Option<Transport>,
    pub profile: Option<Profile>,
    pub options: Options,
    pub connected: bool,
    pub screen_off: bool,
    pub pairing_seconds: u64,
    pub target: Option<Address>,
    #[serde(default)]
    pub reconnecting: bool,
    pub hosts: Vec<Host>,
    pub usb_mode: UsbMode,
    pub last_error: Option<String>,
    #[serde(default)]
    pub decky_conflict: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Reply {
    State {
        status: Status,
    },
    ConfirmUsbMode {
        token: String,
        enabled: bool,
        expires_in: u64,
        reboot_required: bool,
    },
    Error {
        message: String,
    },
}

pub fn request(operation: Operation) -> io::Result<Reply> {
    if crate::dry_run() {
        return Err(io::Error::other("controller IPC disabled in dry-run"));
    }
    let timeout = if matches!(operation, Operation::Status) { 2 } else { 60 };
    let mut stream = UnixStream::connect(SOCKET)?;
    stream.set_read_timeout(Some(Duration::from_secs(timeout)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    write_frame(
        &mut stream,
        &Request {
            version: VERSION,
            operation,
        },
    )?;
    read_frame(&mut stream)
}

pub fn read_frame<T: DeserializeOwned>(mut reader: impl Read) -> io::Result<T> {
    let mut size = [0; 4];
    reader.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size) as usize;
    if size == 0 || size > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid IPC frame size",
        ));
    }
    let mut frame = vec![0; size];
    reader.read_exact(&mut frame)?;
    serde_json::from_slice(&frame).map_err(io::Error::other)
}

pub fn write_frame(mut writer: impl Write, value: &impl Serialize) -> io::Result<()> {
    let frame = serde_json::to_vec(value)?;
    if frame.len() > MAX_FRAME {
        return Err(io::Error::other("IPC frame too large"));
    }
    writer.write_all(&(frame.len() as u32).to_be_bytes())?;
    writer.write_all(&frame)
}

#[test]
fn wire_contract() {
    let mut wire = Vec::new();
    write_frame(
        &mut wire,
        &Request {
            version: VERSION,
            operation: Operation::Status,
        },
    )
    .unwrap();
    let request: Request = read_frame(&wire[..]).unwrap();
    assert!(matches!(request.operation, Operation::Status));
    assert!(read_frame::<Request>(&[255; 4][..]).is_err());
    assert!(serde_json::from_str::<Request>(r#"{"version":1,"op":"start","profile":"steam_controller","transport":"bluetooth","path":"/tmp"}"#).is_err());
    assert!("12:34:56:78:9A:BC".parse::<Address>().is_ok());
    assert!("../../x".parse::<Address>().is_err());
}

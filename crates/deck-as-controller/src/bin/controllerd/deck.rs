use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::PathBuf;

use deck_as_controller::profiles::{Battery, Input, Rumble};

use super::{atomic, remove_file, RUN};
use deck_as_controller::ipc::{INPUT_JOURNAL as GRAB, SCREEN_JOURNAL as SCREEN};

const USB_DEVICES: &str = "/sys/bus/usb/devices";
const USBHID: &str = "/sys/bus/usb/drivers/usbhid";

fn is_deck_controller(path: &std::path::Path) -> bool {
    fs::read_to_string(path.join("idVendor")).is_ok_and(|s| s.trim() == "28de")
        && fs::read_to_string(path.join("idProduct")).is_ok_and(|s| s.trim() == "1205")
}

fn controller() -> io::Result<PathBuf> {
    let devices = fs::read_dir(USB_DEVICES)?
        .flatten()
        .map(|d| d.path())
        .filter(|path| is_deck_controller(path));
    let mut fixed = Vec::new();
    let mut unknown = Vec::new();
    for path in devices {
        match fs::read_to_string(path.join("removable"))
            .as_deref()
            .map(str::trim)
        {
            Ok("fixed") => fixed.push(path),
            Ok("removable") => {}
            _ => unknown.push(path),
        }
    }
    // Some firmware does not label the internal port. A result must be unique.
    let mut candidates = if fixed.is_empty() { unknown } else { fixed };
    if candidates.len() != 1 {
        return Err(io::Error::other(
            "internal Deck USB controller is absent or ambiguous",
        ));
    }
    Ok(candidates.remove(0))
}

fn open_controller(path: &std::path::Path) -> io::Result<File> {
    let read_num = |field| -> io::Result<u16> {
        fs::read_to_string(path.join(field))?
            .trim()
            .parse()
            .map_err(io::Error::other)
    };
    let bus = read_num("busnum")?;
    let dev = read_num("devnum")?;
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(format!("/dev/bus/usb/{bus:03}/{dev:03}"))
}

const STOP_RUMBLE: [u8; 11] = [0xeb, 9, 0, 0, 0, 0, 0, 0, 0, 2, 0];

fn stop_after_crash(path: &std::path::Path) -> io::Result<()> {
    let file = open_controller(path)?;
    ioctl(&file, 0x8004550f, &mut 2u32)?;
    feature(&file, &STOP_RUMBLE)
}

pub fn restore_controller() -> io::Result<()> {
    let Some(interfaces) = super::load::<Vec<String>>(GRAB)? else {
        return Ok(());
    };
    let mut failure = None;
    for name in interfaces.iter().rev() {
        let Some((device, _)) = name.split_once(':') else {
            continue;
        };
        let devices = PathBuf::from(USB_DEVICES);
        if !devices.join(&name).exists() || !is_deck_controller(&devices.join(device)) {
            continue;
        }
        if !PathBuf::from(USBHID).join(name).exists() {
            if name.ends_with(":1.2") && !devices.join(name).join("driver").exists() {
                if let Err(e) = stop_after_crash(&devices.join(device)) {
                    eprintln!("controller rumble recovery: {e}");
                }
            }
            if let Err(e) = fs::write(format!("{USBHID}/bind"), name) {
                failure = Some(e);
            }
        }
    }
    if let Some(e) = failure {
        return Err(e);
    }
    remove_file(GRAB)
}

#[repr(C)]
struct Control {
    request_type: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
    timeout: u32,
    data: *mut u8,
}

#[repr(C)]
struct Bulk {
    ep: u32,
    len: u32,
    timeout: u32,
    data: *mut u8,
}

pub struct Deck {
    file: Option<File>,
}

impl Deck {
    pub fn grab() -> io::Result<Self> {
        restore_controller()?;
        let path = controller()?;
        let name = path.file_name().unwrap().to_string_lossy();
        let interfaces: Vec<_> = (0..=2)
            .map(|i| format!("{name}:1.{i}"))
            .filter(|i| PathBuf::from(USBHID).join(i).exists())
            .collect();
        let file = open_controller(&path)?;
        atomic(GRAB, &interfaces)?;
        let result = (|| {
            for i in interfaces {
                fs::write(format!("{USBHID}/unbind"), i)?;
            }
            ioctl(&file, 0x8004550f, &mut 2u32)?;
            let deck = Self { file: Some(file) };
            deck.configure()?;
            Ok(deck)
        })();
        if result.is_err() {
            if let Err(e) = restore_controller() {
                eprintln!("input recovery: {e}");
            }
        }
        result
    }

    pub fn configure(&self) -> io::Result<()> {
        self.feature(&[0x81])?;
        self.feature(&[0x87, 9, 9, 0, 0, 71, 0, 0, 48, 0x18, 0])
    }

    pub fn input(&self) -> io::Result<Option<Input>> {
        let mut bytes = [0; 64];
        let mut data = Bulk {
            ep: 0x83,
            len: 64,
            timeout: 4,
            data: bytes.as_mut_ptr(),
        };
        match ioctl(self.file.as_ref().unwrap(), 0xc0185502, &mut data) {
            Ok(n) => Ok(Input::decode(&bytes[..n as usize])),
            Err(e) if e.raw_os_error() == Some(libc::ETIMEDOUT) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn rumble(&self, effect: &Rumble) -> io::Result<()> {
        self.feature(&[
            0xeb,
            9,
            0,
            0,
            0,
            effect.low,
            effect.low,
            effect.high,
            effect.high,
            2,
            0,
        ])
    }

    pub fn feature(&self, command: &[u8]) -> io::Result<()> {
        feature(self.file.as_ref().unwrap(), command)
    }
}

fn feature(file: &File, command: &[u8]) -> io::Result<()> {
    let mut bytes = [0; 64];
    bytes[..command.len()].copy_from_slice(command);
    let mut data = Control {
        request_type: 0x21,
        request: 9,
        value: 0x300,
        index: 2,
        length: 64,
        timeout: 100,
        data: bytes.as_mut_ptr(),
    };
    ioctl(file, 0xc0185500, &mut data)?;
    Ok(())
}

impl Drop for Deck {
    fn drop(&mut self) {
        // Closing the claim lets recovery stop rumble before rebinding usbhid.
        drop(self.file.take());
        if let Err(e) = restore_controller() {
            eprintln!("input recovery: {e}");
        }
    }
}

pub fn ioctl<T>(file: &File, request: libc::c_ulong, arg: &mut T) -> io::Result<i32> {
    // All callers pass the corresponding ioctl's repr(C) struct or scalar.
    let result = unsafe { libc::ioctl(file.as_raw_fd(), request, arg) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

pub fn battery() -> Battery {
    let path = [
        "/sys/class/power_supply/BAT1",
        "/sys/class/power_supply/BAT0",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.exists());
    let Some(path) = path else {
        return Battery::default();
    };
    let percent = fs::read_to_string(path.join("capacity"))
        .ok()
        .and_then(|v| v.trim().parse::<u8>().ok())
        .unwrap_or(100)
        .min(100);
    let charging = fs::read_to_string(path.join("status"))
        .is_ok_and(|v| matches!(v.trim(), "Charging" | "Full"));
    Battery { percent, charging }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PanelState {
    name: String,
    power: u8,
}

const BACKLIGHT: &str = "/sys/class/backlight";

fn panel() -> io::Result<PathBuf> {
    let mut panels: Vec<_> = fs::read_dir(BACKLIGHT)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.join("bl_power").is_file())
        .collect();
    if panels.len() != 1 {
        return Err(io::Error::other("Deck panel backlight is ambiguous"));
    }
    Ok(panels.remove(0))
}

pub fn screen_off() -> io::Result<()> {
    if screen_is_off() {
        return Ok(());
    }
    let panel = panel()?;
    let power = fs::read_to_string(panel.join("bl_power"))?
        .trim()
        .parse()
        .map_err(io::Error::other)?;
    let name = panel.file_name().unwrap().to_string_lossy().into_owned();
    atomic(SCREEN, &PanelState { name, power })?;
    if let Err(e) = fs::write(panel.join("bl_power"), "4") {
        let _ = restore_screen();
        return Err(e);
    }
    Ok(())
}

pub fn screen_is_off() -> bool {
    PathBuf::from(SCREEN).exists()
}

pub fn restore_screen() -> io::Result<()> {
    if let Some(old) = super::load::<PanelState>(SCREEN)? {
        let path = PathBuf::from(BACKLIGHT).join(old.name);
        let path = if path.exists() { path } else { panel()? };
        fs::write(path.join("bl_power"), old.power.to_string())?;
        remove_file(SCREEN)?;
    }
    Ok(())
}

pub fn runtime_dir() -> io::Result<()> {
    fs::create_dir_all(RUN)
}

pub struct Awake {
    _lock: zbus::zvariant::OwnedFd,
}

impl Drop for Awake {
    fn drop(&mut self) {
        if let Err(e) = restore_sleep() {
            eprintln!("sleep state recovery: {e}");
        }
    }
}

pub fn restore_sleep() -> io::Result<()> {
    remove_file(deck_as_controller::KEEP_AWAKE_MARKER)
}

pub fn inhibit() -> super::Result<Awake> {
    let bus = super::system_bus()?;
    let manager = zbus::blocking::Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let lock = manager.call(
        "Inhibit",
        &(
            "sleep:idle",
            "DeckShell Controller",
            "External controller is connected",
            "block",
        ),
    )?;
    // The marker is read-only to deck. Its contents carry no settings or commands.
    fs::write(deck_as_controller::KEEP_AWAKE_MARKER, [])?;
    Ok(Awake { _lock: lock })
}

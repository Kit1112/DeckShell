use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{symlink, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use super::{deck::ioctl, Result, STATE};
use deck_as_controller::ipc::UsbMode;
use deck_as_controller::profiles::{Encoder, Profile};

const AMD: &str = "/sys/firmware/efi/efivars/AmdSetup-3a997502-647a-4c82-998e-52ef9486a247";
const AMD_SIZE: usize = 1474;
const DRD: usize = 4 + 224;
const UDC: &str = "/sys/class/udc";
const GADGET: &str = "/sys/kernel/config/usb_gadget/deckshell_controller";
const EFI_FLAGS: &str = "/var/lib/deckshell-controller/amdsetup-flags.json";
const IMMUTABLE: libc::c_long = 0x10;

fn bios() -> String {
    fs::read_to_string("/sys/class/dmi/id/bios_version")
        .map(|v| v.trim().to_owned())
        .unwrap_or_default()
}

fn validate(version: &str, data: &[u8]) -> bool {
    version == "F7G0114" && data.len() == AMD_SIZE && matches!(data[DRD], 0 | 1)
}

pub fn snapshot() -> Result<Vec<u8>> {
    let version = bios();
    if version != "F7G0114" {
        return Err(format!("USB mode switching unsupported on BIOS {version:?}").into());
    }
    let data = fs::read(AMD)?;
    if !validate(&version, &data) {
        return Err("unrecognized AmdSetup layout".into());
    }
    Ok(data)
}

pub fn status() -> UsbMode {
    UsbMode {
        bios: bios(),
        active: udc().is_ok(),
        configured: snapshot().ok().map(|b| b[DRD] == 1),
    }
}

fn durable_backup(original: &[u8]) -> Result<()> {
    let path = format!("{STATE}/AmdSetup-F7G0114.original");
    match fs::read(&path) {
        Ok(data) if validate("F7G0114", &data) => Ok(()),
        Ok(_) => Err("AmdSetup backup has unexpected contents".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(super::atomic_bytes(&path, original)?),
        Err(e) => Err(e.into()),
    }
}

pub fn restore_flags() -> Result<()> {
    if let Some(flags) = super::load::<libc::c_long>(EFI_FLAGS)? {
        // Recovery restores inode flags only. The firmware payload is persistent.
        // efivarfs inode flags are rebuilt at every boot, and a BIOS update implies a
        // reboot, so a journal from another BIOS or for a vanished variable is stale.
        let file = match File::open(AMD) {
            Ok(file) if bios() == "F7G0114" => file,
            Ok(_) => {
                eprintln!("dropping AmdSetup flag journal from another BIOS");
                return Ok(super::remove_file(EFI_FLAGS)?);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(super::remove_file(EFI_FLAGS)?),
            Err(e) => return Err(e.into()),
        };
        ioctl(&file, 0x40086602, &mut { flags })?;
        super::remove_file(EFI_FLAGS)?;
    }
    Ok(())
}

pub fn set_mode(enabled: bool, original: &[u8]) -> Result<()> {
    restore_flags()?;
    let mut data = snapshot()?;
    if data != original {
        return Err("AmdSetup changed after confirmation was requested".into());
    }
    if data[DRD] == u8::from(enabled) {
        return Ok(());
    }
    durable_backup(&data)?;
    let mut flags: libc::c_long = 0;
    let original_file = File::open(AMD)?;
    ioctl(&original_file, 0x80086601, &mut flags)?;
    super::atomic(EFI_FLAGS, &flags)?;
    let result = (|| -> Result<()> {
        ioctl(&original_file, 0x40086602, &mut (flags & !IMMUTABLE))?;
        data[DRD] = u8::from(enabled);
        // efivarfs consumes the attributes and value together in one write.
        let len = OpenOptions::new().write(true).open(AMD)?.write(&data)?;
        if len != data.len() || snapshot()? != data {
            return Err("AmdSetup readback did not match".into());
        }
        Ok(())
    })();
    let recovery = restore_flags();
    recovery?;
    result
}

fn udc() -> io::Result<PathBuf> {
    let mut entries = fs::read_dir(UDC)?;
    let entry = entries
        .next()
        .transpose()?
        .ok_or_else(|| io::Error::other("USB DRD is inactive"))?;
    if entries.next().is_some() {
        return Err(io::Error::other("ambiguous USB device controllers"));
    }
    Ok(entry.path())
}

pub struct Gadget {
    pub file: File,
    udc: PathBuf,
}

impl Gadget {
    pub fn start(profile: Profile, mac: [u8; 6]) -> Result<Self> {
        let descriptor = profile
            .usb_descriptor()
            .ok_or("USB supports DualSense and DualSense Edge")?;
        let udc = udc()?;
        if !Path::new("/sys/kernel/config/usb_gadget").exists() {
            super::command(
                "/usr/bin/systemctl",
                &["start", "modprobe@libcomposite.service"],
            )?;
        }
        let dir = Path::new(GADGET);
        fs::create_dir(dir)?;
        let result = Self::setup(dir, udc, profile, descriptor, mac);
        if result.is_err() {
            if let Err(e) = restore() {
                eprintln!("USB gadget recovery: {e}");
            }
        }
        result
    }

    fn setup(
        dir: &Path,
        udc: PathBuf,
        profile: Profile,
        descriptor: &[u8],
        mac: [u8; 6],
    ) -> Result<Self> {
        let id = profile.identity();
        let serial = if mac != [0; 6] {
            mac.iter().map(|b| format!("{b:02X}")).collect()
        } else {
            let uuid = fs::read_to_string("/sys/class/dmi/id/product_uuid")?;
            uuid.chars()
                .filter(char::is_ascii_hexdigit)
                .take(16)
                .collect::<String>()
                .to_uppercase()
        };
        if serial.is_empty() {
            return Err("USB serial unavailable".into());
        }
        for (attr, value) in [
            ("idVendor", format!("0x{:04x}", id.vid)),
            ("idProduct", format!("0x{:04x}", id.pid)),
            ("bcdDevice", "0x0100".into()),
            ("bcdUSB", "0x0200".into()),
            ("max_speed", "high-speed".into()),
        ] {
            fs::write(dir.join(attr), value)?;
        }
        let strings = dir.join("strings/0x409");
        fs::create_dir(&strings)?;
        fs::write(strings.join("manufacturer"), id.provider)?;
        fs::write(strings.join("product"), id.name)?;
        fs::write(strings.join("serialnumber"), serial)?;
        let config = dir.join("configs/c.1");
        fs::create_dir(&config)?;
        fs::write(config.join("MaxPower"), "500")?;
        let hid = dir.join("functions/hid.usb0");
        fs::create_dir(&hid)?;
        for (attr, value) in [
            ("protocol", "0"),
            ("subclass", "0"),
            ("report_length", "64"),
            ("interval", "4"),
        ] {
            fs::write(hid.join(attr), value)?;
        }
        fs::write(hid.join("report_desc"), descriptor)?;
        symlink(&hid, config.join("hid.usb0"))?;
        fs::write(dir.join("UDC"), udc.file_name().unwrap().as_encoded_bytes())?;
        let dev = fs::read_to_string(hid.join("dev"))?;
        let device = format!("/dev/char/{}", dev.trim());
        // udev creates the link. Match the actual function's dev_t rather than an arbitrary hidg0.
        let mut file = None;
        for _ in 0..50 {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&device)
            {
                Ok(found) => {
                    file = Some(found);
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => sleep(Duration::from_millis(100)),
                Err(e) => return Err(e.into()),
            }
        }
        let file = file.ok_or("HID gadget character device unavailable")?;
        let enc = Encoder::new(profile, false);
        for id in [5, 9, 0x20] {
            let data = enc.feature(id, mac).unwrap();
            let mut report = [0u8; 72];
            report[0] = id;
            report[2..4].copy_from_slice(&(data.len() as u16).to_le_bytes());
            report[4..4 + data.len()].copy_from_slice(&data);
            ioctl(&file, 0x40486742, &mut report)?;
        }
        Ok(Self { file, udc })
    }

    pub fn connected(&self) -> bool {
        fs::read_to_string(self.udc.join("state")).is_ok_and(|s| s.trim() == "configured")
    }
}

impl Drop for Gadget {
    fn drop(&mut self) {
        if let Err(e) = restore() {
            eprintln!("USB gadget recovery: {e}");
        }
    }
}

pub fn restore() -> io::Result<()> {
    let dir = Path::new(GADGET);
    if !dir.exists() {
        return Ok(());
    }
    let udc = dir.join("UDC");
    if !fs::read_to_string(&udc)?.trim().is_empty() {
        fs::write(&udc, "\n")?;
    }
    super::remove_file(dir.join("configs/c.1/hid.usb0"))?;
    for child in [
        "configs/c.1/strings/0x409",
        "configs/c.1",
        "functions/hid.usb0",
        "strings/0x409",
        "",
    ] {
        match fs::remove_dir(dir.join(child)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[test]
fn firmware_layout_is_allowlisted() {
    let mut data = vec![0; AMD_SIZE];
    assert!(validate("F7G0114", &data));
    assert!(!validate("F7G0115", &data));
    assert!(!validate("F7G0114", &data[..AMD_SIZE - 1]));
    data[DRD] = 2;
    assert!(!validate("F7G0114", &data));
}

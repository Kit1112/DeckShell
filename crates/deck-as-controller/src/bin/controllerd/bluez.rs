use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use deck_as_controller::ipc::Address;
use deck_as_controller::profiles::Profile;
use serde::{Deserialize, Serialize};
use zbus::blocking::{connection::Builder, Connection, Proxy};
use zbus::fdo;
use zbus::message::Header;
use zbus::zvariant::{ObjectPath, OwnedFd, Value};

use super::{command, system_bus, Result};

const BLUETOOTH: &str = "org.bluez";
const ADAPTER: &str = "/org/bluez/hci0";
const MANAGER: &str = "/org/bluez";
const DROPIN: &str = "/run/systemd/system/bluetooth.service.d/90-deckshell-controller.conf";
const CONFIG: &str = "/run/deckshell-controller/bluetooth.conf";
const SAVED: &str = "/var/lib/deckshell-controller/bluez.json";
const RESTORE_PENDING: &str = "/run/deckshell-controller/bluez-restart.json";
const HID_UUID: &str = "00001124-0000-1000-8000-00805f9b34fb";
const AGENT_PATH: &str = "/org/deckshell/ControllerAgent";
const PROFILE_PATH: &str = "/org/deckshell/ControllerProfile";

fn adapter(bus: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(bus, BLUETOOTH, ADAPTER, "org.bluez.Adapter1")
}

fn device_path(address: Address) -> String {
    format!("{ADAPTER}/dev_{}", address.to_string().replace(':', "_"))
}

fn restart() -> Result<()> {
    command("/usr/bin/systemctl", &["daemon-reload"])?;
    command("/usr/bin/systemctl", &["restart", "bluetooth.service"])
}

fn wait_adapter(bus: &Connection) -> Result<Proxy<'_>> {
    let a = adapter(bus)?;
    for _ in 0..30 {
        if a.get_property::<bool>("Powered").is_ok() {
            return Ok(a);
        }
        sleep(Duration::from_millis(100));
    }
    Err("BlueZ hci0 is unavailable".into())
}

#[derive(Serialize, Deserialize)]
struct AdapterState {
    alias: String,
    name: String,
    powered: bool,
    discoverable: bool,
    pairable: bool,
    discoverable_timeout: u32,
    pairable_timeout: u32,
}

fn capture(a: &Proxy<'_>) -> Result<AdapterState> {
    Ok(AdapterState {
        alias: a.get_property("Alias")?,
        name: a.get_property("Name")?,
        powered: a.get_property("Powered")?,
        discoverable: a.get_property("Discoverable")?,
        pairable: a.get_property("Pairable")?,
        discoverable_timeout: a.get_property("DiscoverableTimeout")?,
        pairable_timeout: a.get_property("PairableTimeout")?,
    })
}

fn disconnect_devices(bus: &Connection) {
    type Objects = HashMap<
        zbus::zvariant::OwnedObjectPath,
        HashMap<String, HashMap<String, zbus::zvariant::OwnedValue>>,
    >;
    let Ok(manager) = Proxy::new(bus, BLUETOOTH, "/", "org.freedesktop.DBus.ObjectManager") else {
        return;
    };
    let Ok(objects): zbus::Result<Objects> = manager.call("GetManagedObjects", &()) else {
        return;
    };
    let mut disconnected = false;
    for (path, interfaces) in objects {
        let connected = interfaces
            .get("org.bluez.Device1")
            .and_then(|props| props.get("Connected"))
            .and_then(|value| bool::try_from(value).ok())
            .unwrap_or(false);
        if connected && path.as_str().starts_with("/org/bluez/hci0/") {
            if let Ok(device) = Proxy::new(bus, BLUETOOTH, path, "org.bluez.Device1") {
                disconnected |= device.call::<_, _, ()>("Disconnect", &()).is_ok();
            }
        }
    }
    if disconnected {
        sleep(Duration::from_secs(2));
    }
}

pub fn restore() -> Result<()> {
    let saved = super::load::<AdapterState>(SAVED)?;
    if Path::new(DROPIN).exists() {
        if let Ok(bus) = system_bus() {
            disconnect_devices(&bus);
        }
        super::atomic(RESTORE_PENDING, &true)?;
        super::remove_file(DROPIN)?;
    }
    // The pending marker lives in the runtime directory, which systemd deletes after a
    // failed ExecStopPost. The running daemon's command line is the durable evidence.
    if Path::new(RESTORE_PENDING).exists() || running_with_config(Path::new("/proc")) {
        restart()?;
        super::remove_file(RESTORE_PENDING)?;
    }
    if let Some(saved) = saved {
        let bus = system_bus()?;
        let a = wait_adapter(&bus)?;
        // BlueZ returns its automatic name through Alias when no static alias is set.
        a.set_property(
            "Alias",
            if saved.alias == saved.name {
                ""
            } else {
                saved.alias.as_str()
            },
        )?;
        a.set_property("PairableTimeout", saved.pairable_timeout)?;
        a.set_property("DiscoverableTimeout", saved.discoverable_timeout)?;
        if saved.powered || saved.discoverable {
            a.set_property("Powered", true)?;
            a.set_property("Discoverable", saved.discoverable)?;
        }
        a.set_property("Pairable", saved.pairable)?;
        if !saved.powered {
            a.set_property("Powered", false)?;
        }
        super::remove_file(SAVED)?;
    }
    super::remove_file(CONFIG)?;
    Ok(())
}

fn bluetooth_config(original: &str, profile: Profile) -> String {
    let id = profile.identity();
    let identity = format!(
        "Class = 0x002508\nDeviceID = usb:{:04X}:{:04X}:{:04X}\nName = {}\n",
        id.vid, id.pid, id.version, id.name
    );
    let mut config = String::new();
    let mut general = false;
    let mut found = false;
    for line in original.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            general = trimmed == "[General]";
            if general {
                if !found {
                    config.push_str("[General]\n");
                    config.push_str(&identity);
                    found = true;
                }
                continue;
            }
        }
        if general
            && trimmed
                .split_once('=')
                .is_some_and(|(key, _)| matches!(key.trim(), "Class" | "DeviceID" | "Name"))
        {
            continue;
        }
        config.push_str(line);
        config.push('\n');
    }
    if found {
        config
    } else {
        format!("[General]\n{identity}{config}")
    }
}

#[test]
fn gamepad_identity_preserves_other_bluez_sections() {
    let input =
        "[Policy]\nName = Other\n[General]\nName = Deck\nClass=0x1234\nFastConnectable=true\n";
    let config = bluetooth_config(input, Profile::SwitchPro);
    assert!(config.starts_with("[Policy]\nName = Other\n[General]\n"));
    assert!(config
        .contains("DeviceID = usb:057E:2009:0100\nName = Pro Controller\nFastConnectable=true\n"));
    assert!(!config.contains("0x1234"));
}

/// True while a bluetoothd started from this service's runtime drop-in is still alive.
fn running_with_config(proc: &Path) -> bool {
    use std::io::Read;
    fs::read_dir(proc)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().as_encoded_bytes().iter().all(u8::is_ascii_digit))
        .any(|entry| {
            let mut args = Vec::new();
            fs::File::open(entry.path().join("cmdline"))
                .and_then(|f| f.take(4096).read_to_end(&mut args))
                .is_ok()
                && args
                    .split(|&b| b == 0)
                    .collect::<Vec<_>>()
                    .windows(2)
                    .any(|w| w[0] == b"-f" && w[1] == CONFIG.as_bytes())
                && args.split(|&b| b == 0).next().is_some_and(|a| a.ends_with(b"/bluetoothd"))
        })
}

#[test]
fn detects_bluetoothd_left_on_the_gamepad_config() {
    let root = std::env::temp_dir().join(format!("deckshell-bluez-test-{}", std::process::id()));
    let pid = root.join("42");
    fs::create_dir_all(&pid).unwrap();
    fs::write(pid.join("cmdline"), b"/usr/lib/bluetooth/bluetoothd\0").unwrap();
    assert!(!running_with_config(&root));
    let ours = format!("/usr/lib/bluetooth/bluetoothd\0-P\0input,hostname,a2dp,avrcp\0-f\0{CONFIG}\0");
    fs::write(pid.join("cmdline"), ours).unwrap();
    assert!(running_with_config(&root));
    fs::remove_dir_all(&root).unwrap();
}

fn install_identity(profile: Profile) -> Result<()> {
    let daemon = [
        "/usr/lib/bluetooth/bluetoothd",
        "/usr/libexec/bluetooth/bluetoothd",
    ]
    .into_iter()
    .find(|p| Path::new(p).is_file())
    .ok_or("bluetoothd unavailable")?;
    let bus = system_bus()?;
    let a = wait_adapter(&bus)?;
    super::atomic(SAVED, &capture(&a)?)?;
    let original = fs::read_to_string("/etc/bluetooth/main.conf").or_else(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Ok(String::new())
        } else {
            Err(e)
        }
    })?;
    let config = bluetooth_config(&original, profile);
    super::atomic_bytes(CONFIG, config.as_bytes())?;
    fs::create_dir_all(Path::new(DROPIN).parent().unwrap())?;
    disconnect_devices(&bus);
    let dropin = format!(
        "[Service]\nExecStart=\nExecStart={daemon} -P input,hostname,a2dp,avrcp -f {CONFIG}\n"
    );
    super::atomic_bytes(DROPIN, dropin.as_bytes())?;
    restart()?;
    let bus = system_bus()?;
    wait_adapter(&bus)?.set_property("Powered", true)?;
    Ok(())
}

type PairUntil = Arc<Mutex<Option<Instant>>>;

struct Agent {
    until: PairUntil,
    owner: String,
}

impl Agent {
    fn check(&self, header: &Header<'_>) -> fdo::Result<()> {
        if header
            .sender()
            .is_some_and(|sender| sender.as_str() == self.owner)
            && self
                .until
                .lock()
                .unwrap()
                .is_some_and(|t| t > Instant::now())
        {
            Ok(())
        } else {
            Err(fdo::Error::AccessDenied(
                "controller pairing window closed".into(),
            ))
        }
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}
    fn cancel(&self) {}
    fn request_pin_code(
        &self,
        _device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        self.check(&header)?;
        Ok("0000".into())
    }
    fn request_passkey(
        &self,
        _device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        self.check(&header)?;
        Ok(0)
    }
    fn request_confirmation(
        &self,
        _device: ObjectPath<'_>,
        _passkey: u32,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        self.check(&header)
    }
    fn request_authorization(
        &self,
        _device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        self.check(&header)
    }
    fn authorize_service(
        &self,
        _device: ObjectPath<'_>,
        uuid: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        if uuid != HID_UUID {
            return Err(fdo::Error::AccessDenied("HID only".into()));
        }
        self.check(&header)
    }
    fn display_pin_code(&self, _device: ObjectPath<'_>, _pin: &str) {}
    fn display_passkey(&self, _device: ObjectPath<'_>, _passkey: u32, _entered: u16) {}
}

struct Sdp;
#[zbus::interface(name = "org.bluez.Profile1")]
impl Sdp {
    fn release(&self) {}
    fn new_connection(
        &self,
        _device: ObjectPath<'_>,
        _fd: OwnedFd,
        _properties: HashMap<String, Value<'_>>,
    ) {
    }
    fn request_disconnection(&self, _device: ObjectPath<'_>) {}
}

pub struct Bluez {
    bus: Connection,
    pub mac: Address,
    until: PairUntil,
    owner: String,
}

impl Bluez {
    pub fn start(profile: Profile) -> Result<Self> {
        restore()?;
        if let Err(e) = install_identity(profile) {
            if let Err(cleanup) = restore() {
                eprintln!("BlueZ recovery: {cleanup}");
            }
            return Err(e);
        }
        match Self::register(profile) {
            Ok(bluez) => Ok(bluez),
            Err(e) => {
                if let Err(cleanup) = restore() {
                    eprintln!("BlueZ recovery: {cleanup}");
                }
                Err(e)
            }
        }
    }

    fn register(profile: Profile) -> Result<Self> {
        let system = system_bus()?;
        let owner: String = Proxy::new(
            &system,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )?
        .call("GetNameOwner", &BLUETOOTH)?;
        let until = Arc::new(Mutex::new(None));
        let bus = Builder::system()?
            .method_timeout(Duration::from_secs(3))
            .serve_at(
                AGENT_PATH,
                Agent {
                    until: until.clone(),
                    owner: owner.clone(),
                },
            )?
            .serve_at(PROFILE_PATH, Sdp)?
            .build()?;
        let managers = Proxy::new(&bus, BLUETOOTH, MANAGER, "org.bluez.ProfileManager1")?;
        let params = HashMap::from([
            ("ServiceRecord", Value::from(profile.sdp())),
            ("Role", Value::from("server")),
            ("RequireAuthentication", Value::from(false)),
            ("RequireAuthorization", Value::from(false)),
            ("AutoConnect", Value::from(false)),
        ]);
        managers.call::<_, _, ()>(
            "RegisterProfile",
            &(ObjectPath::try_from(PROFILE_PATH)?, HID_UUID, params),
        )?;
        let agents = Proxy::new(&bus, BLUETOOTH, MANAGER, "org.bluez.AgentManager1")?;
        let path = ObjectPath::try_from(AGENT_PATH)?;
        agents.call::<_, _, ()>("RegisterAgent", &(&path, "NoInputNoOutput"))?;
        agents.call::<_, _, ()>("RequestDefaultAgent", &path)?;
        let a = adapter(&bus)?;
        let mac = a.get_property::<String>("Address")?.parse::<Address>()?;
        a.set_property("Alias", "")?;
        let instance = Self {
            bus: bus.clone(),
            mac,
            until,
            owner,
        };
        instance.close_pairing()?;
        Ok(instance)
    }

    pub fn available(&self) -> bool {
        Proxy::new(
            &self.bus,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )
        .and_then(|proxy| proxy.call::<_, _, String>("GetNameOwner", &BLUETOOTH))
        .is_ok_and(|owner| owner == self.owner)
    }

    pub fn open_pairing(&self) -> Result<()> {
        let a = adapter(&self.bus)?;
        *self.until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(180));
        let result = (|| -> Result<()> {
            a.set_property("PairableTimeout", 180u32)?;
            a.set_property("DiscoverableTimeout", 180u32)?;
            a.set_property("Pairable", true)?;
            a.set_property("Discoverable", true)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = self.close_pairing();
        }
        result
    }

    pub fn close_pairing(&self) -> Result<()> {
        *self.until.lock().unwrap() = None;
        let a = adapter(&self.bus)?;
        let discoverable = a.set_property("Discoverable", false);
        a.set_property("Pairable", false)?;
        discoverable?;
        Ok(())
    }

    pub fn pairing_deadline(&self) -> Option<Instant> {
        *self.until.lock().unwrap()
    }

    pub fn paired(&self, address: Address) -> bool {
        let path = device_path(address);
        Proxy::new(&self.bus, BLUETOOTH, path.as_str(), "org.bluez.Device1")
            .and_then(|proxy| proxy.get_property::<bool>("Paired"))
            .unwrap_or(false)
    }

    pub fn name(&self, address: Address) -> String {
        let path = device_path(address);
        Proxy::new(&self.bus, BLUETOOTH, path.as_str(), "org.bluez.Device1")
            .and_then(|proxy| proxy.get_property::<String>("Alias"))
            .unwrap_or_else(|_| address.to_string())
            .chars()
            .take(80)
            .collect()
    }

    pub fn forget(&self, address: Address) -> Result<()> {
        let path = device_path(address);
        let a = adapter(&self.bus)?;
        match a.call::<_, _, ()>("RemoveDevice", &ObjectPath::try_from(path.as_str())?) {
            Err(zbus::Error::MethodError(name, _, _))
                if name.as_str() == "org.bluez.Error.DoesNotExist" =>
            {
                Ok(())
            }
            result => Ok(result?),
        }
    }
}

pub fn forget_stock(address: Address) -> Result<()> {
    let bus = system_bus()?;
    let a = adapter(&bus)?;
    let path = device_path(address);
    match a.call::<_, _, ()>("RemoveDevice", &ObjectPath::try_from(path.as_str())?) {
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.bluez.Error.DoesNotExist" =>
        {
            Ok(())
        }
        result => Ok(result?),
    }
}

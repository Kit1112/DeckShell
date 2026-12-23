mod bluez;
mod deck;
mod decky;
mod hid;
mod session;
mod usb;

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use deck_as_controller::ipc::{
    self, Address, Host, Operation, Options, Reply, Request, Status, Transport,
};
use deck_as_controller::profiles::Profile;
use serde::{de::DeserializeOwned, Serialize};
use session::{Action, Peer, Session};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const RUN: &str = "/run/deckshell-controller";
const STATE: &str = "/var/lib/deckshell-controller";
const HOSTS: &str = "/var/lib/deckshell-controller/hosts.json";
const MAX_HOSTS: usize = 32;
const RECONNECT: Duration = Duration::from_secs(5);
static TERMINATING: AtomicBool = AtomicBool::new(false);

fn main() -> std::process::ExitCode {
    if std::env::var("DECKSHELL_DRYRUN").as_deref() == Ok("1") {
        eprintln!("controller hardware service disabled in dry-run");
        return std::process::ExitCode::FAILURE;
    }
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("deckshell-controllerd: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    require_deck()?;
    match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [cmd] if cmd == "recover" => recover(),
        [] => {
            let uid = deck_uid()?;
            let listener = activation_socket()?;
            extern "C" fn terminate(_: libc::c_int) {
                TERMINATING.store(true, Ordering::Relaxed);
            }
            unsafe {
                libc::signal(libc::SIGTERM, terminate as *const () as libc::sighandler_t);
                libc::signal(libc::SIGINT, terminate as *const () as libc::sighandler_t);
            }
            deck::runtime_dir()?;
            // A failed recovery must not take the IPC down: the page has to show the
            // error, and every later `start` repeats recovery before touching hardware.
            let recovery = recover();
            let mut service = Service::new()?;
            if let Err(e) = recovery {
                eprintln!("startup recovery: {e}");
                service.last_error = Some(format!("recovery: {e}"));
            }
            let mut clients: Vec<Client> = Vec::new();
            while !TERMINATING.load(Ordering::Relaxed) {
                if clients.len() < 4 {
                    if let Some(client) = Client::accept(&listener, uid)? {
                        clients.push(client);
                    }
                }
                clients.retain_mut(|client| client.tick(&mut service));
                service.tick();
                if service.active.is_none() && clients.is_empty() {
                    let mut socket = libc::pollfd {
                        fd: listener.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    unsafe { libc::poll(&mut socket, 1, 1000) };
                } else if service.active.as_ref().is_none_or(|a| a.session.is_none()) {
                    sleep(Duration::from_millis(8));
                }
            }
            service.stop()
        }
        _ => Err("expected no arguments or recover".into()),
    }
}

fn require_deck() -> Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        return Err("system service requires root".into());
    }
    let vendor = fs::read_to_string("/sys/class/dmi/id/sys_vendor")?;
    let product = fs::read_to_string("/sys/class/dmi/id/product_name")?;
    if vendor.trim() != "Valve" || !matches!(product.trim(), "Jupiter" | "Galileo") {
        return Err("controller service requires a Valve Steam Deck".into());
    }
    Ok(())
}

fn activation_socket() -> Result<UnixListener> {
    let pid = std::env::var("LISTEN_PID")?.parse::<u32>()?;
    if pid != std::process::id() || std::env::var("LISTEN_FDS")? != "1" {
        return Err("expected one systemd activation socket".into());
    }
    if unsafe { libc::fcntl(3, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error().into());
    }
    let listener = unsafe { UnixListener::from_raw_fd(3) };
    if listener.local_addr()?.as_pathname() != Some(Path::new(ipc::SOCKET)) {
        return Err("unexpected activation socket".into());
    }
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn deck_uid() -> io::Result<libc::uid_t> {
    // NSS lookup is performed once, before worker threads are started.
    let entry = unsafe { libc::getpwnam(c"deck".as_ptr()) };
    if entry.is_null() || unsafe { (*entry).pw_uid } == 0 {
        return Err(io::Error::other("non-root deck account required"));
    }
    Ok(unsafe { (*entry).pw_uid })
}

struct Client {
    stream: UnixStream,
    frame: Vec<u8>,
    deadline: Instant,
}

impl Client {
    fn accept(listener: &UnixListener, uid: libc::uid_t) -> io::Result<Option<Self>> {
        let stream = match listener.accept() {
            Ok((s, _)) => s,
            // a client that gave up while it was queued is not a reason to end the service
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::ConnectionAborted | io::ErrorKind::Interrupted) => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
        let mut size = std::mem::size_of_val(&credentials) as libc::socklen_t;
        let result = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut credentials as *mut libc::ucred).cast(),
                &mut size,
            )
        };
        if result != 0 || credentials.uid != uid {
            return Ok(None);
        }
        stream.set_nonblocking(true)?;
        Ok(Some(Self {
            stream,
            frame: Vec::new(),
            deadline: Instant::now() + Duration::from_secs(2),
        }))
    }

    fn tick(&mut self, service: &mut Service) -> bool {
        if Instant::now() >= self.deadline {
            return false;
        }
        let mut chunk = [0; 4096];
        match self.stream.read(&mut chunk) {
            Ok(0) => return false,
            Ok(n) => self.frame.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => return false,
        }
        let Some(prefix) = self.frame.get(..4) else {
            return true;
        };
        let size = u32::from_be_bytes(prefix.try_into().unwrap()) as usize;
        let reply = if !(1..=ipc::MAX_FRAME).contains(&size) || self.frame.len() > size + 4 {
            Reply::Error {
                message: "invalid frame size".into(),
            }
        } else if self.frame.len() < size + 4 {
            return true;
        } else {
            match ipc::read_frame::<Request>(&self.frame[..]) {
                Ok(req) if req.version == ipc::VERSION => service.dispatch(req.operation),
                Ok(_) => Reply::Error {
                    message: "unsupported IPC version".into(),
                },
                Err(e) => Reply::Error {
                    message: e.to_string(),
                },
            }
        };
        // Bounded replies fit within the default Linux Unix socket send buffer.
        let _ = ipc::write_frame(&mut self.stream, &reply);
        false
    }
}

pub fn system_bus() -> zbus::Result<zbus::blocking::Connection> {
    zbus::blocking::connection::Builder::system()?
        .method_timeout(Duration::from_secs(3))
        .build()
}

pub fn command(path: &str, args: &[&str]) -> Result<()> {
    let mut child = Command::new(path)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    let due = Instant::now() + Duration::from_secs(18);
    loop {
        if let Some(exit) = child.try_wait()? {
            return if exit.success() {
                Ok(())
            } else {
                Err(format!("{path}: {exit}").into())
            };
        }
        if Instant::now() >= due {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{path}: timed out").into());
        }
        sleep(Duration::from_millis(50));
    }
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn load<T: DeserializeOwned>(path: &str) -> io::Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn atomic(path: &str, value: &impl Serialize) -> io::Result<()> {
    atomic_bytes(path, &serde_json::to_vec(value)?)
}

pub fn atomic_bytes(path: &str, bytes: &[u8]) -> io::Result<()> {
    let temporary = format!("{path}.tmp");
    remove_file(&temporary)?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    File::open(Path::new(path).parent().unwrap())?.sync_all()
}

fn recover() -> Result<()> {
    let checks: [(&str, Result<()>); 6] = [
        ("sleep", deck::restore_sleep().map_err(Into::into)),
        ("screen", deck::restore_screen().map_err(Into::into)),
        ("input", deck::restore_controller().map_err(Into::into)),
        ("USB gadget", usb::restore().map_err(Into::into)),
        ("UEFI inode flags", usb::restore_flags()),
        ("BlueZ", bluez::restore()),
    ];
    let failures: Vec<_> = checks
        .into_iter()
        .filter_map(|(name, result)| result.err().map(|err| format!("{name}: {err}")))
        .collect();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; ").into())
    }
}

enum Endpoint {
    Bluetooth(Box<Wireless>),
    Usb(usb::Gadget),
}

struct Wireless {
    adapter: bluez::Bluez,
    listener: hid::Listener,
    outbound: Option<hid::Outbound>,
    target: Option<Address>,
    retry_at: Instant,
    health_at: Instant,
    reconnect: bool,
}

impl Wireless {
    fn start(profile: Profile, target: Option<Address>) -> Result<Self> {
        let adapter = bluez::Bluez::start(profile)?;
        let listener = hid::Listener::new(adapter.mac)?;
        if target.is_none() {
            adapter.open_pairing()?;
        }
        Ok(Self {
            adapter,
            listener,
            outbound: None,
            target,
            retry_at: Instant::now(),
            health_at: Instant::now() + Duration::from_secs(3),
            reconnect: true,
        })
    }

    fn connect(&mut self, address: Address, now: Instant) {
        self.outbound = None;
        self.listener.clear();
        self.target = Some(address);
        self.reconnect = true;
        self.retry_at = now;
    }

    fn tick(
        &mut self,
        now: Instant,
        connected: bool,
        hosts: &[Host],
        profile: Profile,
    ) -> Result<Option<hid::Link>> {
        if now >= self.health_at {
            if !self.adapter.available() {
                return Err("BlueZ exited during controller mode".into());
            }
            self.health_at = now + Duration::from_secs(3);
        }
        let deadline = self.adapter.pairing_deadline();
        let pairing = deadline.is_some_and(|t| t > now);
        if deadline.is_some() && !pairing {
            self.adapter.close_pairing()?;
        }
        if connected {
            return Ok(None);
        }
        if let Some(link) = self.listener.accept(now, |addr| {
            pairing
                || hosts
                    .iter()
                    .any(|h| h.address == addr && h.profile == profile)
        })? {
            if self.adapter.paired(link.address) {
                self.outbound = None;
                return Ok(Some(link));
            }
        }
        if pairing {
            return Ok(None);
        }
        if self.outbound.is_none() && self.reconnect && now >= self.retry_at {
            if let Some(address) = self.target {
                self.retry_at = now + RECONNECT;
                if self.adapter.paired(address) {
                    self.outbound = hid::Outbound::new(self.adapter.mac, address, now).ok();
                }
            }
        }
        if let Some(outbound) = &mut self.outbound {
            match outbound.poll(now) {
                Ok(Some(link)) => {
                    self.outbound = None;
                    return Ok(Some(link));
                }
                Err(_) => {
                    self.outbound = None;
                    self.retry_at = now + RECONNECT;
                }
                Ok(None) => {}
            }
        }
        Ok(None)
    }
}

struct Active {
    // Close the active link and release its Deck state before tearing down transport.
    session: Option<Session>,
    endpoint: Endpoint,
    profile: Profile,
    usb_retry_at: Instant,
}

struct Confirmation {
    token: String,
    expires: Instant,
    enabled: bool,
    snapshot: Vec<u8>,
}

struct Service {
    active: Option<Active>,
    hosts: Vec<Host>,
    options: Options,
    confirmation: Option<Confirmation>,
    last_error: Option<String>,
    next_decky_check: Instant,
    decky_conflict: bool,
}

impl Service {
    fn new() -> Result<Self> {
        let mut hosts: Vec<Host> = load(HOSTS)?.unwrap_or_default();
        hosts.truncate(MAX_HOSTS);
        Ok(Self {
            active: None,
            hosts,
            options: Options::default(),
            confirmation: None,
            last_error: None,
            next_decky_check: Instant::now(),
            decky_conflict: false,
        })
    }

    fn status(&self) -> Status {
        let mut status = Status {
            options: self.options,
            hosts: self.hosts.clone(),
            usb_mode: usb::status(),
            last_error: self.last_error.clone(),
            decky_conflict: Some(self.decky_conflict),
            ..Default::default()
        };
        if let Some(active) = &self.active {
            status.profile = Some(active.profile);
            status.connected = active.session.is_some();
            status.screen_off = deck::screen_is_off();
            status.transport = Some(match &active.endpoint {
                Endpoint::Bluetooth(bt) => {
                    status.target = bt.target;
                    status.reconnecting = bt.reconnect && bt.target.is_some() && !status.connected;
                    status.pairing_seconds = bt.adapter.pairing_deadline().map_or(0, |deadline| {
                        deadline
                            .saturating_duration_since(Instant::now())
                            .as_secs_f64()
                            .ceil() as u64
                    });
                    Transport::Bluetooth
                }
                Endpoint::Usb(_) => Transport::Usb,
            });
        }
        status
    }

    fn dispatch(&mut self, op: Operation) -> Reply {
        match self.apply(op) {
            Ok(Some(reply)) => reply,
            Ok(None) => Reply::State {
                status: self.status(),
            },
            Err(e) => Reply::Error {
                message: e.to_string(),
            },
        }
    }

    fn stop(&mut self) -> Result<()> {
        self.confirmation = None;
        drop(self.active.take());
        recover()
    }

    fn apply(&mut self, op: Operation) -> Result<Option<Reply>> {
        if matches!(op, Operation::Start { .. } | Operation::PrepareUsbMode { .. } | Operation::ConfirmUsbMode { .. } | Operation::Forget { .. }) {
            self.check_decky();
            if self.decky_conflict {
                return Err("Decky Deck as Controller plugin conflict".into());
            }
        }
        match op {
            Operation::Status => {
                if Instant::now() >= self.next_decky_check {
                    self.check_decky();
                }
            }
            Operation::Start {
                transport,
                profile,
                options,
            } => {
                if self.active.is_some() {
                    return Err("controller mode already active; stop it first".into());
                }
                self.stop()?;
                let endpoint = match transport {
                    Transport::Bluetooth => {
                        let target = self
                            .hosts
                            .iter()
                            .find(|h| h.profile == profile)
                            .map(|h| h.address);
                        Wireless::start(profile, target).map(|bt| Endpoint::Bluetooth(Box::new(bt)))
                    }
                    Transport::Usb => usb::Gadget::start(profile, self.mac()).map(Endpoint::Usb),
                };
                match endpoint {
                    Ok(endpoint) => {
                        self.options = options;
                        self.last_error = None;
                        self.active = Some(Active {
                            session: None,
                            endpoint,
                            profile,
                            usb_retry_at: Instant::now(),
                        });
                    }
                    Err(e) => {
                        if let Err(cleanup) = self.stop() {
                            return Err(format!("{e}; recovery: {cleanup}").into());
                        }
                        return Err(e);
                    }
                }
            }
            Operation::Stop => {
                self.stop()?;
                self.last_error = None;
            }
            Operation::SetOptions { options } => {
                if let Some(session) = self.active.as_mut().and_then(|a| a.session.as_mut()) {
                    if self.options.keep_awake != options.keep_awake {
                        session.keep_awake(options.keep_awake)?;
                    }
                    if self.options.screen_off != options.screen_off {
                        if let Err(e) = Session::new_screen(options.screen_off) {
                            let _ = session.keep_awake(self.options.keep_awake);
                            return Err(e);
                        }
                    }
                }
                self.options = options;
            }
            Operation::Pair => {
                let active = self.active.as_mut().ok_or("start Bluetooth mode first")?;
                let Endpoint::Bluetooth(bt) = &mut active.endpoint else {
                    return Err("start Bluetooth mode first".into());
                };
                bt.adapter.open_pairing()?;
                drop(active.session.take());
                bt.outbound = None;
                bt.listener.clear();
            }
            Operation::Connect { address } => {
                let active = self.active.as_mut().ok_or("start Bluetooth mode first")?;
                let Endpoint::Bluetooth(bt) = &mut active.endpoint else {
                    return Err("start Bluetooth mode first".into());
                };
                if !self
                    .hosts
                    .iter()
                    .any(|h| h.address == address && h.profile == active.profile)
                {
                    return Err("address is not remembered for this profile".into());
                }
                if !bt.adapter.paired(address) {
                    return Err("Bluetooth pairing is missing; pair the device again".into());
                }
                bt.adapter.close_pairing()?;
                drop(active.session.take());
                bt.connect(address, Instant::now());
            }
            Operation::Forget { address } => self.forget(address)?,
            Operation::ToggleScreen | Operation::SetScreen { .. } => {
                if self.active.as_ref().is_none_or(|a| a.session.is_none()) {
                    return Err("no connected host".into());
                }
                let off = match op {
                    Operation::SetScreen { off } => off,
                    _ => !deck::screen_is_off(),
                };
                Session::new_screen(off)?;
            }
            Operation::PrepareUsbMode { enabled } => {
                if self.active.is_some() {
                    return Err("stop controller mode before changing USB mode".into());
                }
                let snapshot = usb::snapshot()?;
                let mut random = [0u8; 16];
                File::open("/dev/urandom")?.read_exact(&mut random)?;
                let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
                self.confirmation = Some(Confirmation {
                    token: token.clone(),
                    expires: Instant::now() + Duration::from_secs(30),
                    enabled,
                    snapshot,
                });
                return Ok(Some(Reply::ConfirmUsbMode {
                    token,
                    enabled,
                    expires_in: 30,
                    reboot_required: true,
                }));
            }
            Operation::ConfirmUsbMode { token } => {
                if self.active.is_some() {
                    return Err("stop controller mode before changing USB mode".into());
                }
                let prepared = self
                    .confirmation
                    .take()
                    .filter(|c| c.token == token && c.expires > Instant::now())
                    .ok_or("USB mode confirmation missing or expired")?;
                usb::set_mode(prepared.enabled, &prepared.snapshot)?;
            }
        }
        Ok(None)
    }

    fn mac(&self) -> [u8; 6] {
        let adapter = fs::read_to_string("/sys/class/bluetooth/hci0/address")
            .ok()
            .and_then(|s| s.trim().parse::<Address>().ok());
        if let Some(address) = adapter {
            return address.0;
        }
        let uuid = fs::read_to_string("/sys/class/dmi/id/product_uuid").unwrap_or_default();
        let mut mac = [0; 6];
        let hex: Vec<u8> = uuid.bytes().filter(u8::is_ascii_hexdigit).collect();
        if hex.len() == 32 {
            for (dest, digits) in mac.iter_mut().zip(hex[20..].chunks_exact(2)) {
                if let Ok(text) = std::str::from_utf8(digits) {
                    *dest = u8::from_str_radix(text, 16).unwrap_or_default();
                }
            }
            mac[0] = (mac[0] | 2) & !1;
        }
        mac
    }

    fn forget(&mut self, address: Address) -> Result<()> {
        if !self.hosts.iter().any(|h| h.address == address) {
            return Err("address is not remembered".into());
        }
        let hosts: Vec<_> = self
            .hosts
            .iter()
            .filter(|h| h.address != address)
            .cloned()
            .collect();
        if let Some(Active {
            endpoint: Endpoint::Bluetooth(bt),
            session,
            ..
        }) = &mut self.active
        {
            if session.as_ref().is_some_and(
                |s| matches!(&s.peer, Peer::Bluetooth(link) if link.address == address),
            ) {
                drop(session.take());
            }
            if bt.target == Some(address) {
                bt.target = None;
                bt.outbound = None;
            }
            bt.adapter.forget(address)?;
        } else {
            bluez::forget_stock(address)?;
        }
        atomic(HOSTS, &hosts)?;
        self.hosts = hosts;
        Ok(())
    }

    fn check_decky(&mut self) {
        self.decky_conflict = decky::conflict();
        self.next_decky_check = Instant::now() + Duration::from_secs(1);
    }

    fn tick(&mut self) {
        if self.active.is_some() && Instant::now() >= self.next_decky_check {
            self.check_decky();
        }
        if self.decky_conflict && self.active.is_some() {
            if let Err(error) = self.stop() {
                self.last_error = Some(error.to_string());
            }
            return;
        }
        if let Err(e) = self.update() {
            eprintln!("controller mode stopped: {e}");
            self.last_error = Some(e.to_string());
            if let Err(cleanup) = self.stop() {
                eprintln!("controller mode recovery: {cleanup}");
                self.last_error = Some(format!("{e}; recovery: {cleanup}"));
            }
        }
    }

    fn update(&mut self) -> Result<()> {
        let Some(active) = &mut self.active else {
            return Ok(());
        };
        let now = Instant::now();
        let profile = active.profile;
        match &mut active.endpoint {
            Endpoint::Bluetooth(bt) => {
                if let Some(link) = bt.tick(now, active.session.is_some(), &self.hosts, profile)? {
                    bt.adapter.close_pairing()?;
                    if profile == Profile::SwitchPro {
                        let _ = link.ctrl.allow_sniff();
                        let _ = link.intr.allow_sniff();
                    } else if let Err(e) = link.intr.keep_active() {
                        eprintln!("Bluetooth link policy unchanged: {e}");
                    }
                    let addr = link.address;
                    let session = Session::new(Peer::Bluetooth(link), profile, self.options)?;
                    let mut hosts = self.hosts.clone();
                    hosts.retain(|host| host.address != addr);
                    hosts.insert(
                        0,
                        Host {
                            address: addr,
                            name: bt.adapter.name(addr),
                            profile,
                        },
                    );
                    hosts.truncate(MAX_HOSTS);
                    atomic(HOSTS, &hosts)?;
                    self.hosts = hosts;
                    self.last_error = None;
                    bt.target = Some(addr);
                    bt.reconnect = true;
                    active.session = Some(session);
                }
            }
            Endpoint::Usb(usb) if now >= active.usb_retry_at => {
                active.usb_retry_at = now + Duration::from_millis(100);
                if usb.connected() {
                    if active.session.is_none() {
                        active.session = Some(Session::new(Peer::Usb, profile, self.options)?);
                        self.last_error = None;
                    }
                } else {
                    drop(active.session.take());
                }
            }
            Endpoint::Usb(_) => {}
        }
        let Some(session) = &mut active.session else {
            return Ok(());
        };
        let (gadget, mac) = match &active.endpoint {
            Endpoint::Bluetooth(bt) => (None, bt.adapter.mac.0),
            Endpoint::Usb(gadget) => (Some(gadget), [0; 6]),
        };
        match session.tick(gadget, self.options, mac, now.max(Instant::now())) {
            Ok(Action::Continue) => {}
            Ok(Action::Stop) => self.stop()?,
            Ok(Action::Unpair) => {
                if let Peer::Bluetooth(link) = &session.peer {
                    let addr = link.address;
                    self.forget(addr)?;
                    if let Some(Active {
                        endpoint: Endpoint::Bluetooth(bt),
                        ..
                    }) = &mut self.active
                    {
                        bt.adapter.open_pairing()?;
                    }
                }
            }
            result => {
                drop(active.session.take());
                self.last_error = result.as_ref().err().map(|err| err.to_string());
                match &mut active.endpoint {
                    Endpoint::Bluetooth(bt) => {
                        bt.reconnect = !matches!(result, Ok(Action::Disconnect));
                        bt.retry_at = now + RECONNECT;
                    }
                    Endpoint::Usb(_) => active.usb_retry_at = now + Duration::from_millis(500),
                }
            }
        }
        Ok(())
    }
}

use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use deck_as_controller::ipc::Address;

const BT: i32 = libc::AF_BLUETOOTH;
const CONTROL: u16 = 0x11;
const INTERRUPT: u16 = 0x13;

#[repr(C)]
struct L2Addr {
    family: libc::sa_family_t,
    psm: u16,
    address: [u8; 6],
    cid: u16,
    addr_type: u8,
}

fn sockaddr(psm: u16, address: Address) -> L2Addr {
    let mut little_endian = address.0;
    little_endian.reverse();
    L2Addr {
        family: BT as _,
        psm: psm.to_le(),
        address: little_endian,
        cid: 0,
        addr_type: 0,
    }
}

fn cvt(n: i32) -> io::Result<i32> {
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(n)
    }
}

pub struct Socket(OwnedFd);

impl Socket {
    fn new() -> io::Result<Self> {
        // Linux Bluetooth Classic L2CAP, nonblocking and close-on-exec.
        let fd = cvt(unsafe {
            libc::socket(
                BT,
                libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        })?;
        let socket = Self(unsafe { OwnedFd::from_raw_fd(fd) });
        socket.option(274, 4, &[2, 0])?; // SOL_BLUETOOTH, BT_SECURITY, MEDIUM
        Ok(socket)
    }

    fn option(&self, level: i32, key: i32, value: &[u8]) -> io::Result<()> {
        cvt(unsafe {
            libc::setsockopt(
                self.fd(),
                level,
                key,
                value.as_ptr().cast(),
                value.len() as _,
            )
        })?;
        Ok(())
    }

    pub fn allow_sniff(&self) -> io::Result<()> {
        self.option(274, 9, &[0])
    }

    pub fn listen(address: Address, psm: u16) -> io::Result<Self> {
        let socket = Self::new()?;
        let address = sockaddr(psm, address);
        cvt(unsafe {
            libc::bind(
                socket.fd(),
                (&address as *const L2Addr).cast(),
                size_of::<L2Addr>() as _,
            )
        })?;
        cvt(unsafe { libc::listen(socket.fd(), 4) })?;
        Ok(socket)
    }

    pub fn queued(&self) -> io::Result<usize> {
        let mut sending: libc::c_int = 0;
        let mut len = size_of::<libc::c_int>() as libc::socklen_t;
        cvt(unsafe {
            libc::getsockopt(
                self.fd(),
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                (&mut sending as *mut libc::c_int).cast(),
                &mut len,
            )
        })?;
        let mut free: libc::c_int = 0;
        cvt(unsafe { libc::ioctl(self.fd(), libc::TIOCOUTQ, &mut free) })?;
        // Linux reports free space for L2CAP's TIOCOUTQ.
        Ok((sending - free).max(0) as usize)
    }

    pub fn keep_active(&self) -> io::Result<()> {
        // Obtain the ACL handle for this connected L2CAP socket only.
        let mut info = [0u8; 6];
        let mut len = info.len() as libc::socklen_t;
        cvt(unsafe { libc::getsockopt(self.fd(), 6, 2, info.as_mut_ptr().cast(), &mut len) })?;
        #[repr(C)]
        struct HciAddress {
            family: u16,
            device: u16,
            channel: u16,
        }
        let hci = HciAddress {
            family: BT as u16,
            device: 0,
            channel: 0,
        };
        let fd = cvt(unsafe {
            libc::socket(
                BT,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                1,
            )
        })?;
        let socket = Self(unsafe { OwnedFd::from_raw_fd(fd) });
        cvt(unsafe {
            libc::bind(
                socket.fd(),
                (&hci as *const HciAddress).cast(),
                size_of::<HciAddress>() as _,
            )
        })?;
        let [lo, hi] = [info[0], info[1]];
        socket.send(&[1, 0x0d, 0x08, 4, lo, hi, 1, 0])?; // Write Link Policy: role switch only
        socket.send(&[1, 0x04, 0x08, 2, lo, hi])?; // Exit Sniff
        Ok(())
    }

    fn fd(&self) -> i32 {
        self.0.as_raw_fd()
    }

    pub fn accept(&self) -> io::Result<Option<(Self, Address)>> {
        let mut address: L2Addr = unsafe { zeroed() };
        let mut len = size_of::<L2Addr>() as libc::socklen_t;
        let fd = match cvt(unsafe {
            libc::accept4(
                self.fd(),
                (&mut address as *mut L2Addr).cast(),
                &mut len,
                libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            )
        }) {
            Ok(fd) => fd,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::ConnectionAborted | io::ErrorKind::Interrupted) => return Ok(None),
            Err(e) => return Err(e),
        };
        address.address.reverse();
        Ok(Some((
            Self(unsafe { OwnedFd::from_raw_fd(fd) }),
            Address(address.address),
        )))
    }

    fn connect(local: Address, remote: Address, psm: u16) -> io::Result<Self> {
        let socket = Self::new()?;
        let bind = sockaddr(0, local);
        cvt(unsafe {
            libc::bind(
                socket.fd(),
                (&bind as *const L2Addr).cast(),
                size_of::<L2Addr>() as _,
            )
        })?;
        let address = sockaddr(psm, remote);
        match cvt(unsafe {
            libc::connect(
                socket.fd(),
                (&address as *const L2Addr).cast(),
                size_of::<L2Addr>() as _,
            )
        }) {
            Ok(_) => {}
            Err(e) if matches!(e.raw_os_error(), Some(libc::EINPROGRESS | libc::EAGAIN)) => {}
            Err(e) => return Err(e),
        }
        Ok(socket)
    }

    fn connected(&self) -> io::Result<bool> {
        let mut poll = libc::pollfd {
            fd: self.fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        if cvt(unsafe { libc::poll(&mut poll, 1, 0) })? == 0 {
            return Ok(false);
        }
        let mut error: libc::c_int = 0;
        let mut len = size_of::<libc::c_int>() as libc::socklen_t;
        cvt(unsafe {
            libc::getsockopt(
                self.fd(),
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                (&mut error as *mut libc::c_int).cast(),
                &mut len,
            )
        })?;
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        if poll.revents & libc::POLLHUP != 0 {
            return Err(io::Error::other("Bluetooth peer disconnected"));
        }
        Ok(true)
    }

    pub fn receive(&self, bytes: &mut [u8]) -> io::Result<Option<usize>> {
        let n = unsafe {
            libc::recv(
                self.fd(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
                libc::MSG_TRUNC,
            )
        };
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Bluetooth peer closed HID",
            ));
        }
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::WouldBlock {
                Ok(None)
            } else {
                Err(e)
            };
        }
        if n as usize > bytes.len() {
            return Err(io::Error::other("oversized HID packet"));
        }
        Ok(Some(n as usize))
    }

    pub fn send(&self, bytes: &[u8]) -> io::Result<bool> {
        let n = unsafe {
            libc::send(
                self.fd(),
                bytes.as_ptr().cast(),
                bytes.len(),
                libc::MSG_NOSIGNAL,
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::WouldBlock {
                Ok(false)
            } else {
                Err(e)
            };
        }
        if n as usize != bytes.len() {
            return Err(io::Error::other("partial HID packet"));
        }
        Ok(true)
    }
}

pub struct Link {
    pub ctrl: Socket,
    pub intr: Socket,
    pub address: Address,
}

type Incoming = Option<(Socket, Address, Instant)>;

pub struct Listener {
    ctrl: Socket,
    intr: Socket,
    pending_ctrl: Incoming,
    pending_intr: Incoming,
}

impl Listener {
    pub fn new(local: Address) -> io::Result<Self> {
        Ok(Self {
            ctrl: Socket::listen(local, CONTROL)?,
            intr: Socket::listen(local, INTERRUPT)?,
            pending_ctrl: None,
            pending_intr: None,
        })
    }

    pub fn accept(
        &mut self,
        now: Instant,
        allowed: impl Fn(Address) -> bool,
    ) -> io::Result<Option<Link>> {
        for (listener, pending) in [
            (&self.ctrl, &mut self.pending_ctrl),
            (&self.intr, &mut self.pending_intr),
        ] {
            if pending
                .as_ref()
                .is_some_and(|(_, _, expires)| now >= *expires)
            {
                *pending = None;
            }
            if let Some((socket, address)) = listener.accept()? {
                if allowed(address) {
                    *pending = Some((socket, address, now + Duration::from_secs(8)));
                }
            }
        }
        if let (Some((_, a, _)), Some((_, b, _))) = (&self.pending_ctrl, &self.pending_intr) {
            if a == b {
                let (ctrl, address, _) = self.pending_ctrl.take().unwrap();
                let (intr, _, _) = self.pending_intr.take().unwrap();
                return Ok(Some(Link {
                    ctrl,
                    intr,
                    address,
                }));
            }
        }
        Ok(None)
    }

    pub fn clear(&mut self) {
        self.pending_ctrl = None;
        self.pending_intr = None;
    }
}

pub struct Outbound {
    local: Address,
    address: Address,
    ctrl: Option<Socket>,
    intr: Option<Socket>,
    expires: Instant,
}

impl Outbound {
    pub fn new(local: Address, address: Address, now: Instant) -> io::Result<Self> {
        Ok(Self {
            local,
            address,
            ctrl: Some(Socket::connect(local, address, CONTROL)?),
            intr: None,
            expires: now + Duration::from_secs(8),
        })
    }

    pub fn poll(&mut self, now: Instant) -> io::Result<Option<Link>> {
        if now >= self.expires {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "HID reconnect timed out",
            ));
        }
        if self.intr.is_none() && self.ctrl.as_ref().unwrap().connected()? {
            self.intr = Some(Socket::connect(self.local, self.address, INTERRUPT)?);
            self.expires = now + Duration::from_secs(8);
        }
        if let Some(intr) = &self.intr {
            if intr.connected()? {
                return Ok(Some(Link {
                    ctrl: self.ctrl.take().unwrap(),
                    intr: self.intr.take().unwrap(),
                    address: self.address,
                }));
            }
        }
        Ok(None)
    }
}

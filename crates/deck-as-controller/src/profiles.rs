//! Deck as Controller 0.6.8 report protocols. See NOTICE and THIRD_PARTY.
mod dualsense;
mod steam;
mod switch;
mod xbox;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Dualsense,
    #[default]
    DualsenseEdge,
    XboxElite,
    SwitchPro,
    SteamController,
}

pub struct Identity {
    pub name: &'static str,
    pub service: &'static str,
    pub provider: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub version: u16,
    pub descriptor: &'static [u8],
}

impl Profile {
    pub fn identity(self) -> Identity {
        let (name, service, provider, vid, pid, version, descriptor) = match self {
            Self::Dualsense | Self::DualsenseEdge => {
                let (name, pid) = if self == Self::Dualsense {
                    ("DualSense Wireless Controller", 0x0ce6)
                } else {
                    ("DualSense Edge Wireless Controller", 0x0df2)
                };
                (
                    name,
                    "Wireless Controller",
                    "Sony Interactive Entertainment",
                    0x054c,
                    pid,
                    0x0100,
                    &include_bytes!("profiles/dualsense.hid")[..],
                )
            }
            Self::XboxElite => (
                "Xbox Elite Wireless Controller",
                "Xbox Wireless Controller",
                "Microsoft",
                0x045e,
                0x0b05,
                0x0503,
                &include_bytes!("profiles/xbox_elite.hid")[..],
            ),
            Self::SwitchPro => (
                "Pro Controller",
                "Wireless Gamepad",
                "Nintendo",
                0x057e,
                0x2009,
                0x0100,
                &include_bytes!("profiles/switch_pro.hid")[..],
            ),
            Self::SteamController => (
                "Steam Controller",
                "Steam Controller",
                "Valve",
                0x28de,
                0x1303,
                0x0100,
                &include_bytes!("profiles/steam_controller.hid")[..],
            ),
        };
        Identity {
            name,
            service,
            provider,
            vid,
            pid,
            version,
            descriptor,
        }
    }

    pub fn usb_descriptor(self) -> Option<&'static [u8]> {
        matches!(self, Self::Dualsense | Self::DualsenseEdge)
            .then_some(include_bytes!("profiles/dualsense.usb.hid"))
    }

    pub fn sdp(self) -> String {
        let id = self.identity();
        let descriptor: String = id.descriptor.iter().map(|b| format!("{b:02x}")).collect();
        include_str!("profiles/sdp.xml")
            .replace("{service}", id.service)
            .replace("{provider}", id.provider)
            .replace("{descriptor}", &descriptor)
    }
}

macro_rules! deck_buttons {
    ($($name:ident = $bit:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default)]
        pub struct Input {
            $(pub $name: bool,)+
            pub sticks: [i16; 4],
            pub pads: [i16; 4],
            pub imu: [i16; 6],
            pub triggers: [u16; 2],
            pub pressure: [u16; 2],
        }

        impl Input {
            pub fn activity_key(&self) -> (u64, [i16; 4], [i16; 4], [u16; 2], [u16; 2]) {
                let buttons = 0 $(| (u64::from(self.$name) << $bit))+;
                (buttons, self.sticks.map(|v| v >> 8), self.pads.map(|v| v >> 6),
                    self.triggers.map(|v| v >> 7), self.pressure.map(|v| v >> 7))
            }

            pub fn latch(&mut self, previous: Self) {
                $(self.$name |= !matches!(stringify!($name), "lpad_touch" | "rpad_touch")
                    && previous.$name;)+
            }

            pub fn decode(raw: &[u8]) -> Option<Self> {
                if raw.len() < 60 || raw[0] != 1 || raw[2] != 9 {
                    return None;
                }
                let buttons = u64::from_le_bytes(raw[8..16].try_into().unwrap());
                Some(Self {
                    $($name: buttons & (1 << $bit) != 0,)+
                    sticks: std::array::from_fn(|i| word(raw, 48 + i * 2) as i16),
                    pads: std::array::from_fn(|i| word(raw, 16 + i * 2) as i16),
                    imu: std::array::from_fn(|i| word(raw, 24 + i * 2) as i16),
                    triggers: std::array::from_fn(|i| word(raw, 44 + i * 2)),
                    pressure: std::array::from_fn(|i| word(raw, 56 + i * 2)),
                })
            }
        }
    };
}

deck_buttons!(
    r2 = 0,
    l2 = 1,
    r1 = 2,
    l1 = 3,
    y = 4,
    b = 5,
    x = 6,
    a = 7,
    up = 8,
    right = 9,
    left = 10,
    down = 11,
    view = 12,
    steam = 13,
    menu = 14,
    l5 = 15,
    r5 = 16,
    lpad_click = 17,
    rpad_click = 18,
    lpad_touch = 19,
    rpad_touch = 20,
    l3 = 22,
    r3 = 26,
    l4 = 41,
    r4 = 42,
    lstick_touch = 46,
    rstick_touch = 47,
    qam = 50,
);

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn put_words<const N: usize>(bytes: &mut [u8], start: usize, words: [u16; N]) {
    for (i, n) in words.iter().enumerate() {
        bytes[start + 2 * i..start + 2 * i + 2].copy_from_slice(&n.to_le_bytes());
    }
}

fn bits<const N: usize>(flags: [bool; N]) -> u32 {
    flags
        .into_iter()
        .enumerate()
        .fold(0, |mask, (bit, flag)| mask | (u32::from(flag) << bit))
}

fn unit(axis: i16) -> f64 {
    (f64::from(axis) / 32767.).max(-1.)
}

fn axes_16(sticks: [i16; 4]) -> [u16; 4] {
    std::array::from_fn(|i| {
        let sign = if i % 2 == 0 { 1. } else { -1. };
        (32768. + sign * unit(sticks[i]) * 32767.).round_ties_even() as u16
    })
}

fn hat(input: &Input) -> Option<u8> {
    match (input.up, input.right, input.down, input.left) {
        (true, false, false, false) => Some(0),
        (true, true, false, false) => Some(1),
        (false, true, false, false) => Some(2),
        (false, true, true, false) => Some(3),
        (false, false, true, false) => Some(4),
        (false, false, true, true) => Some(5),
        (false, false, false, true) => Some(6),
        (true, false, false, true) => Some(7),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

impl Default for Battery {
    fn default() -> Self {
        Self {
            percent: 100,
            charging: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct Rumble {
    pub low: u8,
    pub high: u8,
    pub duration_ms: Option<u32>,
}

#[derive(Clone)]
enum Protocol {
    Dualsense(dualsense::Dualsense),
    Xbox,
    Switch(switch::Switch),
    Steam(steam::Steam),
}

#[derive(Clone)]
pub struct Encoder {
    protocol: Protocol,
}

impl Encoder {
    pub fn new(profile: Profile, bluetooth: bool) -> Self {
        let protocol = match profile {
            Profile::Dualsense | Profile::DualsenseEdge => Protocol::Dualsense(
                dualsense::Dualsense::new(profile == Profile::DualsenseEdge, bluetooth),
            ),
            Profile::XboxElite => Protocol::Xbox,
            Profile::SwitchPro => Protocol::Switch(switch::Switch::default()),
            Profile::SteamController => Protocol::Steam(steam::Steam::default()),
        };
        Self { protocol }
    }

    pub fn encode(
        &mut self,
        input: Option<Input>,
        battery: Battery,
        micros: u64,
        deck_layout: bool,
    ) -> Vec<u8> {
        match &mut self.protocol {
            Protocol::Dualsense(ds) => ds.encode(input, battery, micros),
            Protocol::Xbox => xbox::encode(input.unwrap_or_default()),
            Protocol::Switch(sw) => sw.encode(input.unwrap_or_default(), battery, deck_layout),
            Protocol::Steam(sc) => sc.encode(input, micros),
        }
    }

    pub fn output(&mut self, msg: &[u8], mac: [u8; 6]) {
        match &mut self.protocol {
            Protocol::Dualsense(ds) => ds.output(msg),
            Protocol::Switch(sw) => sw.output(msg, mac),
            _ => {}
        }
    }

    pub fn set_feature(&mut self, report: &[u8]) {
        if let Protocol::Steam(sc) = &mut self.protocol {
            sc.set_feature(report);
        }
    }

    pub fn feature(&self, id: u8, mac: [u8; 6]) -> Option<Vec<u8>> {
        match &self.protocol {
            Protocol::Dualsense(_) => dualsense::feature(id, mac),
            Protocol::Steam(sc) => sc.feature(id, mac),
            _ => None,
        }
    }

    pub fn side_report(&self, battery: Battery) -> Option<Vec<u8>> {
        match self.protocol {
            Protocol::Xbox => Some(xbox::battery(battery)),
            Protocol::Steam(_) => Some(steam::battery(battery)),
            _ => None,
        }
    }

    pub fn rumble(&self, msg: &[u8], usb: bool) -> Option<Rumble> {
        match self.protocol {
            Protocol::Dualsense(_) => dualsense::rumble(msg, usb),
            Protocol::Xbox => xbox::rumble(msg),
            Protocol::Switch(_) => switch::rumble(msg),
            Protocol::Steam(_) => steam::rumble(msg),
        }
    }

    pub fn haptic(&self, msg: &[u8]) -> Option<Vec<u8>> {
        matches!(self.protocol, Protocol::Steam(_))
            .then(|| steam::haptic(msg))
            .flatten()
    }

    pub fn host_disconnect(&self, msg: &[u8]) -> bool {
        matches!(self.protocol, Protocol::Switch(_))
            && msg.starts_with(&[0xa2, 1])
            && msg.get(11..13) == Some(&[6, 0])
    }
}

pub fn pulse(pad: u8, on: u16, off: u16, count: u16) -> Vec<u8> {
    let mut command = vec![0x8f, 8, pad, 0, 0, 0, 0, 0, 0, 0];
    put_words(&mut command, 3, [on, off, count]);
    command
}

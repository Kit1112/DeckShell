use super::{bits, hat, put_words, unit, Battery, Input, Rumble};

#[derive(Clone)]
pub struct Dualsense {
    edge: bool,
    full: bool,
    counter: u8,
    touch_ids: [u8; 2],
    was_touching: [bool; 2],
}

impl Dualsense {
    pub fn new(edge: bool, bluetooth: bool) -> Self {
        Self {
            edge,
            full: !bluetooth,
            counter: 0,
            touch_ids: [0, 1],
            was_touching: [false; 2],
        }
    }

    pub fn output(&mut self, msg: &[u8]) {
        if msg.starts_with(&[0xa2, 0x31])
            || matches!(msg, [header, 5 | 9 | 0x20, ..] if header & 0xf0 == 0x40)
        {
            self.full = true;
        }
    }

    pub fn encode(&mut self, input: Option<Input>, battery: Battery, micros: u64) -> Vec<u8> {
        let mut report = vec![0; 78];
        report[0] = 0x31;
        report[1] = self.counter << 4;
        let st = &mut report[2..65];
        st[..4].fill(128);
        st[6] = self.counter;
        st[7] = 8;
        st[32] = 0x80;
        st[36] = 0x81;
        let status = if battery.charging {
            if battery.percent >= 100 {
                2
            } else {
                1
            }
        } else {
            0
        };
        st[52] = status << 4 | (battery.percent / 10).min(10);
        st[27..31].copy_from_slice(&(micros as u32).wrapping_mul(3).to_le_bytes());
        self.counter = self.counter.wrapping_add(1);

        if let Some(d) = input {
            self.fill(st, d);
        }
        if !self.full {
            return vec![
                1,
                st[0],
                st[1],
                st[2],
                st[3],
                st[7],
                st[8],
                st[9] & 3 | self.counter << 2,
                st[4],
                st[5],
            ];
        }
        crc(0xa1, &mut report);
        report
    }

    fn fill(&mut self, st: &mut [u8], d: Input) {
        for (i, axis) in d.sticks.into_iter().enumerate() {
            let sign = if i % 2 == 0 { 1. } else { -1. };
            st[i] = (128. + sign * unit(axis) * 127.5).round_ties_even() as u8;
        }
        [st[4], st[5]] = d.triggers.map(|t| (t >> 7).min(255) as u8);
        st[7] = hat(&d).unwrap_or(8) | (bits([d.x, d.a, d.b, d.y]) << 4) as u8;
        st[8] = bits([
            d.l1,
            d.r1,
            d.l2 || st[4] > 30,
            d.r2 || st[5] > 30,
            d.view,
            d.menu,
            d.l3,
            d.r3,
        ]) as u8;
        st[9] = bits([d.steam, d.lpad_click || d.rpad_click]) as u8;
        if self.edge {
            st[9] |= (bits([d.l4, d.r4, d.l5, d.r5]) << 4) as u8;
        }

        let [ax, ay, az, gx, gy, gz] = d.imu;
        put_words(
            st,
            15,
            [
                gx,
                gz,
                gy.saturating_neg(),
                ax.div_euclid(2),
                az.div_euclid(2),
                (-i32::from(ay)).div_euclid(2) as i16,
            ]
            .map(|v| v as u16),
        );
        for (i, touching) in [d.lpad_touch, d.rpad_touch].into_iter().enumerate() {
            if touching && !self.was_touching[i] {
                self.touch_ids[i] = (self.touch_ids[i] + 2) & 0x7f;
            }
            self.was_touching[i] = touching;
            let tx = ((i32::from(d.pads[2 * i]) + 32768) * 960 / 65536) as u16 + 960 * i as u16;
            let ty = ((32767 - i32::from(d.pads[2 * i + 1])) * 1080 / 65536) as u16;
            let id = self.touch_ids[i];
            let point = if touching {
                [
                    id,
                    tx as u8,
                    (tx >> 8) as u8 | (ty << 4) as u8,
                    (ty >> 4) as u8,
                ]
            } else {
                [id | 0x80, 0, 0, 0]
            };
            st[32 + i * 4..36 + i * 4].copy_from_slice(&point);
        }
    }
}

fn crc(seed: u8, report: &mut [u8]) {
    let len = report.len() - 4;
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&[seed]);
    hasher.update(&report[..len]);
    report[len..].copy_from_slice(&hasher.finalize().to_le_bytes());
}

pub(super) fn feature(id: u8, mut mac: [u8; 6]) -> Option<Vec<u8>> {
    let mut report = vec![
        0;
        match id {
            5 => 41,
            9 => 20,
            0x20 => 64,
            _ => return None,
        }
    ];
    report[0] = id;
    match id {
        5 => put_words(
            &mut report,
            7,
            [
                8847i16, -8847, 8847, -8847, 8847, -8847, 540, 540, 8192, -8192, 8192, -8192, 8192,
                -8192,
            ]
            .map(|v| v as u16),
        ),
        9 => {
            mac.reverse();
            report[1..7].copy_from_slice(&mac);
        }
        0x20 => {
            report[1..20].copy_from_slice(b"Jun 19 202314:47:34");
            report[24..32].copy_from_slice(&[3, 0, 4, 0, 3, 6, 1, 1]);
            report[44..46].copy_from_slice(&[0x30, 6]);
        }
        _ => unreachable!(),
    }
    crc(0xa3, &mut report);
    Some(report)
}

pub(super) fn rumble(msg: &[u8], usb: bool) -> Option<Rumble> {
    let (common, sdl2) = match msg {
        [2, common @ ..] if usb => (common, false),
        [0xa2, 0x31, seq, rest @ ..] if !usb => {
            let sdl2 = seq & 0x0f != 0;
            (if sdl2 { rest } else { rest.get(1..)? }, sdl2)
        }
        _ => return None,
    };
    match common {
        [flags, _, high, low, ..] if flags & 3 != 0 => Some(Rumble {
            low: *low,
            high: *high,
            duration_ms: None,
        }),
        [_, _, _, _, ..] if sdl2 => Some(Rumble {
            low: 0,
            high: 0,
            duration_ms: None,
        }),
        _ => None,
    }
}

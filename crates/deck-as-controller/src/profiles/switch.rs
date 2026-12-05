use std::collections::VecDeque;
use std::sync::LazyLock;

use super::{axes_16, bits, hat, put_words, unit, Battery, Input, Rumble};

#[derive(Clone, Default)]
pub(super) struct Switch {
    timer: u8,
    full: bool,
    replies: VecDeque<(u8, u8, Vec<u8>)>,
}

fn pack12(x: u16, y: u16) -> [u8; 3] {
    [x as u8, (x >> 8) as u8 | (y << 4) as u8, (y >> 4) as u8]
}

fn stick(x: i16, y: i16) -> [u8; 3] {
    let axis = |v| (2048. + unit(v) * 1792.).round_ties_even() as u16;
    pack12(axis(x), axis(y))
}

static SPI: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut f = vec![255; 65536];
    f[0x6012] = 3;
    f[0x601b] = 1;
    put_words(
        &mut f,
        0x6020,
        [0, 0, 0, 16384, 16384, 16384, 0, 0, 0, 13371, 13371, 13371],
    );
    for (i, v) in [1792, 2048, 1792, 2048, 1792, 1792].into_iter().enumerate() {
        let pos = 0x603d + 3 * i;
        f[pos..pos + 3].copy_from_slice(&pack12(v, v));
    }
    f[0x6050..0x605c].copy_from_slice(&[50, 50, 50, 255, 255, 255, 50, 50, 50, 50, 50, 50]);
    f[0x6080..0x6086].copy_from_slice(&[0x50, 0xfd, 0, 0, 0xc6, 0x0f]);
    let params = [
        0x0f, 0x30, 0x61, 0x96, 0x30, 0xf3, 0xd4, 0x14, 0x54, 0x41, 0x15, 0x54, 0xc7, 0x79, 0x9c,
        0x33, 0x36, 0x63,
    ];
    f[0x6086..0x6098].copy_from_slice(&params);
    f[0x6098..0x60aa].copy_from_slice(&params);
    f
});

impl Switch {
    pub fn output(&mut self, msg: &[u8], mac: [u8; 6]) {
        if !msg.starts_with(&[0xa2, 1]) || msg.len() < 12 || self.replies.len() >= 16 {
            return;
        }
        let sub = msg[11];
        let args = &msg[12..];
        let (ack, data) = match (sub, args) {
            (2, _) => (0x82, [&[4, 0x33, 3, 2][..], &mac, &[1, 1]].concat()),
            (0x10, [a, b, c, d, size, ..]) => {
                let address = u32::from_le_bytes([*a, *b, *c, *d]) as usize;
                let size = usize::from(*size).min(29);
                let mut data = args[..5].to_vec();
                data.resize(5 + size, 255);
                if let Some(spi) = SPI.get(address..address.saturating_add(size)) {
                    data[5..].copy_from_slice(spi);
                }
                (0x90, data)
            }
            (3, [mode, ..]) => {
                self.full = *mode != 0x3f;
                (0x80, vec![])
            }
            (4, _) => (0x83, vec![]),
            _ => (0x80, vec![]),
        };
        self.replies.push_back((ack, sub, data));
    }

    pub fn encode(&mut self, mut d: Input, battery: Battery, deck_layout: bool) -> Vec<u8> {
        if deck_layout {
            std::mem::swap(&mut d.a, &mut d.b);
            std::mem::swap(&mut d.x, &mut d.y);
        }
        self.timer = self.timer.wrapping_add(1);
        let reply = self.replies.pop_front();
        let zl = d.l2 || d.triggers[0] > 30 << 7;
        let zr = d.r2 || d.triggers[1] > 30 << 7;
        if reply.is_none() && !self.full {
            let mut r = vec![0; 12];
            r[0] = 0x3f;
            put_words(
                &mut r,
                1,
                [bits([
                    d.a, d.b, d.x, d.y, d.l1, d.r1, zl, zr, d.view, d.menu, d.l3, d.r3, d.steam,
                    d.l4,
                ]) as u16],
            );
            r[3] = hat(&d).unwrap_or(8);
            put_words(&mut r, 4, axes_16(d.sticks));
            return r;
        }

        let mut r = vec![0; 49];
        r[0] = 0x30;
        r[1] = self.timer;
        let level = [10, 25, 50, 75]
            .into_iter()
            .filter(|&p| battery.percent > p)
            .count() as u8
            * 2;
        r[2] = (level | u8::from(battery.charging)) << 4;
        r[3] = bits([d.x, d.y, d.a, d.b, false, false, d.r1, zr]) as u8;
        r[4] = bits([d.view, d.menu, d.r3, d.l3, d.steam, d.l4]) as u8;
        r[5] = bits([d.down, d.up, d.right, d.left, false, false, d.l1, zl]) as u8;
        r[6..9].copy_from_slice(&stick(d.sticks[0], d.sticks[1]));
        r[9..12].copy_from_slice(&stick(d.sticks[2], d.sticks[3]));
        r[12] = 0x80;
        if let Some((ack, sub, data)) = reply {
            r[0] = 0x21;
            r[13] = ack;
            r[14] = sub;
            r[15..15 + data.len()].copy_from_slice(&data);
        }
        r
    }
}

pub(super) fn rumble(msg: &[u8]) -> Option<Rumble> {
    if !matches!(msg, [0xa2, 1 | 0x10, _, _, _, _, _, _, _, _, _, ..]) {
        return None;
    }
    let low = |i: usize| {
        (u16::from(msg[i + 3].saturating_sub(0x40)) << 1)
            | if msg[i + 3] >= 0x40 {
                u16::from(msg[i + 2] >> 7)
            } else {
                0
            }
    };
    let high = |i: usize| u16::from(msg[i + 1] >> 1);
    let scale = |v: u16| (v.min(100) * 255 / 100) as u8;
    Some(Rumble {
        low: scale(low(3).max(low(7))),
        high: scale(high(3).max(high(7))),
        duration_ms: None,
    })
}

use super::{axes_16, bits, hat, put_words, Battery, Input, Rumble};

pub(super) fn encode(d: Input) -> Vec<u8> {
    let mut r = vec![0; 20];
    r[0] = 1;
    put_words(&mut r, 1, axes_16(d.sticks));
    put_words(&mut r, 9, d.triggers.map(|t| t >> 5));
    r[13] = hat(&d).map_or(0, |h| h + 1);
    r[14] = bits([d.a, d.b, false, d.x, d.y, false, d.l1, d.r1]) as u8;
    r[15] = (bits([d.view, d.menu, d.steam, d.l3, d.r3]) << 2) as u8;
    r[19] = bits([d.r4, d.r5, d.l4, d.l5]) as u8;
    r
}

pub(super) fn battery(b: Battery) -> Vec<u8> {
    let level = [10, 40, 70].into_iter().filter(|&p| b.percent > p).count() as u8;
    vec![4, if b.charging { level } else { level | 4 }]
}

pub(super) fn rumble(msg: &[u8]) -> Option<Rumble> {
    let [0xa2, 3, enable, _, _, low, high, duration, _, repeat, ..] = msg else {
        return None;
    };
    let scale = |mag: u8| (u16::from(mag) * 255 / 100).min(255) as u8;
    Some(Rumble {
        low: if enable & 2 != 0 { scale(*low) } else { 0 },
        high: if enable & 1 != 0 { scale(*high) } else { 0 },
        duration_ms: Some(u32::from(*duration) * 10 * (u32::from(*repeat) + 1)),
    })
}

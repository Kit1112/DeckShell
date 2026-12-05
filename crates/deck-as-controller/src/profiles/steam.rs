use std::collections::HashMap;

use super::{bits, pulse, put_words, word, Battery, Input, Rumble};

#[derive(Clone, Default)]
pub(super) struct Steam {
    counter: u8,
    command: Vec<u8>,
    settings: HashMap<u8, u16>,
}

impl Steam {
    pub fn encode(&mut self, input: Option<Input>, micros: u64) -> Vec<u8> {
        let mut r = vec![0; 46];
        r[0] = 0x45;
        r[1] = self.counter;
        self.counter = self.counter.wrapping_add(1);
        r[30..34].copy_from_slice(&(micros as u32).to_le_bytes());
        if let Some(d) = input {
            let buttons = bits([
                d.a,
                d.b,
                d.x,
                d.y,
                d.qam,
                d.r3,
                d.menu,
                d.r4,
                d.r5,
                d.r1,
                d.down,
                d.right,
                d.left,
                d.up,
                d.view,
                d.l3,
                d.steam,
                d.l4,
                d.l5,
                d.l1,
                d.rstick_touch,
                d.rpad_touch,
                d.rpad_click,
                d.r2,
                d.lstick_touch,
                d.lpad_touch,
                d.lpad_click,
                d.l2,
            ]);
            r[2..6].copy_from_slice(&buttons.to_le_bytes());
            put_words(&mut r, 6, d.triggers.map(|v| v.min(32767)));
            put_words(&mut r, 10, d.sticks.map(|v| v.max(-32767) as u16));
            let [lx, ly, rx, ry] = d.pads.map(|v| v as u16);
            put_words(&mut r, 18, [lx, ly, d.pressure[0], rx, ry, d.pressure[1]]);
            put_words(&mut r, 34, d.imu.map(|v| v as u16));
        }
        r
    }

    pub fn set_feature(&mut self, report: &[u8]) {
        if let [1, command, len, data @ ..] = report {
            let data = &data[..data.len().min(61)];
            self.command = [&[*command, *len][..], data].concat();
            if *command == 0x87 {
                for chunk in data[..data.len().min(usize::from(*len))].chunks_exact(3) {
                    self.settings.insert(chunk[0], word(chunk, 1));
                }
            }
        }
    }

    pub fn feature(&self, id: u8, mac: [u8; 6]) -> Option<Vec<u8>> {
        if id != 1 {
            return None;
        }
        let (cmd, args) = if let [cmd, len, args @ ..] = self.command.as_slice() {
            (*cmd, &args[..args.len().min(usize::from(*len))])
        } else {
            (0, &[][..])
        };
        let mut r = vec![0; 64];
        r[0] = 1;
        r[1] = cmd;
        let mut reply = Vec::new();
        match cmd {
            0x83 => {
                for (tag, value) in [
                    (1, 0x1302u32),
                    (2, 0),
                    (10, 0x68d2f92e),
                    (4, 0x7fffffff),
                    (9, 72),
                ] {
                    reply.push(tag);
                    reply.extend(value.to_le_bytes());
                }
            }
            0xae if !args.is_empty() => {
                let n = mac.into_iter().fold(0u64, |v, b| (v << 8) | u64::from(b));
                reply.push(args[0]);
                reply.extend(format!("FXDK{:08}", n % 100_000_000).bytes());
                reply.resize(21, 0);
            }
            0x89 => {
                for key in args.iter().step_by(3).take(20) {
                    reply.push(*key);
                    reply.extend(self.settings.get(key).unwrap_or(&0).to_le_bytes());
                }
            }
            _ => {
                r[1..1 + self.command.len()].copy_from_slice(&self.command);
                return Some(r);
            }
        }
        r[2] = reply.len() as u8;
        r[3..3 + reply.len()].copy_from_slice(&reply);
        Some(r)
    }
}

pub(super) fn battery(b: Battery) -> Vec<u8> {
    let mut r = vec![0; 15];
    r[0] = 0x43;
    r[1] = if !b.charging {
        1
    } else if b.percent >= 100 {
        4
    } else {
        2
    };
    r[2] = b.percent.min(100);
    r
}

pub(super) fn rumble(msg: &[u8]) -> Option<Rumble> {
    let (left, right) = match msg {
        [0xa2, 0x80, _, _, _, _, _, _, _, _, ..] => (word(msg, 5), word(msg, 8)),
        [0xa3, 1, 0xeb, _, _, _, _, _, _, _, _, ..] => (word(msg, 7), word(msg, 9)),
        _ => return None,
    };
    Some(Rumble {
        low: (left >> 8) as u8,
        high: (right >> 8) as u8,
        duration_ms: Some(500),
    })
}

pub(super) fn haptic(msg: &[u8]) -> Option<Vec<u8>> {
    if matches!(msg, [0xa3, 1, 0x8f, _, _, _, _, _, _, _, _, ..]) {
        return Some(pulse(
            msg[4].min(2),
            word(msg, 5),
            word(msg, 7),
            word(msg, 9),
        ));
    }
    let [0xa2, report, side, arg1, arg2, ..] = msg else {
        return None;
    };
    let pad = [0, 1, 2, 0, 1, 2]
        .get(usize::from(*side))
        .copied()
        .unwrap_or(2);
    let mut cmd = vec![0; 21];
    cmd[0] = 0xea;
    cmd[1] = 13;
    cmd[2] = pad;
    match report {
        0x81 if msg.len() >= 9 => {
            let pad = [0, 1, 2, 1, 0, 2]
                .get(usize::from(*side))
                .copied()
                .unwrap_or(2);
            return Some(pulse(pad, word(msg, 3), word(msg, 5), word(msg, 7)));
        }
        0x82 => {
            cmd[3] = (*arg1).min(2);
            cmd[4] = match *arg2 as i8 {
                ..=-8 => 1,
                -7..=-5 => 2,
                -4..=0 => 3,
                _ => 4,
            };
        }
        0x83 if msg.len() >= 11 => {
            cmd[3] = 3;
            cmd[5] = (*arg1 as i8).clamp(-24, 6) as u8;
            put_words(
                &mut cmd,
                6,
                [word(msg, 4), word(msg, 6).min(32767), 0, word(msg, 8)],
            );
            cmd[14] = msg[10];
        }
        0x84 if msg.len() >= 10 => {
            cmd[3] = 7;
            cmd[5] = (*arg1 as i8).clamp(-24, 6) as u8;
            put_words(&mut cmd, 8, [word(msg, 4).min(32767)]);
            put_words(&mut cmd, 17, [word(msg, 6), word(msg, 8)]);
        }
        0x85 => {
            cmd[3] = 6;
            cmd[5] = (*arg2 as i8).clamp(-24, 6) as u8;
            cmd[16] = *arg1;
        }
        _ => return None,
    }
    if cmd[16..].iter().any(|&b| b != 0) {
        cmd[1] = 19;
    }
    cmd.truncate(usize::from(cmd[1]) + 2);
    Some(cmd)
}

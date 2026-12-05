use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use deck_as_controller::ipc::Options;
use deck_as_controller::profiles::{self, Battery, Encoder, Input, Profile, Rumble};

use super::{deck, hid, usb, Result};

const STOP_MOTORS: Rumble = Rumble {
    low: 0,
    high: 0,
    duration_ms: None,
};
const MOTOR_INTERVAL: Duration = Duration::from_millis(50);

pub enum Peer {
    Bluetooth(hid::Link),
    Usb,
}

pub enum Action {
    Continue,
    Stop,
    Disconnect,
    Unpair,
}

pub struct Session {
    pub peer: Peer,
    deck: deck::Deck,
    inhibitor: Option<deck::Awake>,
    encoder: Encoder,
    started: Instant,
    sent: Instant,
    next_battery: Instant,
    next_config: Instant,
    battery: Battery,
    profile: Profile,
    pads: [bool; 2],
    qam: Qam,
    wanted: Rumble,
    rumble_until: Option<Instant>,
    applied: (u8, u8),
    motor_ready: Instant,
    control_reply: Option<Vec<u8>>,
    report_cost: usize,
    report_len: usize,
    input: Option<Input>,
    latched: Option<Input>,
    urgent: bool,
}

#[derive(Default)]
struct Qam(Option<(Instant, bool)>);

impl Qam {
    fn update(&mut self, now: Instant, input: &mut Input, send_to_host: bool) -> (bool, bool) {
        if input.qam {
            let (start, local) = *self.0.get_or_insert((now, !send_to_host || input.steam));
            input.qam = !local;
            (false, now.duration_since(start) >= Duration::from_secs(2))
        } else {
            let tap = self.0.take().is_some_and(|(start, local)| {
                local && now.duration_since(start) <= Duration::from_millis(600)
            });
            (tap, false)
        }
    }

    fn held(&self, now: Instant) -> bool {
        self.0
            .is_some_and(|(start, _)| now.duration_since(start) >= Duration::from_secs(2))
    }
}

impl Session {
    pub fn new(peer: Peer, profile: Profile, options: Options) -> Result<Self> {
        let deck = deck::Deck::grab()?;
        let inhibitor = options.keep_awake.then(deck::inhibit).transpose()?;
        if options.screen_off {
            deck::screen_off()?;
        }
        let now = Instant::now();
        let encoder = Encoder::new(profile, matches!(peer, Peer::Bluetooth(_)));
        Ok(Self {
            peer,
            deck,
            inhibitor,
            encoder,
            started: now,
            sent: now,
            next_battery: now,
            next_config: now + Duration::from_secs(5),
            battery: deck::battery(),
            profile,
            pads: [false; 2],
            qam: Qam::default(),
            wanted: STOP_MOTORS,
            rumble_until: None,
            applied: (0, 0),
            motor_ready: now,
            control_reply: None,
            report_cost: 0,
            report_len: 0,
            input: None,
            latched: None,
            urgent: false,
        })
    }

    pub fn keep_awake(&mut self, enabled: bool) -> Result<()> {
        if enabled && self.inhibitor.is_none() {
            self.inhibitor = Some(deck::inhibit()?);
        }
        if !enabled {
            self.inhibitor = None;
        }
        Ok(())
    }

    pub fn new_screen(value: bool) -> Result<()> {
        if value {
            deck::screen_off()?;
        } else {
            deck::restore_screen()?;
        }
        Ok(())
    }

    fn output(&mut self, msg: &[u8], mac: [u8; 6], usb: bool, now: Instant) -> Result<Action> {
        if self.encoder.host_disconnect(msg) && !usb {
            return Ok(Action::Disconnect);
        }
        if !usb {
            self.encoder.output(msg, mac);
            if let Some(haptic) = self.encoder.haptic(msg) {
                self.deck.feature(&haptic)?;
            }
        }
        if let Some(wanted) = self.encoder.rumble(msg, usb) {
            self.rumble_until = wanted
                .duration_ms
                .filter(|&ms| ms != 0)
                .map(|ms| now + Duration::from_millis(u64::from(ms)));
            self.wanted = wanted;
        }
        Ok(Action::Continue)
    }

    fn host_io(
        &mut self,
        gadget: Option<&usb::Gadget>,
        mac: [u8; 6],
        now: Instant,
    ) -> Result<Action> {
        let mut bytes = [0; 512];
        match &self.peer {
            Peer::Bluetooth(link) => {
                if let Some(reply) = &self.control_reply {
                    if link.ctrl.send(reply)? {
                        self.control_reply = None;
                    }
                }
                if self.control_reply.is_none() {
                    if let Some(n) = link.ctrl.receive(&mut bytes)? {
                        let request = &mut bytes[..n];
                        let reply = match request[0] {
                            0x43 => {
                                self.encoder.output(request, mac);
                                request
                                    .get(1)
                                    .and_then(|id| self.encoder.feature(*id, mac))
                                    .map_or_else(|| vec![2], |data| [&[0xa3][..], &data].concat())
                            }
                            0x52 | 0x53 => {
                                let feature = request[0] == 0x53;
                                if feature {
                                    self.encoder.set_feature(&request[1..]);
                                }
                                request[0] = if feature { 0xa3 } else { 0xa2 };
                                let action = self.output(request, mac, false, now)?;
                                if !matches!(action, Action::Continue) {
                                    return Ok(action);
                                }
                                vec![0]
                            }
                            0x60 => vec![0xa0, 1],
                            0x71 => vec![0],
                            0x15 => return Ok(Action::Unpair),
                            _ => vec![3],
                        };
                        self.control_reply = Some(reply);
                    }
                }
                if let Peer::Bluetooth(link) = &self.peer {
                    if let Some(n) = link.intr.receive(&mut bytes)? {
                        return self.output(&bytes[..n], mac, false, now);
                    }
                }
            }
            Peer::Usb => {
                let Some(gadget) = gadget else {
                    return Err("USB gadget disappeared".into());
                };
                match (&gadget.file).read(&mut bytes) {
                    Ok(n) if n != 0 => return self.output(&bytes[..n], mac, true, now),
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok(Action::Continue)
    }

    pub fn tick(
        &mut self,
        gadget: Option<&usb::Gadget>,
        options: Options,
        mac: [u8; 6],
        now: Instant,
    ) -> Result<Action> {
        let action = match self.host_io(gadget, mac, now) {
            Err(error)
                if matches!(self.peer, Peer::Bluetooth(_))
                    && error
                        .downcast_ref::<io::Error>()
                        .is_some_and(|e| e.kind() == io::ErrorKind::UnexpectedEof) =>
            {
                Action::Disconnect
            }
            result => result?,
        };
        if !matches!(action, Action::Continue) {
            return Ok(action);
        }
        if now >= self.next_config {
            self.deck.configure()?;
            self.next_config = now + Duration::from_secs(5);
        }
        if let Some(mut input) = self.deck.input()? {
            let (tap, stop) = self.qam.update(
                now,
                &mut input,
                options.qam_to_host && self.profile == Profile::SteamController,
            );
            if stop {
                return Ok(Action::Stop);
            }
            if tap {
                Self::new_screen(!deck::screen_is_off())?;
            }
            let pads = [input.lpad_click, input.rpad_click];
            if options.pad_haptics && self.profile != Profile::SteamController {
                for (i, pressed) in pads.into_iter().enumerate() {
                    if pressed && !self.pads[i] {
                        self.deck
                            .feature(&profiles::pulse(1 - i as u8, 1200, 0, 1))?;
                    }
                }
            }
            self.pads = pads;
            self.urgent |= self
                .input
                .is_none_or(|last| last.activity_key() != input.activity_key());
            self.input = Some(input);
            if let Some(previous) = self.latched {
                input.latch(previous);
            }
            self.latched = Some(input);
        }
        if self.qam.held(now) {
            return Ok(Action::Stop);
        }
        if self.rumble_until.is_some_and(|expires| now >= expires) {
            self.wanted = STOP_MOTORS;
            self.rumble_until = None;
        }
        let levels = (self.wanted.low, self.wanted.high);
        if levels != self.applied && now >= self.motor_ready {
            self.deck.rumble(&self.wanted)?;
            self.applied = levels;
            self.motor_ready = now + MOTOR_INTERVAL;
        }

        if now >= self.next_battery {
            self.battery = deck::battery();
            self.next_battery = now + Duration::from_secs(10);
            if let Peer::Bluetooth(link) = &self.peer {
                if let Some(report) = self.encoder.side_report(self.battery) {
                    let _ = link.intr.send(&[&[0xa1][..], report.as_slice()].concat())?;
                }
            }
        }
        let interval = if self.profile == Profile::SwitchPro {
            15
        } else {
            12
        };
        if self.urgent || now.duration_since(self.sent) >= Duration::from_millis(interval) {
            // Commit encoder state only after the report is accepted by the transport.
            let mut candidate = self.encoder.clone();
            let report = candidate.encode(
                self.latched.or(self.input),
                self.battery,
                now.duration_since(self.started).as_micros() as u64,
                options.switch_deck_layout,
            );
            let sent = match &self.peer {
                Peer::Bluetooth(link) => {
                    let queued = link.intr.queued()?;
                    if self.report_len == report.len()
                        && self.report_cost != 0
                        && queued >= 2 * self.report_cost
                    {
                        return Ok(Action::Continue);
                    }
                    if !link.intr.send(&[&[0xa1][..], report.as_slice()].concat())? {
                        return Ok(Action::Continue);
                    }
                    if self.report_cost == 0 || self.report_len != report.len() {
                        self.report_cost = link.intr.queued()?.saturating_sub(queued);
                        self.report_len = report.len();
                    }
                    true
                }
                Peer::Usb => {
                    let gadget = gadget.ok_or("USB gadget disappeared")?;
                    let data = [&[1][..], &report[2..65]].concat();
                    match (&gadget.file).write(&data) {
                        Ok(64) => true,
                        Ok(_) => return Err("short f_hid write".into()),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => false,
                        Err(e) => return Err(e.into()),
                    }
                }
            };
            if sent {
                self.sent = now;
                self.encoder = candidate;
                self.urgent = self
                    .latched
                    .zip(self.input)
                    .is_some_and(|(sent, latest)| sent.activity_key() != latest.activity_key());
                self.latched = None;
            }
        }
        Ok(Action::Continue)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Err(e) = deck::restore_screen() {
            eprintln!("screen recovery: {e}");
        }
    }
}

#[test]
fn qam_tap_chord_and_hold() {
    let now = Instant::now();
    let mut qam = Qam::default();
    let mut state = Input {
        qam: true,
        ..Default::default()
    };
    assert_eq!(qam.update(now, &mut state, true), (false, false));
    assert!(state.qam);
    state.qam = false;
    assert_eq!(
        qam.update(now + Duration::from_millis(350), &mut state, true),
        (false, false)
    );
    state.qam = true;
    state.steam = true;
    assert_eq!(qam.update(now, &mut state, true), (false, false));
    assert!(!state.qam);
    assert_eq!(
        qam.update(now + Duration::from_millis(350), &mut state, true),
        (true, false)
    );
    state.qam = true;
    state.steam = false;
    qam.update(now, &mut state, true);
    assert!(qam.held(now + Duration::from_secs(2)));
}

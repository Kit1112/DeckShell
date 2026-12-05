use deck_as_controller::profiles::{Battery, Encoder, Input, Profile, Rumble};
use serde::Deserialize;

#[derive(Deserialize)]
struct Trace {
    profile: Profile,
    steps: Vec<Step>,
    features: Vec<Feature>,
    side: Vec<String>,
    outputs: Vec<Output>,
}

#[derive(Deserialize)]
struct Step {
    raw: Option<String>,
    command: Option<String>,
    deck_layout: bool,
    report: String,
    usb: Option<String>,
}

#[derive(Deserialize)]
struct Feature {
    id: u8,
    command: Option<String>,
    report: String,
}

#[derive(Deserialize)]
struct Output {
    message: String,
    usb: bool,
    rumble: Option<Rumble>,
    haptic: Option<String>,
    disconnect: bool,
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn python_0_6_8_profile_traces() {
    let traces: Vec<Trace> = serde_json::from_str(include_str!("fixtures/reports.json")).unwrap();
    let mac = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc];
    let battery = Battery {
        percent: 79,
        charging: true,
    };
    for trace in traces {
        let mut enc = Encoder::new(trace.profile, true);
        let mut wired = Encoder::new(trace.profile, false);
        for (i, step) in trace.steps.iter().enumerate() {
            if let Some(command) = &step.command {
                enc.output(&hex(command), mac);
            }
            let state = step.raw.as_ref().map(|s| Input::decode(&hex(s)).unwrap());
            let actual = enc.encode(state, battery, 123_250_000, step.deck_layout);
            assert_eq!(actual, hex(&step.report), "{:?} step {i}", trace.profile);
            if trace.profile.usb_descriptor().is_some() {
                let wired_report = wired.encode(state, battery, 123_250_000, false);
                if let Some(expected) = &step.usb {
                    assert_eq!([&[1][..], &wired_report[2..65]].concat(), hex(expected));
                }
            }
        }
        for feature in trace.features {
            if let Some(command) = feature.command {
                enc.set_feature(&hex(&command));
            }
            assert_eq!(enc.feature(feature.id, mac).unwrap(), hex(&feature.report));
        }
        for output in trace.outputs {
            let msg = hex(&output.message);
            assert_eq!(
                enc.rumble(&msg, output.usb),
                output.rumble,
                "rumble {:?}, {}",
                trace.profile,
                output.message
            );
            assert_eq!(
                enc.haptic(&msg),
                output.haptic.as_deref().map(hex),
                "haptics {:?}, {}",
                trace.profile,
                output.message
            );
            assert_eq!(enc.host_disconnect(&msg), output.disconnect);
        }
        let side: Vec<_> = enc.side_report(battery).into_iter().collect();
        assert_eq!(side, trace.side.iter().map(|s| hex(s)).collect::<Vec<_>>());
    }
}

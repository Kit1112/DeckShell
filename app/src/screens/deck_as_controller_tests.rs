use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use i_slint_backend_testing::{mock_elapsed_time, TestingBackend, TestingBackendOptions};
use i_slint_core::{input::TouchPhase, lengths::LogicalPoint};
use slint::platform::{InternalEvent, WindowEvent};

use super::*;
use crate::{input::Action, SettingsState, Shell, SteamMenuState};

fn fixture() -> (AppWindow, App) {
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: true,
        ..Default::default()
    })))
    .unwrap();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::PhysicalSize::new(1280, 800));
    wire(&ui);
    ui.set_dry_run(true);
    ui.set_dry_run_label("DECKSHELL_DRYRUN=1".into());
    ui.global::<Shell>().set_page(4);
    let source = Arc::new(crate::data::DataSource::new());
    let loader = crate::loader::Loader::start(source.clone(), 0);
    let mut app = App::new(ui.as_weak(), source, Arc::default(), loader);
    super::super::settings::init_strings(&ui);
    app.build_settings_rail();
    app.router.replace(Route::Settings(PAGE.into()));
    app.se.focus = app
        .se
        .pages
        .iter()
        .position(|page| page.id == PAGE)
        .unwrap();
    app.se.cursor = app.se.focus;
    (ui, app)
}

fn row(app: &App, token: &str) -> usize {
    app.se.rows.iter().position(|row| row.tok == token).unwrap()
}

fn capture(ui: &AppWindow, name: &str) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    let _ = ui.window().take_snapshot().unwrap();
    mock_elapsed_time(Duration::from_secs(1));
    slint::platform::update_timers_and_animations();
    let snapshot = ui.window().take_snapshot().unwrap();
    assert_eq!((snapshot.width(), snapshot.height()), (1280, 800));
    if let Some(dir) = std::env::var_os("DECKSHELL_CONTROLLER_SHOTS") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        image::save_buffer(
            dir.join(format!("{}-{name}.png", i18n::current().code())),
            snapshot.as_bytes(),
            snapshot.width(),
            snapshot.height(),
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    snapshot
}

#[test]
fn settings_navigation_and_touch_exit() {
    assert!(crate::actions::dryrun());
    let (ui, mut app) = fixture();
    app.se.deck_controller.service = Service::Missing;
    app.controller_render();
    assert!(app.se.rows.iter().any(|row| row.desc.contains(INSTALL)));
    assert!(!app.se.rows[row(&app, "use")].f);
    capture(&ui, "service-missing");

    assert!(app.controller_reply(
        Ok(Reply::State {
            status: Status::default()
        }),
        false
    ));
    assert!(app.se.deck_controller.service == Service::Outdated);
    assert!(!app.se.rows[row(&app, "use")].f);
    app.se.deck_controller.service = Service::Ready;
    app.se.deck_controller.status.decky_conflict = Some(false);
    app.se.deck_controller.status.usb_mode.configured = Some(false);
    app.se.deck_controller.status.usb_mode.bios = "F7G0114".into();
    app.controller_render();
    app.handle_settings(Action::Right);
    assert_eq!(app.se.cf, Some(row(&app, "use")));
    app.handle_settings(Action::Down);
    assert_eq!(app.se.cf, Some(row(&app, "transport")));
    app.handle_settings(Action::A);
    assert!(app.se.recording_menu.is_some());
    app.handle_settings(Action::Down);
    app.handle_settings(Action::A);
    assert_eq!(app.se.deck_controller.selected().transport, Transport::Usb);
    assert!(!app.se.rows[row(&app, "use")].f);
    app.handle_settings(Action::Down);
    assert_eq!(app.se.cf, Some(row(&app, "usb-on")));
    app.handle_settings(Action::A);
    assert_eq!(app.sm.confirm, Some(MenuAct::ControllerUsbMode(true)));
    assert_eq!(ui.global::<SteamMenuState>().get_confirm_focus(), 1);
    assert!(!app.se.deck_controller.busy);
    capture(&ui, "usb-confirm");
    app.handle_side(Action::A, false);
    assert_eq!(app.sm.confirm, None);
    assert!(!app.se.deck_controller.busy);

    app.se.deck_controller.status.usb_mode.configured = Some(true);
    app.controller_render();
    assert!(app.se.rows[row(&app, "usb-restart")].f);
    app.se.deck_controller.status.decky_conflict = Some(true);
    app.controller_render();
    assert!(!app.se.rows[row(&app, "usb-restart")].f);
    assert!(!app.se.rows[row(&app, "transport")].f);
    app.se.deck_controller.status.decky_conflict = Some(false);
    app.live.running = vec![42];
    app.controller_render();
    assert!(!app.se.rows[row(&app, "usb-restart")].f);
    app.live.running.clear();

    let status = &mut app.se.deck_controller.status;
    status.transport = Some(Transport::Bluetooth);
    status.profile = Some(Profile::SteamController);
    status.options.qam_to_host = true;
    let address = "02:11:22:33:44:55".parse().unwrap();
    status.hosts.push(ipc::Host {
        address,
        name: "Test PC".into(),
        profile: Profile::SteamController,
    });
    status.target = Some(address);
    status.pairing_seconds = 180;
    app.se.zone = 0;
    ui.global::<SettingsState>().set_vy(0.);
    app.controller_render();
    assert!(app.se.rows.iter().any(|row| row.lab.contains("180")));
    assert!(!app.se.rows.iter().any(|row| row.tok == "pair"));
    assert!(app.se.rows[row(&app, "qam_to_host")].f);
    capture(&ui, "bluetooth-pairing");

    let status = &mut app.se.deck_controller.status;
    status.pairing_seconds = 0;
    status.connected = true;
    status.screen_off = true;
    app.controller_render();
    assert!(ui.global::<ControllerSessionState>().get_blank());
    assert!(app.se.rows[row(&app, "pair")].f);
    assert!(!app.se.rows[row(&app, &format!("connect:{address}"))].f);

    let wakes = Rc::new(Cell::new(0));
    let stops = Rc::new(Cell::new(0));
    let underlying = Rc::new(Cell::new(0));
    let session = ui.global::<ControllerSessionState>();
    session.on_toggle_screen({
        let wakes = wakes.clone();
        move || wakes.set(wakes.get() + 1)
    });
    session.on_stop({
        let stops = stops.clone();
        move || stops.set(stops.get() + 1)
    });
    ui.global::<SettingsState>().on_content_activated({
        let underlying = underlying.clone();
        move |_| underlying.set(underlying.get() + 1)
    });
    let tap = |x, y| {
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            ui.window()
                .dispatch_event(WindowEvent::internal(InternalEvent::Touch {
                    id: 1,
                    position: LogicalPoint::new(x, y),
                    phase,
                }));
        }
    };
    let snapshot = capture(&ui, "screen-blank");
    let offset = (300 * snapshot.width() as usize + 600) * 4;
    assert_eq!(&snapshot.as_bytes()[offset..offset + 4], &[0, 0, 0, 255]);
    tap(600., 175.);
    assert_eq!(wakes.get(), 1);
    assert_eq!(underlying.get(), 0);
    app.se.deck_controller.status.screen_off = false;
    app.controller_render();
    capture(&ui, "touch-exit");
    tap(1120., 770.);
    assert_eq!(stops.get(), 1);
}

#[test]
fn usb_profile_selection_keeps_only_supported_types() {
    let mut preference = Preference {
        transport: Transport::Usb,
        profile: Profile::SwitchPro,
        ..Default::default()
    };
    preference.normalize();
    assert_eq!(preference.profile, Profile::DualsenseEdge);
    assert_eq!(
        preference.profiles(),
        &[Profile::Dualsense, Profile::DualsenseEdge]
    );
    preference.transport = Transport::Bluetooth;
    assert_eq!(preference.profiles().len(), 5);
}

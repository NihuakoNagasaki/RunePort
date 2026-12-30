use eframe::egui::*;
use runeport::{
    app::App,
    models::{Info, Kind},
    security::make_room,
    storage,
    ui::{Page, View},
};
use std::path::PathBuf;
struct Capture {
    view: View,
    step: usize,
    frames: usize,
}
impl eframe::App for Capture {
    fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {
        if self.step == 4 && self.frames <= 1 {
            let pos = pos2(765., 44.);
            input.events.push(Event::PointerMoved(pos));
            input.events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: self.frames == 0,
                modifiers: Default::default(),
            });
        }
    }
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.frames += 1;
        if self.frames == 7 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        let got = ctx.input(|i| {
            i.events.iter().find_map(|e| {
                if let Event::Screenshot { image, .. } = e {
                    Some(image.clone())
                } else {
                    None
                }
            })
        });
        if let Some(img) = got {
            let name = ["home", "compact", "settings", "rooms", "create"][self.step];
            let buf: Vec<_> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
            assert!(img.pixels.iter().any(|c| c.r() > 180));
            image::save_buffer(
                format!(".cache/{name}.png"),
                &buf,
                img.width() as u32,
                img.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            self.step += 1;
            self.frames = 0;
            match self.step {
                1 => ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(880., 640.))),
                2 => self.view.page = Page::Settings,
                3 => {
                    self.view.page = Page::Rooms;
                    for i in 1..=4 {
                        self.view.app.profile.put(
                            make_room(
                                Info {
                                    name: format!("Тестовая группа {i}"),
                                    kind: Kind::Foundry,
                                    port: 30000,
                                    prefix: String::new(),
                                    secure: false,
                                    locked: false,
                                },
                                None,
                                "",
                                false,
                            )
                            .unwrap(),
                        );
                    }
                }
                4 => {}
                _ => ctx.send_viewport_cmd(ViewportCommand::Close),
            }
        }
        assert!(self.frames < 180);
        self.view.draw(ctx);
        ctx.request_repaint();
    }
}
fn main() {
    let dir = PathBuf::from(".cache").join(uuid::Uuid::new_v4().to_string());
    let mut app = App::load(dir.clone()).unwrap();
    let mut profile = app.profile.clone();
    profile.prefs.user = "Игрок 123".into();
    app.save(profile).unwrap();
    assert_eq!(storage::load(&dir, 30000).unwrap().prefs.user, "Игрок 123");
    assert!(
        !String::from_utf8_lossy(&std::fs::read(dir.join("profile.dat")).unwrap())
            .contains("Игрок 123")
    );
    std::fs::write(dir.join("profile.dat"), b"damaged").unwrap();
    assert!(storage::load(&dir, 30000).is_err());
    assert_eq!(std::fs::read(dir.join("profile.dat")).unwrap(), b"damaged");
    println!("DPAPI roundtrip and protection against overwriting damaged data passed");
    if std::env::var_os("RUNEPORT_TRAY_TEST").is_some() {
        tray_test(app);
        return;
    }
    if std::env::var_os("RUNEPORT_DESKTOP_TEST").is_none() {
        return;
    }
    app.config.upnp = Some(true);
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1100., 760.])
            .with_active(false),
        ..Default::default()
    };
    eframe::run_native(
        "RunePort UI test",
        options,
        Box::new(move |cc| {
            Ok(Box::new(Capture {
                view: View::new(&cc.egui_ctx, app),
                step: 0,
                frames: 0,
            }))
        }),
    )
    .unwrap();
}

// Exercise the real Windows event loop, with a guest connected only to loopback.
fn tray_test(mut app: App) {
    use runeport::{
        network::{lobby::Session, transport::Network},
        platform::Instance,
        ui::Desktop,
    };
    use std::time::Duration;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindowVisible};
    struct TrayCheck {
        desktop: Desktop,
        frame: usize,
        host: Option<Session>,
    }
    fn visible() -> bool {
        let title: Vec<u16> = "RunePort tray integration test"
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            let window = FindWindowW(std::ptr::null(), title.as_ptr());
            assert!(!window.is_null());
            IsWindowVisible(window) != 0
        }
    }
    impl eframe::App for TrayCheck {
        fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {
            if self.frame == 5 {
                input
                    .viewports
                    .get_mut(&ViewportId::ROOT)
                    .unwrap()
                    .events
                    .push(ViewportEvent::Close);
            }
        }
        fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
            self.desktop.update(ctx, frame);
            match self.frame {
                4 => assert!(visible()),
                5 => {
                    std::thread::spawn(|| {
                        std::thread::sleep(Duration::from_millis(500));
                        if visible() {
                            eprintln!("Window was not hidden");
                            std::process::exit(1);
                        }
                        assert!(Instance::acquire().unwrap().is_none());
                    });
                }
                14 => {
                    assert!(visible());
                    self.host.take().unwrap().stop();
                }
                26 => {
                    println!("Window hidden and restored, session ended");
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                _ => {}
            }
            self.frame += 1;
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let service = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let room = make_room(
        Info {
            kind: Kind::Tcp,
            name: "Tray test".into(),
            port: service.local_addr().unwrap().port(),
            prefix: String::new(),
            secure: false,
            locked: false,
        },
        None,
        "",
        false,
    )
    .unwrap();
    let local = Network {
        local: true,
        ..Default::default()
    };
    let host = runtime
        .block_on(Session::host(room, "Tray host".into(), local.clone()))
        .unwrap();
    app.session = Some(
        runtime
            .block_on(Session::join(
                &host.room.invite,
                "Tray guest".into(),
                String::new(),
                0,
                None,
                Network {
                    test_addr: host.test_addr,
                    ..local
                },
            ))
            .unwrap(),
    );
    let instance = Instance::acquire()
        .unwrap()
        .expect("Close the Rust app before running the tray test");
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(12));
        eprintln!("Tray test timed out");
        std::process::exit(1);
    });
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1100., 760.])
            .with_active(false),
        ..Default::default()
    };
    eframe::run_native(
        "RunePort tray integration test",
        options,
        Box::new(move |cc| {
            Ok(Box::new(TrayCheck {
                desktop: Desktop::new(cc, app, instance)?,
                host: Some(host),
                frame: 0,
            }))
        }),
    )
    .unwrap();
}

use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};
pub enum Action {
    Show,
    Stop,
    Retry,
    Exit,
}
pub struct Tray {
    icon: TrayIcon,

    stop: MenuItem,
    retry: MenuItem,

    last: Option<(bool, bool, bool)>,
}
impl Tray {
    pub fn new() -> anyhow::Result<Self> {
        let image = image::load_from_memory(include_bytes!("../assets/runeport.png"))?.into_rgba8();
        let (w, h) = image.dimensions();
        let menu = Menu::new();
        let show = MenuItem::with_id("show", "Открыть RunePort", true, None);
        let retry = MenuItem::with_id("retry", "Повторить сейчас", false, None);
        let stop = MenuItem::with_id("stop", "Завершить сеанс", false, None);
        let exit = MenuItem::with_id("exit", "Выйти", true, None);
        menu.append_items(&[
            &show,
            &retry,
            &stop,
            &PredefinedMenuItem::separator(),
            &exit,
        ])?;
        let icon = TrayIconBuilder::new()
            .with_tooltip("RunePort")
            .with_icon(Icon::from_rgba(image.into_raw(), w, h)?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        Ok(Self {
            icon,

            stop,
            retry,

            last: None,
        })
    }
    pub fn status(&mut self, active: bool, own: bool, retry: bool) {
        if self.last == Some((active, own, retry)) {
            return;
        }
        self.last = Some((active, own, retry));
        self.stop.set_enabled(active);
        self.retry.set_enabled(retry);
        let text = if retry {
            "RunePort · Восстановление связи"
        } else if own {
            "RunePort · Лобби открыто"
        } else if active {
            "RunePort · Подключено"
        } else {
            "RunePort"
        };
        let _ = self.icon.set_tooltip(Some(text));
    }
    fn poll() -> Option<Action> {
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            if e.id().as_ref() == "exit" {
                return Some(Action::Exit);
            }
            if e.id().as_ref() == "retry" {
                return Some(Action::Retry);
            }
            if e.id().as_ref() == "stop" {
                return Some(Action::Stop);
            }
            if e.id().as_ref() == "show" {
                return Some(Action::Show);
            }
        }
        while let Ok(e) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                e,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                return Some(Action::Show);
            }
        }
        None
    }
}

use crate::platform::Instance;
use parking_lot::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_RESTORE, ShowWindowAsync};

// Invisible winit windows receive no repaint callbacks on Windows. The
// native tray continues to post events while the renderer is suspended.
pub struct Events {
    actions: mpsc::Receiver<Action>,
    hidden: Arc<Mutex<Option<CancellationToken>>>,
    shutdown: CancellationToken,
    thread: Option<thread::JoinHandle<()>>,
}
impl Events {
    pub fn start(cc: &eframe::CreationContext<'_>, instance: Instance) -> anyhow::Result<Self> {
        let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
            anyhow::bail!("Ожидается окно Windows.")
        };
        let hwnd = handle.hwnd.get();
        let ctx = cc.egui_ctx.clone();
        let (send, actions) = mpsc::channel();
        let hidden = Arc::new(Mutex::new(None::<CancellationToken>));
        let signal = hidden.clone();
        let shutdown = CancellationToken::new();
        let stop = shutdown.clone();
        let thread = thread::spawn(move || {
            while !stop.is_cancelled() {
                let action = if instance.wake()
                    || signal.lock().as_ref().is_some_and(|s| s.is_cancelled())
                {
                    Some(Action::Show)
                } else {
                    Tray::poll()
                };
                if let Some(action) = action {
                    let restore = matches!(action, Action::Show) || signal.lock().is_some();
                    if send.send(action).is_err() {
                        break;
                    }
                    if restore {
                        signal.lock().take();
                        unsafe {
                            ShowWindowAsync(hwnd as _, SW_RESTORE);
                        }
                    }
                    ctx.request_repaint();
                }
                thread::sleep(Duration::from_millis(80));
            }
        });
        Ok(Self {
            actions,
            hidden,
            shutdown,
            thread: Some(thread),
        })
    }
    pub fn hide(&self, token: CancellationToken) {
        *self.hidden.lock() = Some(token);
    }
    pub fn poll(&self) -> Option<Action> {
        self.actions.try_recv().ok()
    }
}
impl Drop for Events {
    fn drop(&mut self) {
        self.shutdown.cancel();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

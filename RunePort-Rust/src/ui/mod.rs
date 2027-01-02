mod dialogs;
mod home;
mod rooms;
mod session;
mod settings;
mod theme;
use crate::{
    app::{App, Start},
    foundry::Config,
    models::*,
    platform::{self, Instance},
    tray::{Action, Tray},
};
use eframe::egui::*;
use std::time::Duration;
use theme::*;
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Rooms,
    Settings,
    Session,
}
impl Page {
    fn label(self) -> &'static str {
        match self {
            Self::Home => "Главная",
            Self::Rooms => "Мои лобби",
            Self::Settings => "Настройки",
            Self::Session => "Текущий сеанс",
        }
    }
}
enum Dialog {
    Safety,
    Join(Option<Room>),
    Host(Option<Room>),
    Confirm(Confirm),
}
enum Confirm {
    Stop,
    Kick(String),
    Rotate(String),
    Delete(String),
}
#[derive(Default)]
struct Form {
    name: String,
    tcp: bool,
    port: String,
    prefix: String,
    secure: bool,
    clear: bool,
    password: Zeroizing<String>,
    invite: String,
}
impl Form {
    fn host_action(&self, old: Option<Room>) -> Start {
        let info = Info {
            name: self.name.clone(),
            port: self.port.trim().parse().unwrap_or(0),
            kind: if self.tcp { Kind::Tcp } else { Kind::Foundry },
            prefix: self.prefix.trim().into(),
            secure: self.secure,
            locked: false,
        };
        // Keep the masked draft until the operation succeeds or the dialog closes.
        Start::Host(
            info,
            old,
            self.password.clone(),
            self.clear && self.password.is_empty(),
        )
    }

    fn join_action(&mut self, saved: Option<&Room>, port: u16) -> Start {
        let invite = saved.map_or(&self.invite, |r| &r.invite).clone();
        Start::Join(invite, std::mem::take(&mut self.password), port)
    }
}
pub struct View {
    pub app: App,
    pub page: Page,
    logo: TextureHandle,
    gate: TextureHandle,
    prefs: Prefs,
    default_port: String,
    home: Form,
    form: Form,
    dialog: Option<Dialog>,
    notice: String,
}
impl View {
    pub fn new(ctx: &Context, app: App) -> Self {
        setup(ctx);
        let logo = art(ctx, "logo", include_bytes!("../../assets/runeport.png"));
        let gate = art(ctx, "gate", include_bytes!("../../assets/gate.png"));
        let prefs = app.profile.prefs.clone();
        Self {
            app,
            page: Page::Home,
            logo,
            gate,
            default_port: prefs.foundry_port.to_string(),
            prefs,
            home: Form::default(),
            form: Form::default(),
            dialog: None,
            notice: String::new(),
        }
    }
    fn go(&mut self, page: Page) {
        if page != Page::Home {
            self.home.password = Zeroizing::default();
        }
        if page == Page::Settings {
            self.prefs = self.app.profile.prefs.clone();
            self.default_port = self.prefs.foundry_port.to_string();
        }
        self.page = page;
        self.notice.clear();
    }
    fn stop(&mut self) {
        self.app.stop();
        self.dialog = None;
        self.form = Form::default();
        self.go(Page::Home)
    }
    fn copy(&mut self, r: &Room) {
        if r.own() {
            self.notice =
                match arboard::Clipboard::new().and_then(|mut c| c.set_text(r.invite.clone())) {
                    Ok(_) => "Ключ скопирован".into(),
                    Err(_) => "Буфер обмена недоступен.".into(),
                }
        }
    }
    fn start(&mut self, action: Start) {
        self.notice.clear();
        if let Err(e) = self.app.start(action) {
            self.notice = e.to_string();
        }
    }
    fn update(&mut self) {
        match self.app.poll() {
            Ok(true) => {
                self.dialog = None;
                self.form = Form::default();
                self.home = Form::default();
                self.go(Page::Session);
            }
            Err(e) => self.notice = e.to_string(),
            _ => {}
        }
        if let Some(s) = &self.app.session
            && s.ended()
        {
            let reason = s.reason();
            self.stop();
            self.notice = reason;
        }
        if self.page == Page::Session && self.app.session.is_none() {
            self.go(Page::Home)
        }
    }
    fn sidebar(&mut self, ctx: &Context) {
        SidePanel::left("nav")
            .resizable(false)
            .exact_width(214.)
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(20, 26, 35))
                    .inner_margin(15)
                    .stroke(Stroke::new(1_f32, LINE)),
            )
            .show(ctx, |ui| {
                ui.add_space(13.);
                ui.horizontal(|ui| {
                    ui.add_space(6.);
                    ui.image((self.logo.id(), vec2(36., 36.)));
                    ui.label(RichText::new("RunePort").font(font("brand", 24.)));
                });
                ui.add_space(24.);
                ui.spacing_mut().item_spacing.y = 6.;
                for (page, ch) in [
                    (Page::Home, '\u{e80f}'),
                    (Page::Rooms, '\u{e80a}'),
                    (Page::Session, '\u{e774}'),
                    (Page::Settings, '\u{e713}'),
                ] {
                    if page == Page::Session && self.app.session.is_none() {
                        continue;
                    }
                    let selected = self.page == page;
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::click());
                    let color = if selected {
                        GOLD
                    } else if page == Page::Session {
                        MINT
                    } else {
                        FAINT
                    };
                    let p = ui.painter();
                    if selected || response.hovered() {
                        p.rect(
                            rect,
                            8,
                            if selected { BROWN } else { PANEL },
                            Stroke::new(
                                1_f32,
                                if selected {
                                    Color32::from_rgb(95, 75, 49)
                                } else {
                                    LINE
                                },
                            ),
                            StrokeKind::Inside,
                        );
                    }
                    p.text(
                        rect.left_center() + vec2(15., 0.),
                        Align2::LEFT_CENTER,
                        ch,
                        font("icons", 16.),
                        color,
                    );
                    p.text(
                        rect.left_center() + vec2(46., 0.),
                        Align2::LEFT_CENTER,
                        page.label(),
                        font("bold", 14.),
                        color,
                    );
                    if response.clicked() {
                        self.go(page)
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.add_space(6.);
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::click());
                    let name = &self.app.profile.prefs.user;
                    let pt = rect.left_center() + vec2(24., 0.);
                    ui.painter().circle(
                        pt,
                        19.,
                        BROWN,
                        Stroke::new(1_f32, Color32::from_rgb(95, 75, 49)),
                    );
                    ui.painter().text(
                        pt,
                        Align2::CENTER_CENTER,
                        name.chars()
                            .next()
                            .unwrap_or('?')
                            .to_uppercase()
                            .to_string(),
                        font("bold", 15.),
                        GOLD,
                    );
                    let clip = ui.painter().with_clip_rect(rect);
                    clip.text(
                        pt + vec2(29., -9.),
                        Align2::LEFT_CENTER,
                        name,
                        font("bold", 14.),
                        TEXT,
                    );
                    clip.text(
                        pt + vec2(29., 11.),
                        Align2::LEFT_CENTER,
                        "Мой профиль",
                        FontId::proportional(12.),
                        FAINT,
                    );
                    if response.clicked() {
                        self.go(Page::Settings)
                    }
                    ui.add_space(7.);
                    ui.separator();
                    ui.add_space(6.);
                    if ui
                        .add(
                            Button::new((
                                icon('\u{ea18}', 16.).color(MINT),
                                title("  Безопасность", 14.).color(FAINT),
                            ))
                            .frame(false),
                        )
                        .clicked()
                    {
                        self.dialog = Some(Dialog::Safety);
                    }
                });
            });
    }
    pub fn draw(&mut self, ctx: &Context) {
        self.update();
        if ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, Event::WindowFocused(true)))
        }) {
            self.app.config = Config::read();
        }
        self.sidebar(ctx);
        let x = if ctx.screen_rect().width() < 990. {
            20
        } else {
            36
        };
        CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(x, 26)))
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt(self.page as u8)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.set_height(40.);
                            ui.label(title(self.page.label(), 26.));
                            if self.app.session.is_none() && self.page != Page::Settings {
                                right(ui, |ui| {
                                    if ui
                                        .add(
                                            Button::new(
                                                title("+   Создать лобби", 14.).color(GOLD),
                                            )
                                            .fill(BG)
                                            .stroke(Stroke::new(
                                                1_f32,
                                                Color32::from_rgb(111, 82, 45),
                                            ))
                                            .min_size(vec2(158., 40.)),
                                        )
                                        .clicked()
                                    {
                                        self.host_form(None)
                                    }
                                })
                            }
                        });
                        ui.add_space(10.);
                        if !self.notice.is_empty() && self.dialog.is_none() {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(GOLD, &self.notice);
                                if ui.small_button("×").clicked() {
                                    self.notice.clear()
                                }
                            });
                        }
                        match self.page {
                            Page::Home => self.home_page(ui),
                            Page::Rooms => self.rooms(ui, false),
                            Page::Settings => self.settings(ui),
                            Page::Session => self.session(ui),
                        }
                        ui.add_space(10.);
                    });
            });
        self.dialogs(ctx);
    }
}

pub struct Desktop {
    view: View,
    tray: Tray,
    events: crate::tray::Events,
    quitting: bool,
    hidden: bool,
}
impl Desktop {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        app: App,
        instance: Instance,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            view: View::new(&cc.egui_ctx, app),
            tray: Tray::new()?,
            events: crate::tray::Events::start(cc, instance)?,
            quitting: false,
            hidden: false,
        })
    }
    fn show(&mut self, ctx: &Context) {
        self.hidden = false;
        for cmd in [
            ViewportCommand::Visible(true),
            ViewportCommand::Minimized(false),
            ViewportCommand::Focus,
        ] {
            ctx.send_viewport_cmd(cmd)
        }
    }
}
impl eframe::App for Desktop {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        match self.events.poll() {
            Some(Action::Show) => self.show(ctx),
            Some(Action::Exit) => {
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Some(Action::Retry) => {
                self.show(ctx);
                if let Some(s) = &self.view.app.session {
                    s.retry()
                }
            }
            Some(Action::Stop) => {
                self.view.stop();
                self.show(ctx)
            }
            None => {}
        }
        if !self.quitting
            && ctx.input(|i| i.viewport().close_requested())
            && self.view.app.session.is_some()
            && self.view.app.profile.prefs.tray
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            self.events
                .hide(self.view.app.session.as_ref().unwrap().stop_signal());
            self.hidden = true;
        }
        self.view.draw(ctx);
        let s = self.view.app.session.as_ref();
        self.tray.status(
            s.is_some(),
            s.is_some_and(|s| s.room.own()),
            s.is_some_and(|s| s.snapshot().retry.is_some_and(|r| r.next.is_some())),
        );
        if self.hidden && s.is_none() {
            self.show(ctx)
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_retry_keeps_new_password_but_guest_submit_clears_it() {
        let mut form = Form {
            name: "Group".into(),
            password: Zeroizing::new("new password".into()),
            ..Default::default()
        };
        let Start::Host(invalid, _, first, _) = form.host_action(None) else {
            panic!()
        };
        assert!(crate::security::make_room(invalid, None, &first, false).is_err());
        form.port = "30000".into();
        let Start::Host(info, _, retry, clear) = form.host_action(None) else {
            panic!()
        };
        assert_eq!(*retry, *first);
        let room = crate::security::make_room(info, None, &retry, clear).unwrap();
        assert!(room.info.locked);
        form.clear = true;
        form.password = Zeroizing::new("replacement".into());
        drop(form.host_action(Some(room.clone())));
        let Start::Host(_, _, edited, clear) = form.host_action(Some(room)) else {
            panic!()
        };
        assert_eq!(edited.as_str(), "replacement");
        assert!(!clear);
        drop(form.join_action(None, 0));
        assert!(form.password.is_empty());
    }

    #[test]
    fn password_widget_retains_no_undo_history() {
        let ctx = Context::default();
        setup(&ctx);
        let mut password = String::new();
        for frame in 0..3 {
            let mut input = RawInput::default();
            if frame == 1 {
                input.events.push(Event::Text("secret".into()));
            }
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let response = field(ui, "Password", &mut password, "", true, 200.);
                    response.request_focus();
                    let state = TextEdit::load_state(ctx, response.id).unwrap();
                    let empty = (Default::default(), String::new());
                    assert!(!state.undoer().has_undo(&empty));
                    assert!(!state.undoer().has_redo(&empty));
                });
            });
        }
        assert_eq!(password, "secret");
    }
}

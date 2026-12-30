use super::*;
impl View {
    pub(super) fn home_page(&mut self, ui: &mut Ui) {
        let prefs = &self.app.profile.prefs;
        let port = prefs.foundry_port;
        let quick = self
            .app
            .profile
            .rooms
            .iter()
            .find(|r| {
                r.own()
                    && r.info.kind == Kind::Foundry
                    && r.info.name == "Foundry VTT"
                    && r.info.port == port
            })
            .cloned();
        let active = self.app.session.is_some();
        let width = ui.available_width();
        let h = (ui.ctx().screen_rect().height() * 0.30).clamp(210., 286.);
        let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
        let p = ui.painter();
        let dark = Color32::from_rgb(20, 25, 33);
        p.rect_filled(rect, 14, dark);
        let art = Rect::from_min_max(
            pos2(rect.right() - h * self.gate.aspect_ratio(), rect.top()),
            rect.right_bottom(),
        );
        let clip = p.with_clip_rect(rect.intersect(ui.clip_rect()));
        let art = Rect::from_min_max(pos2(art.left().max(rect.left()), art.top()), art.max);
        Image::new((self.gate.id(), art.size()))
            .corner_radius(14)
            .paint_at(ui, art);
        let mut fade = Mesh::default();
        let left = rect.left();
        let a = left + width * 0.24;
        let b = left + width * 0.67;
        clip.rect_filled(
            Rect::from_min_max(rect.min + vec2(1., 1.), pos2(a, rect.bottom() - 1.)),
            14,
            dark,
        );
        for (x, color) in [(a - 15., dark), (b, Color32::TRANSPARENT)] {
            fade.colored_vertex(pos2(x, rect.top()), color);
            fade.colored_vertex(pos2(x, rect.bottom()), color);
        }
        fade.add_triangle(0, 1, 2);
        fade.add_triangle(1, 2, 3);
        clip.add(fade);
        p.rect_stroke(
            rect,
            14,
            Stroke::new(1_f32, Color32::from_rgb(85, 71, 53)),
            StrokeKind::Inside,
        );
        let pos = rect.left_center() + vec2(32., -82.);
        p.text(pos, Align2::LEFT_TOP, '\u{e945}', font("icons", 14.), GOLD);
        p.text(
            pos + vec2(21., -2.),
            Align2::LEFT_TOP,
            if active {
                "С Е А Н С   А К Т И В Е Н"
            } else {
                "Б Ы С Т Р Ы Й   З А П У С К"
            },
            font("bold", 11.),
            GOLD,
        );
        p.text(
            pos + vec2(0., 22.),
            Align2::LEFT_TOP,
            if active { "RunePort" } else { "Foundry VTT" },
            font("serif", 43.),
            Color32::from_rgb(255, 244, 219),
        );
        let access = if quick.as_ref().is_some_and(|r| r.info.locked) {
            "Ключ и пароль"
        } else {
            "Вход по ключу"
        };
        p.text(
            pos + vec2(0., 84.),
            Align2::LEFT_TOP,
            if active {
                "Для нового подключения завершите сеанс.".into()
            } else {
                format!("TCP {port}    ·    {access}")
            },
            FontId::proportional(14.),
            TEXT,
        );
        let mut buttons = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(pos + vec2(0., 124.), vec2(320., 40.)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        {
            let ui = &mut buttons;
            if active {
                if primary(ui, "К текущему сеансу") {
                    self.go(Page::Session)
                }
            } else {
                if ui
                    .add(
                        Button::new((
                            icon('\u{e768}', 14.).color(BG),
                            title("  Открыть лобби", 14.).color(BG),
                        ))
                        .min_size(vec2(172., 40.))
                        .fill(GOLD)
                        .stroke(Stroke::NONE),
                    )
                    .clicked()
                {
                    if let Some(room) = quick.clone() {
                        self.start(Start::Resume(room))
                    } else {
                        self.start(Start::Host(
                            Info {
                                name: "Foundry VTT".into(),
                                kind: Kind::Foundry,
                                port,
                                prefix: self.app.config.prefix.clone(),
                                secure: self.app.config.secure,
                                locked: false,
                            },
                            None,
                            Default::default(),
                            false,
                        ));
                    }
                }
                if ui
                    .add_sized([40., 40.], Button::new(icon('\u{e9e9}', 16.).color(TEXT)))
                    .on_hover_text("Настроить лобби Foundry")
                    .clicked()
                {
                    self.host_form(quick)
                }
            }
        }
        if !active {
            if self.app.config.upnp == Some(true) {
                let warning = format!(
                    "В Foundry включён UPnP. Роутер может открыть порт {} для всех.",
                    self.app.config.port
                );
                Frame::new()
                    .fill(BROWN)
                    .corner_radius(9)
                    .inner_margin(Margin::symmetric(14, 4))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(icon('\u{e946}', 16.));
                            ui.label(RichText::new(warning).color(GOLD).size(13.));
                            right(ui, |ui| {
                                let help = Button::new(title("Как отключить", 13.).color(GOLD))
                                    .frame(false);
                                if ui.add(help).clicked() {
                                    self.dialog = Some(Dialog::Safety)
                                }
                            });
                        });
                    });
            }
            panel(22).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(icon('\u{e8d7}', 19.));
                    ui.heading("Войти по ключу");
                });
                let w = ui.available_width() - 184.;
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 65.),
                    Layout::left_to_right(Align::Max),
                    |ui| {
                        let invite = field(
                            ui,
                            "Ключ лобби",
                            &mut self.home.invite,
                            "Вставьте ключ RP1-…",
                            false,
                            w * 0.57,
                        );
                        let pass = field(
                            ui,
                            "Пароль",
                            &mut self.home.password,
                            "Если требуется",
                            true,
                            w * 0.43,
                        );
                        if ui
                            .add_sized([158., 40.], Button::new("Подключиться  →"))
                            .clicked()
                            || ((invite.lost_focus() || pass.lost_focus())
                                && ui.input(|i| i.key_pressed(Key::Enter)))
                        {
                            let password = std::mem::take(&mut self.home.password);
                            self.start(Start::Join(self.home.invite.clone(), password, 0));
                        }
                    },
                );
            });
        }
        ui.add_space(6.);
        self.rooms(ui, true);
    }
}

use super::*;
impl View {
    pub(super) fn rooms(&mut self, ui: &mut Ui, recent: bool) {
        let count = self.app.profile.rooms.len();
        ui.horizontal(|ui| {
            ui.heading(if recent {
                "Недавние лобби".into()
            } else {
                format!("Сохранённые · {count}")
            });
            right(ui, |ui| {
                if recent && count > 0 {
                    if ui
                        .add(Button::new(title("Все лобби  →", 14.).color(GOLD)).frame(false))
                        .clicked()
                    {
                        self.go(Page::Rooms)
                    }
                } else if !recent
                    && self.app.session.is_none()
                    && ui
                        .add(Button::new(title("Войти по ключу", 14.).color(GOLD)).frame(false))
                        .clicked()
                {
                    self.join_form(None)
                }
            });
        });
        if count == 0 {
            panel(16).fill(BG).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 40.),
                    Layout::left_to_right(Align::Center).with_main_align(Align::Center),
                    |ui| {
                        ui.label(icon('\u{e774}', 22.).color(FAINT));
                        muted(
                            ui,
                            "Здесь появятся лобби, которые вы создадите или посетите",
                        );
                    },
                );
            });
            return;
        }
        let rooms: Vec<_> = self
            .app
            .profile
            .rooms
            .iter()
            .take(if recent { 3 } else { count })
            .cloned()
            .collect();
        for room in rooms {
            let live = self
                .app
                .session
                .as_ref()
                .is_some_and(|s| s.room.id == room.id);
            panel(14).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(icon(
                        if room.info.kind == Kind::Foundry {
                            '\u{e774}'
                        } else {
                            '\u{e968}'
                        },
                        23.,
                    ));
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 344.).max(180.));
                        ui.spacing_mut().item_spacing.y = 4.;
                        ui.add(Label::new(title(&room.info.name, 16.)).truncate())
                            .on_hover_text(&room.info.name);
                        muted(
                            ui,
                            format!(
                                "{} · {} · {}{}",
                                if room.own() {
                                    "Ведущий"
                                } else {
                                    "Гость"
                                },
                                if room.info.kind == Kind::Foundry {
                                    "Foundry VTT"
                                } else {
                                    "TCP"
                                },
                                room.info.port,
                                if room.info.locked {
                                    " · Пароль"
                                } else {
                                    ""
                                }
                            ),
                        );
                    });
                    right(ui, |ui| {
                        if live {
                            if ui.button("К сеансу").clicked() {
                                self.go(Page::Session)
                            }
                        } else {
                            if mini(ui, '\u{e74d}', "Удалить из списка") {
                                self.dialog =
                                    Some(Dialog::Confirm(Confirm::Delete(room.id.clone())))
                            }
                            if room.own() {
                                if mini(ui, '\u{e72c}', "Заменить ключ") {
                                    self.dialog =
                                        Some(Dialog::Confirm(Confirm::Rotate(room.id.clone())))
                                }
                                if mini(ui, '\u{e70f}', "Настроить") {
                                    self.host_form(Some(room.clone()))
                                }
                            }
                            if self.app.session.is_none() {
                                if room.own() {
                                    if ui.button("Запустить").clicked() {
                                        self.start(Start::Resume(room.clone()))
                                    }
                                } else if ui.button("Войти").clicked() {
                                    self.join_form(Some(room.clone()))
                                }
                            }
                        }
                        if room.own() && mini(ui, '\u{e8c8}', "Скопировать ключ") {
                            self.copy(&room)
                        }
                    });
                });
            });
        }
    }
}
fn mini(ui: &mut Ui, ch: char, tip: &str) -> bool {
    ui.add_sized([36., 36.], Button::new(icon(ch, 15.).color(TEXT)))
        .on_hover_text(tip)
        .clicked()
}

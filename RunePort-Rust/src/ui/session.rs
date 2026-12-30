use super::*;
impl View {
    pub(super) fn session(&mut self, ui: &mut Ui) {
        let Some(session) = &self.app.session else {
            return;
        };
        let room = session.room.clone();
        let address = session.address.clone();
        let state = session.snapshot();
        let own = room.own();
        panel(22).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let status = if state.retry.is_some() {
                    "Восстановление связи"
                } else if !state.online {
                    "Ожидание сети iroh…"
                } else if own {
                    "Лобби открыто"
                } else if state
                    .members
                    .first()
                    .is_some_and(|p| p.path == "Проверка связи")
                {
                    "Проверяем соединение…"
                } else {
                    "Подключено"
                };
                ui.label(title(format!("●   {status}"), 16.).color(if state.online {
                    MINT
                } else {
                    GOLD
                }));
                right(ui, |ui| {
                    if ui
                        .button(
                            title(
                                if state.retry.is_some() {
                                    "Отмена"
                                } else if own {
                                    "Остановить"
                                } else {
                                    "Выйти"
                                },
                                14.,
                            )
                            .color(RED),
                        )
                        .clicked()
                    {
                        if own && !state.members.is_empty() {
                            self.dialog = Some(Dialog::Confirm(Confirm::Stop))
                        } else {
                            self.stop()
                        }
                    }
                });
            });
            if let Some(retry) = state.retry {
                let left = retry
                    .expires
                    .saturating_duration_since(tokio::time::Instant::now())
                    .as_secs();
                let msg = if let Some(at) = retry.next {
                    format!(
                        "Следующая попытка через {} с",
                        at.saturating_duration_since(tokio::time::Instant::now())
                            .as_secs()
                            + 1
                    )
                } else {
                    format!("Попытка №{}", retry.attempt)
                };
                warn(
                    ui,
                    &format!(
                        "{msg} · Осталось {}:{:02}\n{}",
                        left / 60,
                        left % 60,
                        if own {
                            "Ключ лобби сохраняется."
                        } else {
                            "Локальный порт сохранён. Оставьте вкладку Foundry открытой."
                        }
                    ),
                );
                if ui
                    .add_enabled(retry.next.is_some(), Button::new("Повторить сейчас"))
                    .clicked()
                    && let Some(s) = &self.app.session
                {
                    s.retry()
                }
            }
            ui.label(title(&room.info.name, 24.));
            muted(
                ui,
                format!(
                    "{} · {}",
                    if room.info.kind == Kind::Tcp {
                        "TCP"
                    } else {
                        "Foundry VTT"
                    },
                    if room.info.locked {
                        "Ключ и пароль"
                    } else {
                        "Вход по ключу"
                    }
                ),
            );
            ui.separator();
            muted(
                ui,
                if own {
                    "Сервер на этом ПК"
                } else {
                    "Адрес на этом ПК"
                },
            );
            ui.add(
                Label::new(RichText::new(&address).monospace().size(16.).color(GOLD))
                    .selectable(true),
            );
            if state.retry.is_none() {
                ui.horizontal_wrapped(|ui| {
                    if own && primary(ui, "Скопировать ключ") {
                        self.copy(&room)
                    }
                    if room.info.kind == Kind::Foundry
                        && ui.button("Открыть Foundry").clicked()
                        && let Err(e) = platform::open(&address)
                    {
                        self.notice = e.to_string()
                    }
                });
                if own {
                    muted(
                        ui,
                        if room.info.locked {
                            "Отправьте ключ игрокам. Передайте пароль отдельно."
                        } else {
                            "Войти может любой, у кого есть ключ."
                        },
                    )
                }
            }
            if self.app.profile.prefs.tray {
                muted(ui, "При закрытии окна сеанс продолжится в трее.")
            }
        });
        if own && room.info.kind == Kind::Foundry {
            warn(ui, &self.app.config.warning());
        }
        ui.heading(if own {
            format!("Игроки · {}", state.members.len())
        } else {
            "Ведущий".into()
        });
        if own && state.members.is_empty() {
            muted(ui, "Пока никто не подключился")
        }
        for m in state.members {
            panel(14).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(title(&m.name, 16.));
                    muted(ui, &m.id[..10]);
                    right(ui, |ui| {
                        if own && ui.button("Отключить").clicked() {
                            self.dialog = Some(Dialog::Confirm(Confirm::Kick(m.id)))
                        }
                        ui.colored_label(MINT, format!("{} · {} мс", m.path, m.latency));
                    });
                });
            });
        }
    }
}

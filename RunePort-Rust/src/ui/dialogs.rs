use super::*;
impl View {
    pub(super) fn host_form(&mut self, old: Option<Room>) {
        let info = old.as_ref().map(|r| &r.info);
        self.form = Form {
            name: info.map_or("Foundry VTT", |i| &i.name).into(),
            tcp: info.is_some_and(|i| i.kind == Kind::Tcp),
            port: info
                .map_or(self.app.profile.prefs.foundry_port, |i| i.port)
                .to_string(),
            prefix: info.map_or(&self.app.config.prefix, |i| &i.prefix).clone(),
            secure: info.map_or(self.app.config.secure, |i| i.secure),
            ..Default::default()
        };
        self.notice.clear();
        self.dialog = Some(Dialog::Host(old));
    }
    pub(super) fn join_form(&mut self, r: Option<Room>) {
        self.form = Form::default();
        self.notice.clear();
        self.dialog = Some(Dialog::Join(r));
    }
    fn host_dialog(&mut self, ui: &mut Ui, old: &Option<Room>) {
        let f = &mut self.form;
        let width = ui.available_width();
        ui.heading(if old.is_some() {
            "Настроить лобби"
        } else {
            "Создать лобби"
        });
        field(ui, "Название", &mut f.name, "Название лобби", false, width);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(title("Сервис", 13.));
                ComboBox::from_id_salt("kind")
                    .width(width * 0.57)
                    .selected_text(if f.tcp {
                        "Другой TCP-порт"
                    } else {
                        "Foundry VTT"
                    })
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(&mut f.tcp, false, "Foundry VTT")
                            .changed()
                            && f.name == "Мой сервер"
                        {
                            f.name = "Foundry VTT".into()
                        }
                        if ui
                            .selectable_value(&mut f.tcp, true, "Другой TCP-порт")
                            .changed()
                            && f.name == "Foundry VTT"
                        {
                            f.name = "Мой сервер".into()
                        }
                    });
            });
            field(ui, "Порт", &mut f.port, "30000", false, width * 0.39);
        });
        let locked = old.as_ref().is_some_and(|r| r.info.locked);
        field(
            ui,
            "Пароль",
            &mut f.password,
            if locked {
                "Оставить прежний пароль"
            } else {
                "Необязательно, от 6 символов"
            },
            true,
            width,
        );
        if locked {
            ui.checkbox(&mut f.clear, "Убрать пароль");
        }
        if f.tcp {
            warn(
                ui,
                "Участники получат доступ к сервису как с вашего ПК. Выбирайте только доверенный игровой сервер.",
            );
        } else {
            CollapsingHeader::new("Параметры Foundry").default_open(f.secure).show(ui, |ui| {
                field(ui,"Префикс пути",&mut f.prefix,"Без префикса",false,ui.available_width());
                ui.checkbox(&mut f.secure,"Сервер использует HTTPS");
                let reason = "Для защиты Setup нужен локальный HTTP. Туннель между участниками шифруется.";
                muted(ui,reason);
            });
            warn(ui, &self.app.config.warning());
        }
        if old.is_some() {
            muted(ui, "Прежний ключ останется действительным.")
        }
        if primary(
            ui,
            if old.is_some() {
                "Сохранить и запустить"
            } else {
                "Создать и запустить"
            },
        ) {
            let info = Info {
                name: f.name.clone(),
                port: f.port.trim().parse().unwrap_or(0),
                kind: if f.tcp { Kind::Tcp } else { Kind::Foundry },
                prefix: f.prefix.trim().into(),
                secure: f.secure,
                locked: false,
            };
            let action = Start::Host(info, old.clone(), std::mem::take(&mut f.password), f.clear);
            self.start(action);
        }
    }
    fn join_dialog(&mut self, ui: &mut Ui, room: &Option<Room>) {
        let f = &mut self.form;
        let width = ui.available_width();
        if let Some(r) = room {
            ui.heading(&r.info.name);
            muted(
                ui,
                if r.info.locked {
                    "Ключ и пароль"
                } else {
                    "Вход по ключу"
                },
            );
        } else {
            ui.heading("Войти по ключу");
            field(ui, "Ключ лобби", &mut f.invite, "RP1-…", false, width);
        }
        field(ui, "Пароль", &mut f.password, "Если требуется", true, width);
        field(
            ui,
            "Локальный порт",
            &mut f.port,
            "Автоматически",
            false,
            width,
        );
        muted(ui, "Подключайтесь только к знакомым ведущим.");
        if primary(ui, "Подключиться") {
            let port = if f.port.trim().is_empty() {
                0
            } else if let Ok(p @ 1..) = f.port.trim().parse::<u16>() {
                p
            } else {
                self.notice = "Укажите порт от 1 до 65535.".into();
                return;
            };
            let action = Start::Join(
                room.as_ref().map_or(&f.invite, |r| &r.invite).clone(),
                std::mem::take(&mut f.password),
                port,
            );
            self.start(action);
        }
    }
    fn confirm(&mut self, ui: &mut Ui, action: &Confirm) -> bool {
        let (title, details, button) = match action {
            Confirm::Stop => (
                "Остановить лобби?",
                "Игроки потеряют доступ. Профиль и ключ сохранятся.",
                "Остановить",
            ),
            Confirm::Kick(_) => (
                "Отключить игрока?",
                "Автоматический вход прекратится. Игрок сможет войти вручную по ключу.",
                "Отключить",
            ),
            Confirm::Rotate(_) => (
                "Заменить ключ?",
                "Старое приглашение перестанет работать. Передайте игрокам новый ключ.",
                "Заменить",
            ),
            Confirm::Delete(_) => (
                "Удалить лобби?",
                "Профиль лобби и его ключ будут удалены с этого компьютера.",
                "Удалить",
            ),
        };
        ui.heading(title);
        muted(ui, details);
        if ui.button(RichText::new(button).color(RED)).clicked() {
            match action {
                Confirm::Stop => self.stop(),
                Confirm::Kick(id) => {
                    if let Some(s) = &self.app.session {
                        s.kick(id)
                    }
                }
                Confirm::Rotate(id) | Confirm::Delete(id) => {
                    let rotate = matches!(action, Confirm::Rotate(_));
                    self.notice = match self.app.change_room(id, rotate) {
                        Ok(()) => if rotate {
                            "Ключ заменён"
                        } else {
                            "Лобби удалено"
                        }
                        .into(),
                        Err(e) => e.to_string(),
                    };
                }
            }
            return true;
        }
        false
    }
    pub(super) fn dialogs(&mut self, ctx: &Context) {
        if let Some(work) = &self.app.work {
            let mut cancel = false;
            let r = Modal::new("wait".into()).frame(panel(28)).show(ctx, |ui| {
                ui.set_width(340.);
                ui.vertical_centered(|ui| {
                    ui.spinner();
                    ui.heading(work.label);
                    cancel = ui.button("Отмена").clicked();
                });
            });
            if r.should_close() || cancel {
                self.app.stop();
            }
            return;
        }
        let Some(d) = self.dialog.take() else { return };
        let mut done = false;
        let id = Id::new(("dialog", std::mem::discriminant(&d)));
        let r = Modal::new(id)
            .area(
                Modal::default_area(id)
                    .fade_in(false)
                    .default_height(ctx.screen_rect().height() - 26.),
            )
            .frame(panel(24))
            .show(ctx, |ui| {
                ui.set_width(464.);
                ui.set_max_height(ctx.screen_rect().height() - 76.);
                ui.spacing_mut().item_spacing.y = 9.;
                ScrollArea::vertical().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match &d {
                        Dialog::Safety => {
                            ui.heading("Безопасность");
                            warn(ui, &self.app.config.warning());
                            for s in SAFETY {
                                ui.label(*s);
                            }
                        }
                        Dialog::Host(old) => self.host_dialog(ui, old),
                        Dialog::Join(room) => self.join_dialog(ui, room),
                        Dialog::Confirm(a) => done = self.confirm(ui, a),
                    }
                    if !self.notice.is_empty() && !done {
                        ui.colored_label(GOLD, &self.notice);
                    }
                    let dismiss = if matches!(d, Dialog::Safety) {
                        "Понятно"
                    } else {
                        "Отмена"
                    };
                    if ui.button(dismiss).clicked() {
                        done = true;
                        self.notice.clear();
                    }
                });
            });
        if !done && !r.should_close() {
            self.dialog = Some(d)
        } else {
            self.form = Form::default();
        }
    }
}

const SAFETY: &[&str] = &[
    "RunePort передаёт трафик выбранного порта по зашифрованному каналу. При прямой связи участники могут видеть IP друг друга.",
    "В Foundry откройте Setup → Configuration. Снимите флажок Enable UPnP, сохраните настройки и перезапустите Foundry. Удалите старый проброс порта на роутере.",
    "Проверьте входящие правила брандмауэра Windows для IPv4 и IPv6. RunePort не меняет эти правила.",
    "Задайте отдельные пароли администратора и игроков. При утечке ключа остановите лобби и замените ключ.",
];

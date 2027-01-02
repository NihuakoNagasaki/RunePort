use super::*;
impl View {
    pub(super) fn settings(&mut self, ui: &mut Ui) {
        let enabled = self.app.session.is_none();
        panel(22).show(ui,|ui|{
 ui.set_width(ui.available_width());ui.heading("Профиль");
 if !enabled{muted(ui,"Завершите сеанс, чтобы изменить настройки.")}
 ui.add_enabled_ui(enabled,|ui|{
 let half=(ui.available_width()-12.)/2.;
 ui.horizontal(|ui|{
 field(ui,"Имя в лобби",&mut self.prefs.user,"Имя",false,half);
 field(ui,"Порт Foundry по умолчанию",&mut self.default_port,"30000",false,half);
 });
 ui.checkbox(&mut self.prefs.tray,"При закрытии окна оставлять активный сеанс в трее");
 });
 ui.separator();ui.heading("Безопасность и сеть");
 warn(ui,&self.app.config.warning());
 ui.horizontal_wrapped(|ui|{
 if ui.button("Как защитить сервер").clicked(){self.dialog=Some(Dialog::Safety);}
 if ui.button("Проверить настройки Foundry").clicked(){self.app.config=Config::read();self.notice=format!("Настройки проверены. Порт Foundry — {}",self.app.config.port);}
 });
 CollapsingHeader::new("Свой ретранслятор iroh").default_open(!self.prefs.relay.is_empty()).show(ui,|ui|{
 ui.add_enabled_ui(enabled,|ui|{field(ui,"Адрес HTTPS",&mut self.prefs.relay,"По умолчанию используются публичные узлы iroh",false,ui.available_width());});
 muted(ui,"Укажите одинаковый адрес у ведущего и игроков. Для возврата к публичным узлам очистите поле.");
 });
 ui.separator();muted(ui,concat!("Профиль и ключи защищены учётной записью Windows. RunePort ", env!("CARGO_PKG_VERSION"), " · Rust · x64"));
 if ui.add_enabled_ui(enabled,|ui|primary(ui,"Сохранить")).inner{
 self.prefs.foundry_port=self.default_port.trim().parse().unwrap_or(0);
 let mut profile=self.app.profile.clone();profile.prefs=self.prefs.clone();
 self.notice=match self.app.save(profile){Ok(())=>"Настройки сохранены".into(),Err(e)=>e.to_string()};
 }
 });
    }
}

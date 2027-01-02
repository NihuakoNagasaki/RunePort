use eframe::egui::*;
pub const BG: Color32 = Color32::from_rgb(16, 20, 27);
pub const PANEL: Color32 = Color32::from_rgb(24, 30, 40);
pub const LINE: Color32 = Color32::from_rgb(44, 52, 64);
pub const FAINT: Color32 = Color32::from_rgb(160, 172, 191);
pub const TEXT: Color32 = Color32::from_rgb(242, 241, 236);
pub const GOLD: Color32 = Color32::from_rgb(244, 197, 120);
pub const MINT: Color32 = Color32::from_rgb(131, 217, 182);
pub const RED: Color32 = Color32::from_rgb(255, 165, 154);
pub const BROWN: Color32 = Color32::from_rgb(49, 43, 35);
pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let win = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into()))
        .join("Fonts");
    for (name, file) in [
        ("body", "segoeui.ttf"),
        ("bold", "seguisb.ttf"),
        ("serif", "georgia.ttf"),
        ("brand", "georgiab.ttf"),
        ("icons", "segmdl2.ttf"),
    ] {
        let mut list = fonts.families[&FontFamily::Proportional].clone();
        if let Ok(data) = std::fs::read(win.join(file)) {
            fonts
                .font_data
                .insert(name.into(), FontData::from_owned(data).into());
            list.insert(0, name.into());
        }
        if name == "body" {
            fonts
                .families
                .insert(FontFamily::Proportional, list.clone());
        }
        fonts.families.insert(FontFamily::Name(name.into()), list);
    }
    ctx.set_fonts(fonts);
    let mut s = Style::default();
    s.visuals = Visuals::dark();
    s.visuals.panel_fill = BG;
    s.visuals.window_fill = PANEL;
    s.visuals.extreme_bg_color = BG;
    s.visuals.override_text_color = Some(TEXT);
    s.visuals.selection.bg_fill = Color32::from_rgb(112, 84, 48);
    s.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(35, 43, 56);
    s.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(48, 58, 75);
    for w in [
        &mut s.visuals.widgets.inactive,
        &mut s.visuals.widgets.noninteractive,
    ] {
        w.bg_stroke = Stroke::new(1_f32, Color32::from_rgb(60, 70, 85));
        w.corner_radius = 8.into();
    }
    s.visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, GOLD);
    s.visuals.widgets.active.bg_stroke = Stroke::new(1_f32, GOLD);
    s.visuals.interact_cursor = Some(CursorIcon::PointingHand);
    s.spacing.item_spacing = vec2(10., 12.);
    s.spacing.button_padding = vec2(14., 8.);
    s.spacing.interact_size.y = 36.;
    s.text_styles
        .insert(TextStyle::Body, FontId::proportional(14.));
    s.text_styles.insert(TextStyle::Button, font("bold", 14.));
    s.text_styles.insert(TextStyle::Heading, font("bold", 19.));
    ctx.set_style(s);
}
pub fn font(f: &str, size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(f.into()))
}
pub fn title(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).font(font("bold", size)).color(TEXT)
}
pub fn icon(ch: char, size: f32) -> RichText {
    RichText::new(ch).font(font("icons", size)).color(GOLD)
}
pub fn panel(pad: i8) -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(14)
        .inner_margin(pad)
}
pub fn primary(ui: &mut Ui, label: &str) -> bool {
    let b = Button::new(title(label, 14.).color(BG))
        .min_size(vec2(0., 40.))
        .fill(GOLD)
        .corner_radius(8)
        .stroke(Stroke::NONE);
    ui.add_enabled(!label.is_empty(), b).clicked()
}
pub fn field(
    ui: &mut Ui,
    name: &str,
    text: &mut String,
    hint: &str,
    secret: bool,
    width: f32,
) -> Response {
    ui.vertical(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 5.;
        ui.label(title(name, 13.).color(Color32::from_rgb(200, 209, 221)));
        let response = ui.add_sized(
            [width, 40.],
            TextEdit::singleline(text)
                .margin(Margin::symmetric(12, 9))
                .password(secret)
                .hint_text(RichText::new(hint).color(FAINT))
                .char_limit(if secret { 128 } else { 512 }),
        );
        // egui 0.32 records unmasked text for Undo even in password mode.
        if secret && let Some(mut state) = TextEdit::load_state(ui.ctx(), response.id) {
            state.clear_undoer();
            state.store(ui.ctx(), response.id);
        }
        response
    })
    .inner
}
pub fn art(ctx: &Context, key: &str, data: &[u8]) -> TextureHandle {
    let img = image::load_from_memory(data).unwrap().to_rgba8();
    ctx.load_texture(
        key,
        ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            img.as_raw(),
        ),
        TextureOptions::LINEAR,
    )
}
pub fn right(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), add);
}
pub fn muted(ui: &mut Ui, s: impl Into<String>) {
    ui.label(RichText::new(s).color(FAINT));
}
pub fn warn(ui: &mut Ui, s: &str) {
    if !s.is_empty() {
        Frame::new()
            .fill(BROWN)
            .corner_radius(9)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(s).color(GOLD));
            });
    }
}

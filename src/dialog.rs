use eframe::egui::{self, Color32};

pub fn window(ctx: &egui::Context, title: &'static str) -> egui::Window<'static> {
    let available = ctx.screen_rect();
    let size = egui::vec2(520.0, 325.0).min(available.size() - egui::vec2(30.0, 65.0));
    egui::Window::new(title)
        .id(egui::Id::new(("editor window", title)))
        .default_pos(available.center() - (size + egui::vec2(0.0, 32.0)) * 0.5)
        .default_size(size)
        .min_size(egui::vec2(300.0, 180.0))
        .max_size(available.size() - egui::vec2(20.0, 50.0))
        .movable(true)
        .resizable(true)
        .collapsible(false)
}

pub fn controls(ui: &mut egui::Ui) {
    let dark = ui.visuals().dark_mode;
    let border = if dark {
        Color32::from_rgb(99, 129, 157)
    } else {
        Color32::from_rgb(134, 157, 183)
    };
    let visuals = ui.visuals_mut();
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.bg_stroke = egui::Stroke::new(1.0_f32, border);
    }
    let spacing = ui.spacing_mut();
    spacing.scroll.floating = false;
    spacing.interact_size.y = 24.0;
}

pub fn context_menu_style(ui: &mut egui::Ui) {
    let style = ui.style_mut();
    style.spacing.interact_size.y = 22.0;
    style.spacing.item_spacing.y = 0.0;
    style.spacing.button_padding.x = 8.0;

    let visuals = &mut style.visuals;
    let dark = visuals.dark_mode;
    for (widget, fill) in [
        (&mut visuals.widgets.inactive, Color32::TRANSPARENT),
        (
            &mut visuals.widgets.hovered,
            Color32::from_gray(if dark { 67 } else { 224 }),
        ),
        (
            &mut visuals.widgets.active,
            Color32::from_gray(if dark { 82 } else { 208 }),
        ),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_stroke = egui::Stroke::NONE;
        widget.corner_radius = egui::CornerRadius::same(2);
        widget.expansion = 0.0;
    }
}

pub fn scroll<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) {
    let height = (ui.available_height() - 44.0).max(50.0);
    scroll_area(
        ui,
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(height),
        content,
    );
}

pub fn scroll_area<R>(
    ui: &mut egui::Ui,
    area: egui::ScrollArea,
    content: impl FnOnce(&mut egui::Ui) -> R,
) {
    let original = ui.style().clone();
    let dark = ui.visuals().dark_mode;
    let style = ui.style_mut();
    style.spacing.scroll.floating = false;
    style.spacing.scroll.foreground_color = false;
    let visuals = &mut style.visuals;
    visuals.widgets.inactive.bg_fill = Color32::from_gray(if dark { 125 } else { 155 });
    visuals.widgets.hovered.bg_fill = Color32::from_gray(if dark { 150 } else { 137 });
    visuals.widgets.active.bg_fill = Color32::from_gray(if dark { 164 } else { 120 });
    area.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show(ui, |child| {
            child.set_style(original.clone());
            content(child);
        });
    ui.set_style(original);
}

pub fn footer(ui: &mut egui::Ui, apply: Option<bool>) -> Option<bool> {
    ui.add_space(6.0);
    ui.separator();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let close = ui.button("Close").clicked();
        if apply.is_some_and(|enabled| ui.add_enabled(enabled, egui::Button::new("OK")).clicked()) {
            Some(true)
        } else if close {
            Some(false)
        } else {
            None
        }
    })
    .inner
}

pub fn tab(ui: &mut egui::Ui, active: &mut bool, page: bool, label: &str) {
    if ui
        .add(egui::Button::new(label).selected(*active == page))
        .clicked()
    {
        *active = page;
    }
}

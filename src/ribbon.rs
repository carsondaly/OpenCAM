use eframe::egui::{self, Color32};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Import,
    New,
    Open,
    Save,
    Demo,
    NewSetup,
    EditSetup,
    Nesting,
    Profile,
    Auto,
    Simulate,
    MachineView,
    StepView,
    Face,
    Edge,
    Fit,
    Stock,
    Rapids,
    Tools,
    Machines,
    Posts,
    Post,
}
use Command::*;

pub const GROUPS: &[(&str, &[Command])] = &[
    ("FILE", &[Import, New, Open, Save, Demo]),
    ("SETUP", &[NewSetup, EditSetup, Nesting]),
    ("TOOLPATH", &[Profile, Auto]),
    ("SIMULATION", &[Simulate, MachineView, StepView]),
    ("INSPECT", &[Face, Edge, Fit, Stock, Rapids]),
    ("LIBRARIES", &[Tools, Machines, Posts]),
    ("OUTPUT", &[Post]),
];

impl Command {
    fn appearance(self) -> (&'static str, &'static str) {
        match self {
            Import => ("Import", "import"),
            New => ("New", "open"),
            Open => ("Open", "open"),
            Save => ("Save Setup", "save"),
            Demo => ("Demo", "demo"),
            NewSetup => ("New Setup", "setup"),
            EditSetup => ("Edit Setup", "edit"),
            Nesting => ("Nesting", "stock"),
            Profile => ("Profile", "profile"),
            Auto => ("Auto Generate Toolpaths", "profile"),
            Simulate => ("Simulate", "play"),
            MachineView => ("With Machine", "machine"),
            StepView => ("STEP View", "model"),
            Face => ("Face", "face"),
            Edge => ("Edge", "edge"),
            Fit => ("Fit", "fit"),
            Stock => ("Stock", "stock"),
            Rapids => ("Show Rapids", "play"),
            Tools => ("Tools", "tools"),
            Machines => ("Machines", "machine"),
            Posts => ("Posts", "csv"),
            Post => ("Post Process", "csv"),
        }
    }
    pub fn label(self) -> &'static str {
        self.appearance().0
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub header: Color32,
    pub ribbon: Color32,
    pub panel: Color32,
    pub icon: Color32,
    pub hover: Color32,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let rgb = Color32::from_rgb;
        if dark {
            Self {
                header: rgb(38, 55, 73),
                ribbon: rgb(33, 47, 64),
                panel: rgb(29, 42, 58),
                icon: rgb(196, 215, 235),
                hover: rgb(49, 76, 102),
            }
        } else {
            Self {
                header: rgb(229, 236, 243),
                ribbon: rgb(244, 247, 250),
                panel: rgb(248, 250, 252),
                icon: rgb(53, 77, 101),
                hover: rgb(222, 237, 250),
            }
        }
    }
}

pub fn frame(fill: Color32, x: i8, y: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(x, y))
}

pub fn load_ui_font(ctx: &egui::Context) {
    // Use the same system font as the Qt prototype when it is installed.
    let Some(windows) = std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot"))
    else {
        return;
    };
    let font_path = std::path::PathBuf::from(windows)
        .join("Fonts")
        .join("segoeui.ttf");
    let Ok(font) = std::fs::read(font_path) else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    let name = "Segoe UI";
    fonts
        .font_data
        .insert(name.into(), egui::FontData::from_owned(font).into());
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, name.into());
    ctx.set_fonts(fonts);
}

pub fn set_theme(ctx: &egui::Context, dark: bool) {
    let palette = Palette::new(dark);
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = palette.panel;
    visuals.window_fill = palette.panel;
    visuals.override_text_color = Some(if dark {
        Color32::from_rgb(225, 235, 247)
    } else {
        Color32::from_rgb(20, 48, 79)
    });
    visuals.selection.bg_fill = palette.hover;
    visuals.widgets.inactive.weak_bg_fill = palette.panel;
    visuals.widgets.hovered.weak_bg_fill = palette.hover;
    if dark {
        for widget in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.noninteractive,
        ] {
            widget.bg_fill = palette.header;
            widget.weak_bg_fill = palette.header;
            widget.bg_stroke = egui::Stroke::new(1.0_f32, Color32::from_rgb(60, 83, 106));
        }
    }
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        // Match the prototype's 12 px control text and its 21 px headings.
        for (text_style, size) in [
            (egui::TextStyle::Body, 12.0),
            (egui::TextStyle::Button, 12.0),
            (egui::TextStyle::Heading, 21.0),
        ] {
            style
                .text_styles
                .insert(text_style, egui::FontId::proportional(size));
        }
    });
}

pub fn tile_width(ui: &egui::Ui, command: Command) -> f32 {
    let text = ui.painter().layout_no_wrap(
        command.label().into(),
        egui::FontId::proportional(12.0),
        Color32::WHITE,
    );
    (text.size().x + 18.0).max(48.0)
}

pub fn tile(
    ui: &mut egui::Ui,
    command: Command,
    palette: Palette,
    enabled: bool,
    active: bool,
) -> bool {
    let (label, icon) = command.appearance();
    ui.add_enabled_ui(enabled, |ui| {
        let font = egui::FontId::proportional(12.0);
        let color = if enabled {
            palette.icon
        } else {
            ui.visuals().weak_text_color()
        };
        let text_color = if enabled {
            ui.visuals().text_color()
        } else {
            color
        };
        let text = ui.painter().layout_no_wrap(label.into(), font, text_color);
        let width = (text.size().x + 18.0).max(48.0);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 49.0), egui::Sense::click());
        if enabled && (active || response.hovered() || response.has_focus()) {
            ui.painter().rect_filled(rect, 4, palette.hover);
        }
        crate::icons::paint(
            ui.painter(),
            icon,
            egui::pos2(rect.center().x - 12.0, rect.top() + 4.0),
            color,
            enabled,
        );
        ui.painter().galley(
            egui::pos2(rect.center().x - text.size().x * 0.5, rect.top() + 30.0),
            text,
            text_color,
        );
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
        response.clicked()
    })
    .inner
}

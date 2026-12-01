use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Machine {
    #[serde(default)]
    pub retired: bool,
    pub name: String,
    pub rapid: f64,
    #[serde(default)]
    pub four_axis: bool,
    #[serde(default)]
    pub post: Post,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Post {
    #[default]
    #[serde(alias = "MachReview")]
    Mach4,
    // Keep the old serialized value available for upgrading existing machines.
    #[serde(rename = "Review")]
    MachReview,
}

impl Post {
    pub const ALL: &'static [Self] = &[Self::Mach4, Self::MachReview];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mach4 => "Mach 4",
            Self::MachReview => "Mach review",
        }
    }
}

impl Machine {
    pub fn rotary_default() -> Self {
        Self {
            name: "Generic 4-axis tube".into(),
            rapid: 2000.0,
            four_axis: true,
            post: Post::default(),
            retired: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Tool {
    #[serde(default)]
    pub retired: bool,
    pub name: String,
    pub diameter: f64,
    pub presets: Vec<Preset>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Preset {
    #[serde(default)]
    pub retired: bool,
    pub name: String,
    pub feed: f64,
    pub height: f64,
    pub clearance: f64,
    #[serde(default)]
    pub leads: crate::cam::Leads,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            retired: false,
            name: "Default".into(),
            feed: 600.0,
            height: 1.5,
            clearance: 12.7,
            leads: Default::default(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct ImportedPost {
    name: String,
    filename: String,
    source: String,
}

impl ImportedPost {
    fn read(path: &std::path::Path) -> Result<Self, String> {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cps"))
        {
            return Err("Select a .cps post processor file.".into());
        }
        let filename = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let source = std::fs::read_to_string(path)
            .map_err(|error| format!("Could not read {filename}: {error}"))?;
        if source.trim_start_matches('\u{feff}').trim().is_empty() {
            return Err("The post processor file is empty.".into());
        }
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            name,
            filename,
            source,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Libraries {
    pub tube: Vec<Machine>,
    pub sheet: Vec<Machine>,
    pub tools: Vec<Tool>,
    imported_posts: Vec<ImportedPost>,
}

impl Default for Libraries {
    fn default() -> Self {
        Self {
            tube: vec![
                Machine {
                    name: "Generic 3-axis round tube".into(),
                    rapid: 2000.0,
                    four_axis: false,
                    post: Post::default(),
                    retired: false,
                },
                Machine::rotary_default(),
            ],
            sheet: vec![Machine {
                name: "Generic plasma table".into(),
                rapid: 2000.0,
                four_axis: false,
                post: Post::default(),
                retired: false,
            }],
            imported_posts: Vec::new(),
            tools: vec![Tool {
                name: "Default nozzle".into(),
                diameter: 1.27,
                retired: false,
                presets: vec![Preset::default()],
            }],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Tools,
    Machines,
    Posts,
}

pub struct Editor {
    pub page: Page,
    pub draft: Libraries,
    item: usize,
    preset: usize,
    post_error: Option<String>,
}

impl Editor {
    pub fn new(page: Page, libraries: &Libraries) -> Self {
        Self {
            page,
            draft: libraries.clone(),
            item: 0,
            preset: 0,
            post_error: None,
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        sheet: bool,
        inches: bool,
        assigned: &[usize],
    ) -> Option<bool> {
        let mut open = true;
        let mut action = None;
        let libraries = &mut self.draft;
        let (factor, unit) = if inches { (25.4, "in") } else { (1.0, "mm") };
        let title = match self.page {
            Page::Tools => "Tool Library",
            Page::Machines => "Machine Library",
            Page::Posts => "Post Library",
        };
        crate::dialog::window(ctx, title)
            .open(&mut open)
            .show(ctx, |ui| {
                crate::dialog::controls(ui);
                crate::dialog::scroll(ui, |ui| match self.page {
                    Page::Tools => {
                        if ui.button("New Tool").clicked() {
                            libraries.tools.push(Tool {
                                name: format!("Nozzle {}", libraries.tools.len() + 1),
                                diameter: 1.27,
                                retired: false,
                                presets: vec![Preset::default()],
                            });
                            self.item = libraries.tools.len() - 1;
                            self.preset = 0;
                        }
                        ui.horizontal_top(|ui| {
                            let rows = libraries
                                .tools
                                .iter()
                                .enumerate()
                                .filter(|(_, tool)| !tool.retired)
                                .map(|(index, tool)| (index, tool.name.as_str()))
                                .collect::<Vec<_>>();
                            let previous = self.item;
                            let action = rows_ui(ui, &rows, &mut self.item, assigned, 0);
                            match action {
                                Some((index, true)) => {
                                    let mut copy = libraries.tools[index].clone();
                                    copy.name = format!("{} (copy)", copy.name);
                                    self.item = libraries.tools.len();
                                    libraries.tools.push(copy);
                                }
                                Some((index, false)) => {
                                    libraries.tools[index].retired = true;
                                    if self.item == index {
                                        self.item = libraries
                                            .tools
                                            .iter()
                                            .position(|tool| !tool.retired)
                                            .unwrap();
                                    }
                                }
                                None => {}
                            }
                            if self.item != previous {
                                self.preset = 0;
                            }
                            ui.add_space(12.0);
                            let tool = &mut libraries.tools[self.item];
                            ui.vertical(|ui| {
                                ui.label("Name");
                                ui.text_edit_singleline(&mut tool.name);
                                dimension(ui, "Nozzle diameter", &mut tool.diameter, factor, unit);
                                ui.separator();
                                ui.strong("Material Presets");
                                ui.horizontal(|ui| {
                                    if ui.button("New Preset").clicked() {
                                        let preset = Preset {
                                            name: format!("Material {}", tool.presets.len() + 1),
                                            ..Preset::default()
                                        };
                                        tool.presets.push(preset);
                                        self.preset = tool.presets.len() - 1;
                                    }
                                    if ui.add_enabled(self.preset != 0, egui::Button::new("Delete Preset"))
                                        .on_disabled_hover_text("The default preset is used when no material preset is available.")
                                        .clicked()
                                    {
                                        // Preserve indices used by projects saved before this edit.
                                        tool.presets[self.preset].retired = true;
                                        self.preset = 0;
                                    }
                                });
                                egui::ComboBox::from_id_salt("preset editor")
                                    .selected_text(&tool.presets[self.preset].name)
                                    .show_ui(ui, |ui| {
                                        for (i, preset) in tool.presets.iter().enumerate().filter(|(_, p)| !p.retired) {
                                            ui.selectable_value(&mut self.preset, i, &preset.name);
                                        }
                                    });
                                let preset = &mut tool.presets[self.preset];
                                ui.label("Preset name");
                                ui.text_edit_singleline(&mut preset.name);
                                dimension(
                                    ui,
                                    "Cut feed",
                                    &mut preset.feed,
                                    factor,
                                    &format!("{unit}/min"),
                                );
                                dimension(ui, "Cut height", &mut preset.height, factor, unit);
                                dimension(
                                    ui,
                                    "Retract height",
                                    &mut preset.clearance,
                                    factor,
                                    unit,
                                );
                                crate::lead_controls(
                                    ui,
                                    "Lead-in",
                                    &mut preset.leads.entry,
                                    factor,
                                    unit,
                                    true,
                                );
                                crate::lead_controls(
                                    ui,
                                    "Lead-out",
                                    &mut preset.leads.exit,
                                    factor,
                                    unit,
                                    true,
                                );
                            });
                        });
                    }
                    Page::Machines => {
                        let list = if sheet {
                            &mut libraries.sheet
                        } else {
                            &mut libraries.tube
                        };
                        if ui.button("New Machine").clicked() {
                            list.push(Machine {
                                name: format!("Machine {}", list.len() + 1),
                                rapid: 2000.0,
                                four_axis: false,
                                post: Post::default(),
                                retired: false,
                            });
                            self.item = list.len() - 1;
                        }
                        ui.horizontal_top(|ui| {
                            let rows = list
                                .iter()
                                .enumerate()
                                .filter(|(_, machine)| !machine.retired)
                                .map(|(index, machine)| (index, machine.name.as_str()))
                                .collect::<Vec<_>>();
                            match rows_ui(ui, &rows, &mut self.item, assigned, 0) {
                                Some((index, true)) => {
                                    let mut copy = list[index].clone();
                                    copy.name = format!("{} (copy)", copy.name);
                                    self.item = list.len();
                                    list.push(copy);
                                }
                                Some((index, false)) => {
                                    list[index].retired = true;
                                    if self.item == index {
                                        self.item = list
                                            .iter()
                                            .position(|machine| !machine.retired)
                                            .unwrap();
                                    }
                                }
                                None => {}
                            }
                            ui.add_space(12.0);
                            let machine = &mut list[self.item];
                            ui.vertical(|ui| {
                                ui.text_edit_singleline(&mut machine.name);
                                dimension(
                                    ui,
                                    "Rapid speed",
                                    &mut machine.rapid,
                                    factor,
                                    &format!("{unit}/min"),
                                );
                                ui.label("Kinematics");
                                const ROUND_TUBE: &str = "3-axis rotary (X/Z/A)";
                                const FOUR_AXIS: &str = "4-axis rotary (X/Y/Z/A)";
                                if sheet {
                                    ui.label("3-axis sheet (X/Y/Z)");
                                } else {
                                    egui::ComboBox::from_id_salt("machine kinematics")
                                        .selected_text(if machine.four_axis { FOUR_AXIS } else { ROUND_TUBE })
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(&mut machine.four_axis, false, ROUND_TUBE);
                                            ui.selectable_value(&mut machine.four_axis, true, FOUR_AXIS);
                                        });
                                }
                                ui.label("Post processor");
                                egui::ComboBox::from_id_salt("machine post")
                                    .selected_text(machine.post.label())
                                    .show_ui(ui, |ui| {
                                        for &post in Post::ALL {
                                            ui.selectable_value(&mut machine.post, post, post.label());
                                        }
                                    });
                            });
                        });
                    }
                    Page::Posts => {
                        if ui.button("Import").clicked() {
                            self.post_error = None;
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Post processor", &["cps"])
                                .pick_file()
                            {
                                match ImportedPost::read(&path) {
                                    Ok(post) => {
                                        libraries.imported_posts.push(post);
                                        self.item = libraries.imported_posts.len() + Post::ALL.len() - 1;
                                    }
                                    Err(error) => self.post_error = Some(error),
                                }
                            }
                        }
                        if let Some(error) = &self.post_error {
                            ui.label(error);
                        }
                        ui.horizontal_top(|ui| {
                            let rows: Vec<_> = Post::ALL.iter().enumerate().map(|(i, post)| (i, post.label()))
                                .chain(libraries.imported_posts.iter().enumerate()
                                    .map(|(i, post)| (i + Post::ALL.len(), post.name.as_str())))
                                .collect();
                            match rows_ui(ui, &rows, &mut self.item, &[], Post::ALL.len()) {
                                None => {}
                                Some((index, true)) => {
                                    let mut copy = libraries.imported_posts[index - Post::ALL.len()].clone();
                                    copy.name = format!("{} (copy)", copy.name);
                                    libraries.imported_posts.push(copy);
                                    self.item = libraries.imported_posts.len() + Post::ALL.len() - 1;
                                }
                                Some((index, false)) => {
                                    libraries.imported_posts.remove(index - Post::ALL.len());
                                    if self.item >= index {
                                        self.item -= 1;
                                    }
                                }
                            }
                            ui.add_space(12.0);
                            ui.vertical(|ui| {
                                if let Some(post) = Post::ALL.get(self.item) {
                                    ui.strong(post.label());
                                    ui.label(match post {
                                        Post::Mach4 => "Mach 4 plasma .tap post with M3/M5 torch commands.",
                                        Post::MachReview => "Built-in .tap post for offline review.",
                                    });
                                } else {
                                    let post = &mut libraries.imported_posts[self.item - Post::ALL.len()];
                                    ui.label("Name");
                                    ui.text_edit_singleline(&mut post.name);
                                    ui.label(&post.filename);
                                    ui.weak("Stored in the library. CPS execution is unavailable.");
                                }
                            });
                        });
                    }
                });
                action = crate::dialog::footer(ui, Some(true));
            });
        if open {
            action
        } else {
            Some(false)
        }
    }
}

// Keep unused slots so older saved setups do not acquire a different library entry.
fn rows_ui(
    ui: &mut egui::Ui,
    rows: &[(usize, &str)],
    selected: &mut usize,
    assigned: &[usize],
    read_only_count: usize,
) -> Option<(usize, bool)> {
    let mut action = None;
    if !rows.iter().any(|&(index, _)| index == *selected) {
        *selected = rows[0].0;
    }
    ui.vertical(|ui| {
        ui.set_min_width(155.0);
        for &(index, name) in rows {
            let row = ui.selectable_label(*selected == index, name);
            if row.clicked() {
                *selected = index;
            }
            if index < read_only_count {
                continue;
            }
            row.context_menu(|ui| {
                crate::dialog::context_menu_style(ui);
                if ui.button("Duplicate").clicked() {
                    action = Some((index, true));
                    ui.close_menu();
                }
                let reason = if rows.len() == 1 {
                    Some("Keep at least one library entry.")
                } else if assigned.contains(&index) {
                    Some("This entry is assigned to a setup.")
                } else {
                    None
                };
                let delete = ui.add_enabled(reason.is_none(), egui::Button::new("Delete"));
                let delete = if let Some(reason) = reason {
                    delete.on_disabled_hover_text(reason)
                } else {
                    delete
                };
                if delete.clicked() {
                    action = Some((index, false));
                    ui.close_menu();
                }
            });
        }
    });
    action
}

fn dimension(ui: &mut egui::Ui, name: &str, value: &mut f64, factor: f64, unit: &str) {
    let mut displayed = *value / factor;
    ui.horizontal(|ui| {
        ui.label(name);
        if ui
            .add(
                egui::DragValue::new(&mut displayed)
                    .range(0.001..=100_000.0 / factor)
                    .speed(0.01)
                    .suffix(format!(" {unit}")),
            )
            .changed()
        {
            *value = displayed * factor;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_post_upgrades_legacy_values_and_preserves_new_review_choices() {
        let legacy: Machine =
            ron::from_str(r#"(name:"Legacy",rapid:2000.0,post:MachReview)"#).unwrap();
        assert!(legacy.post == Post::Mach4);
        let mut machine = Machine::rotary_default();
        assert!(machine.post == Post::Mach4);
        machine.post = Post::MachReview;
        let restored: Machine = ron::from_str(&ron::to_string(&machine).unwrap()).unwrap();
        assert!(restored.post == Post::MachReview);
    }
}

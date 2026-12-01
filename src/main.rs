#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cam;
mod cylinder_mesh;
mod dialog;
mod geometry;
mod gpu_surface;
mod icons;
mod library;
mod nesting;
mod ribbon;
mod surface_view;
mod updates;
mod viewport;

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use cam::{Program, Setup};
use eframe::egui;
use geometry::Model;
use ribbon::{Command, GROUPS};
use serde::{Deserialize, Serialize};
use viewport::Camera;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn icon() -> Option<egui::IconData> {
    let logo = include_bytes!("../assets/opencam.png");
    let mut reader = png::Decoder::new(Cursor::new(logo)).read_info().ok()?;
    let mut rgba = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut rgba).ok()?;
    if frame.color_type != png::ColorType::Rgba || frame.bit_depth != png::BitDepth::Eight {
        return None;
    }
    rgba.truncate(frame.buffer_size());
    Some(egui::IconData {
        rgba,
        width: frame.width,
        height: frame.height,
    })
}

fn main() -> eframe::Result {
    let mut window = egui::ViewportBuilder::default()
        .with_inner_size([1150.0, 740.0])
        .with_min_inner_size([700.0, 450.0])
        .with_title(format!("OpenCAM {VERSION}"));
    if let Some(icon) = icon() {
        window = window.with_icon(icon);
    }
    eframe::run_native(
        "OpenCAM",
        eframe::NativeOptions {
            viewport: window,
            depth_buffer: 24,
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(OpenCam::new(cc)))),
    )
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Workspace {
    #[default]
    Tube,
    Sheet,
}

impl Workspace {
    fn name(self) -> &'static str {
        match self {
            Self::Tube => "Tube & Structural",
            Self::Sheet => "Sheet",
        }
    }
}

fn demo_source(workspace: Workspace) -> (&'static str, &'static [u8]) {
    match workspace {
        Workspace::Tube => (
            "demo-round.step",
            include_bytes!("../assets/demo-round.step"),
        ),
        Workspace::Sheet => (
            "demo-sheet.step",
            include_bytes!("../assets/demo-sheet.step"),
        ),
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    dark: bool,
    inches: bool,
    demo: bool,
    check_updates: bool,
    libraries: library::Libraries,
    hidden: std::collections::BTreeSet<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: false,
            inches: true,
            demo: false,
            check_updates: true,
            libraries: Default::default(),
            hidden: Default::default(),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct PostFields {
    name: String,
    comments: String,
}

impl PostFields {
    fn filename(&self, fallback: &str) -> String {
        let name = self.name.trim();
        let name = match name.rsplit_once('.') {
            Some((stem, extension)) if extension.eq_ignore_ascii_case("tap") => stem,
            _ => name,
        };
        let safe: String = name
            .chars()
            .map(|ch| {
                if ch.is_control() || r#"<>:"/\|?*"#.contains(ch) {
                    '_'
                } else {
                    ch
                }
            })
            .collect();
        let stem = safe.trim().trim_end_matches(['.', ' ']);
        if stem.is_empty() {
            return fallback.into();
        }
        let base = stem
            .split('.')
            .next()
            .unwrap()
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].iter().any(|prefix| {
                base.strip_prefix(prefix)
                    .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
            });
        if reserved {
            format!("_{stem}.tap")
        } else {
            format!("{stem}.tap")
        }
    }

    fn insert_header(&self, program: &mut String) {
        let mut header = String::new();
        for line in std::iter::once(self.name.as_str()).chain(self.comments.lines()) {
            if line.trim().is_empty() {
                continue;
            }
            header.push('(');
            header.extend(line.trim().chars().map(|ch| match ch {
                '(' => '[',
                ')' => ']',
                ch if ch.is_control() => ' ',
                ch => ch,
            }));
            header.push_str(")\n");
        }
        program.insert_str(0, &header);
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum SetupTab {
    #[default]
    Setup,
    Stock,
    Post,
}

#[derive(Default)]
struct Project {
    model: Option<std::sync::Arc<Model>>,
    components: Vec<std::sync::Arc<Model>>,
    setup: Option<Setup>,
    program: Option<Program>,
    setup_number: usize,
    last_setup_number: usize,
    inactive_setups: Vec<(usize, Setup, Option<Program>)>,
    post_fields: std::collections::BTreeMap<usize, PostFields>,
}

#[derive(Serialize, Deserialize)]
struct SavedSetup {
    source: PathBuf,
    #[serde(default)]
    components: Vec<PathBuf>,
    #[serde(default)]
    other_setups: Vec<(usize, Setup)>,
    #[serde(default)]
    setup_number: usize,
    #[serde(default)]
    last_setup_number: usize,
    workspace: Workspace,
    setup: Setup,
    #[serde(default)]
    post_fields: std::collections::BTreeMap<usize, PostFields>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    Component(usize),
    Setup,
    Toolpath(usize),
}

struct PendingImport {
    workspace: Workspace,
    append: bool,
    saved_setups: Option<SavedSetup>,
    receive: Receiver<Result<Project, String>>,
}

struct OpenCam {
    workspace: Workspace,
    tube: Project,
    sheet: Project,
    camera: Camera,
    gpu_surface: Option<std::sync::Arc<gpu_surface::GpuSurface>>,
    settings: Settings,
    preferences_open: bool,
    settings_draft: Option<Settings>,
    update_check: Option<Receiver<Option<semver::Version>>>,
    available_update: Option<semver::Version>,
    setup_draft: Option<Setup>,
    creating_setup: bool,
    nesting_order: Option<Vec<std::sync::Arc<Model>>>,
    toolbar_settings: bool,
    setup_tab: SetupTab,
    post_draft: Option<PostFields>,
    post_clipboard: Option<PostFields>,
    selection: Option<Selection>,
    status: String,
    simulating: bool,
    playback_time: f64,
    last_frame: Option<Instant>,
    show_rapids: bool,
    import: Option<PendingImport>,
    logo: Option<egui::TextureHandle>,
    profile: Option<(Program, Vec<bool>)>,
    profile_leads: cam::Leads,
    profile_focus: Option<usize>,
    library: Option<library::Editor>,
    setup_clipboard: Option<Setup>,
}

impl OpenCam {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, "settings"))
            .unwrap_or_default();
        if !settings
            .libraries
            .tube
            .iter()
            .any(|machine| machine.four_axis && !machine.retired)
        {
            settings
                .libraries
                .tube
                .push(library::Machine::rotary_default());
        }
        if let Some(enabled) = updates::installer_preference() {
            settings.check_updates = enabled;
        }
        let update_check = (settings.check_updates && !cfg!(test))
            .then(|| updates::check_in_background(cc.egui_ctx.clone()));
        ribbon::load_ui_font(&cc.egui_ctx);
        ribbon::set_theme(&cc.egui_ctx, settings.dark);
        Self {
            workspace: Workspace::Tube,
            tube: Project::default(),
            sheet: Project::default(),
            camera: Camera::default(),
            gpu_surface: cc
                .gl
                .as_ref()
                .and_then(|gl| gpu_surface::GpuSurface::new(gl).ok())
                .map(std::sync::Arc::new),
            settings,
            preferences_open: false,
            settings_draft: None,
            update_check,
            available_update: None,
            setup_draft: None,
            creating_setup: false,
            nesting_order: None,
            toolbar_settings: false,
            setup_tab: SetupTab::default(),
            post_draft: None,
            post_clipboard: None,
            selection: None,
            status: "Ready".into(),
            simulating: false,
            playback_time: 0.0,
            last_frame: None,
            show_rapids: true,
            import: None,
            profile: None,
            profile_leads: cam::Leads::default(),
            profile_focus: None,
            library: None,
            setup_clipboard: None,
            logo: icon().map(|icon| {
                cc.egui_ctx.load_texture(
                    "Open Kerf",
                    egui::ColorImage::from_rgba_unmultiplied(
                        [icon.width as usize, icon.height as usize],
                        &icon.rgba,
                    ),
                    Default::default(),
                )
            }),
        }
    }

    fn project(&self) -> &Project {
        match self.workspace {
            Workspace::Tube => &self.tube,
            Workspace::Sheet => &self.sheet,
        }
    }

    fn project_mut(&mut self) -> &mut Project {
        match self.workspace {
            Workspace::Tube => &mut self.tube,
            Workspace::Sheet => &mut self.sheet,
        }
    }

    fn open_step(&mut self, context: &egui::Context, append: bool) {
        let dialog = rfd::FileDialog::new().add_filter("STEP part", &["step", "stp"]);
        let paths = if append && self.workspace == Workspace::Tube {
            dialog.pick_files()
        } else {
            dialog.pick_file().map(|path| vec![path])
        };
        if let Some(paths) = paths {
            self.import_path(
                context,
                paths,
                self.workspace,
                None,
                append && self.workspace == Workspace::Tube,
            );
        }
    }

    fn import_path(
        &mut self,
        context: &egui::Context,
        paths: Vec<PathBuf>,
        workspace: Workspace,
        setup: Option<Setup>,
        append: bool,
    ) {
        let (send, receive) = mpsc::channel();
        let repaint = context.clone();
        let result = std::thread::Builder::new()
            .name("step-import".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(|| {
                    let mut cache = std::collections::HashMap::new();
                    let mut parts = Vec::with_capacity(paths.len());
                    for path in paths {
                        let model = match cache.entry(path) {
                            std::collections::hash_map::Entry::Occupied(entry) => {
                                std::sync::Arc::clone(entry.get())
                            }
                            std::collections::hash_map::Entry::Vacant(entry) => {
                                let model = Model::read(entry.key()).map_err(|error| {
                                    format!("{}: {error}", entry.key().display())
                                })?;
                                if workspace == Workspace::Tube {
                                    cam::rectangular_section(&model);
                                }
                                std::sync::Arc::clone(entry.insert(std::sync::Arc::new(model)))
                            }
                        };
                        parts.push(model);
                    }
                    let mut parts = parts.into_iter();
                    Ok(Project {
                        model: parts.next(),
                        components: parts.collect(),
                        setup,
                        ..Project::default()
                    })
                })
                .unwrap_or_else(|_| Err("The STEP geometry could not be tessellated.".into()));
                let _ = send.send(result);
                repaint.request_repaint();
            });
        match result {
            Ok(_) => {
                self.status = "Importing STEP part…".into();
                self.import = Some(PendingImport {
                    workspace,
                    append,
                    saved_setups: None,
                    receive,
                });
            }
            Err(error) => self.status = format!("Could not start the import: {error}"),
        }
    }

    fn poll_import(&mut self) {
        let Some(pending) = &self.import else { return };
        let workspace = pending.workspace;
        let append = pending.append;
        let result = match pending.receive.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The STEP import stopped unexpectedly.".into()),
        };
        let saved_setups = self.import.take().and_then(|pending| pending.saved_setups);
        match result {
            Ok(mut project) => {
                if let Some(saved) = saved_setups {
                    project.inactive_setups = saved
                        .other_setups
                        .into_iter()
                        .map(|(n, s)| (n, s, None))
                        .collect();
                    project.setup_number = saved.setup_number.max(1);
                    project.last_setup_number = saved.last_setup_number.max(project.setup_number);
                    project.post_fields = saved.post_fields;
                } else if project.setup.is_some() {
                    project.setup_number = 1;
                    project.last_setup_number = 1;
                }
                self.workspace = workspace;
                if append && self.project().model.is_some() {
                    let target = self.project_mut();
                    target
                        .components
                        .extend(project.model.into_iter().chain(project.components));
                    self.components_changed();
                    return;
                }
                let Some(model) = project.model.as_ref() else {
                    return;
                };
                self.status = format!("Loaded {}", model.name);
                if workspace == Workspace::Tube && Self::requires_four_axis(model) {
                    if let Some(setup) = &mut project.setup {
                        let machines = &self.settings.libraries.tube;
                        if machines
                            .get(setup.machine)
                            .is_some_and(|machine| !machine.retired && !machine.four_axis)
                        {
                            if let Some((index, machine)) = machines
                                .iter()
                                .enumerate()
                                .find(|(_, machine)| machine.four_axis && !machine.retired)
                            {
                                setup.machine = index;
                                setup.rapid = machine.rapid;
                            }
                        }
                    }
                }
                *self.project_mut() = project;
                self.selection = None;
                self.profile = None;
                self.reset_simulation();
                self.camera = Camera::default();
                if workspace == Workspace::Sheet {
                    self.camera.top();
                }
                if !self.project().components.is_empty() {
                    self.components_changed();
                }
            }
            Err(error) => self.status = error,
        }
    }

    fn open_demo(&mut self, ctx: &egui::Context) {
        let (name, source) = demo_source(self.workspace);
        let path = std::env::temp_dir()
            .join(format!("opencam-{VERSION}"))
            .join(name);
        let result = std::fs::create_dir_all(path.parent().unwrap())
            .and_then(|_| std::fs::write(&path, source));
        match result {
            Ok(()) => self.import_path(ctx, vec![path], self.workspace, None, false),
            Err(error) => self.status = format!("Could not open demo: {error}"),
        }
    }

    fn open_project(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("OpenCAM setup", &["ocam"])
            .pick_file()
        else {
            return;
        };
        let result = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| ron::from_str::<SavedSetup>(&text).map_err(|e| e.to_string()));
        match result {
            Ok(saved) => {
                self.import_path(
                    ctx,
                    std::iter::once(saved.source.clone())
                        .chain(saved.components.iter().cloned())
                        .collect(),
                    saved.workspace,
                    Some(saved.setup),
                    false,
                );
                if let Some(pending) = &mut self.import {
                    pending.saved_setups = Some(saved);
                }
            }
            Err(error) => self.status = format!("Open setup failed: {error}"),
        }
    }

    fn save_project(&mut self) {
        let project = self.project();
        let (Some(model), Some(setup)) = (&project.model, project.setup) else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("OpenCAM setup", &["ocam"])
            .set_file_name("setup.ocam")
            .save_file()
        else {
            return;
        };
        let saved = SavedSetup {
            source: model.path.clone(),
            components: project
                .components
                .iter()
                .map(|part| part.path.clone())
                .collect(),
            setup,
            other_setups: project
                .inactive_setups
                .iter()
                .map(|(number, setup, _)| (*number, *setup))
                .collect(),
            setup_number: project.setup_number,
            last_setup_number: project.last_setup_number,
            post_fields: project.post_fields.clone(),
            workspace: self.workspace,
        };
        self.status = match ron::to_string(&saved)
            .map_err(|e| e.to_string())
            .and_then(|text| std::fs::write(path, text).map_err(|e| e.to_string()))
        {
            Ok(()) => "Saved setup".into(),
            Err(error) => format!("Save setup failed: {error}"),
        };
    }

    fn components_changed(&mut self) {
        let project = self.project_mut();
        project.program = None;
        for (_, _, program) in &mut project.inactive_setups {
            *program = None;
        }
        self.close_properties();
        self.reset_simulation();
        self.camera.fit();
        if let Some(model) = &self.project().model {
            let extra = &self.project().components;
            let count = extra.len() + 1;
            let length = nesting::layout(model, extra).length_mm;
            let overflow = self
                .project()
                .setup
                .is_some_and(|setup| length > setup.x_mm as f32);
            self.status = format!(
                "{count} component(s) · {length:.1} mm{}",
                if overflow {
                    " · exceeds stock length"
                } else {
                    ""
                }
            );
        } else {
            self.status = "No components".into();
        }
    }

    fn reset_simulation(&mut self) {
        self.simulating = false;
        self.playback_time = 0.0;
        self.last_frame = None;
    }

    fn library_entries_available(&self, setup: Setup) -> bool {
        let libraries = &self.settings.libraries;
        let machines = if self.workspace == Workspace::Sheet {
            &libraries.sheet
        } else {
            &libraries.tube
        };
        machines
            .get(setup.machine)
            .is_some_and(|machine| !machine.retired)
            && libraries
                .tools
                .get(setup.tool)
                .is_some_and(|tool| !tool.retired)
    }

    fn requires_four_axis(model: &Model) -> bool {
        cam::rectangular_section(model).is_some()
            || model
                .structural_section
                .as_ref()
                .is_some_and(cam::supports_structural_ends)
    }

    fn plan(
        &self,
        setup: Setup,
        selected: Option<&[bool]>,
        preview: bool,
    ) -> Result<Program, String> {
        let project = self.project();
        let model = project.model.as_ref().ok_or("Import a model first.")?;
        if self.workspace == Workspace::Tube
            && Self::requires_four_axis(model)
            && self
                .settings
                .libraries
                .tube
                .get(setup.machine)
                .is_none_or(|machine| !machine.four_axis)
        {
            return Err("Choose a four-axis machine in Setup.".into());
        }
        if self.workspace == Workspace::Tube
            && !project.components.is_empty()
            && model
                .structural_section
                .as_ref()
                .is_some_and(cam::supports_structural_ends)
        {
            return Err("Structural end toolpaths currently require a single component.".into());
        }
        if project.components.is_empty() || self.workspace == Workspace::Sheet {
            cam::generate_selected(model, setup, self.workspace == Workspace::Sheet, selected)
        } else {
            cam::generate_nest(model, &project.components, setup, selected, preview)
        }
    }

    fn generate(&mut self, selected: Option<&[bool]>) -> bool {
        let project = self.project();
        let Some(setup) = project.setup else {
            return false;
        };
        if !self.library_entries_available(setup) {
            self.status = "Edit Setup and choose an available machine and tool.".into();
            return false;
        }
        match self
            .plan(setup, selected, false)
            .and_then(|program| program.with_leads(setup, self.profile_leads))
        {
            Ok(program) => {
                self.status = format!(
                    "Generated {} contours for offline review",
                    program.labels.len()
                );
                self.project_mut().program = Some(program);
                self.selection = None;
                self.profile = None;
                self.reset_simulation();
                true
            }
            Err(problem) => {
                self.status = problem;
                false
            }
        }
    }

    fn export(&mut self) {
        let project = self.project();
        let (Some(setup), Some(program)) = (project.setup, &project.program) else {
            return;
        };
        let machines = match self.workspace {
            Workspace::Tube => &self.settings.libraries.tube,
            Workspace::Sheet => &self.settings.libraries.sheet,
        };
        let Some(machine) = machines
            .get(setup.machine)
            .filter(|machine| !machine.retired)
        else {
            self.status = "Edit Setup and choose an available machine before posting.".into();
            return;
        };
        let (mut text, filter, extension, filename) = match machine.post {
            library::Post::Mach4 => (
                program.render_mach4(self.settings.inches),
                "Mach 4 plasma program",
                "tap",
                "opencam-mach4.tap",
            ),
            library::Post::MachReview => (
                program.render(self.settings.inches),
                "Mach review program",
                "tap",
                "opencam-review.tap",
            ),
        };
        let filename = if let Some(fields) = project.post_fields.get(&project.setup_number) {
            fields.insert_header(&mut text);
            fields.filename(filename)
        } else {
            filename.into()
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(filter, &[extension])
            .set_file_name(filename)
            .save_file()
        else {
            return;
        };
        self.status = match std::fs::write(&path, text) {
            Ok(()) => format!("Saved program to {}", path.display()),
            Err(error) => format!("Could not save program: {error}"),
        };
    }

    fn simulation_axes(&self) -> &'static [(char, usize)] {
        if self.workspace == Workspace::Sheet {
            return &[('X', 0), ('Y', 1), ('Z', 2)];
        }
        if self
            .project()
            .setup
            .and_then(|setup| self.settings.libraries.tube.get(setup.machine))
            .is_some_and(|machine| machine.four_axis)
        {
            &[('X', 0), ('Y', 1), ('Z', 2), ('A', 3)]
        } else {
            &[('X', 0), ('Z', 2), ('A', 3)]
        }
    }

    fn simulation_controls(&mut self, ui: &mut egui::Ui) {
        let duration = self
            .project()
            .program
            .as_ref()
            .map_or(0.0, Program::duration);
        if let Some(last) = self.last_frame {
            let now = Instant::now();
            self.playback_time =
                (self.playback_time + now.duration_since(last).as_secs_f64()).min(duration);
            self.last_frame = (self.playback_time < duration).then_some(now);
            if self.last_frame.is_some() {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            }
        }
        let enabled = self.simulating && duration > 0.0;
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Reset").clicked() {
                    self.playback_time = 0.0;
                    self.last_frame = None;
                }
                if ui
                    .button(if self.last_frame.is_some() {
                        "Pause"
                    } else {
                        "Play"
                    })
                    .clicked()
                {
                    if self.last_frame.is_some() {
                        self.last_frame = None;
                    } else {
                        if self.playback_time >= duration {
                            self.playback_time = 0.0;
                        }
                        self.last_frame = Some(Instant::now());
                        ui.ctx().request_repaint();
                    }
                }
                ui.label("Simulation");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small(if enabled {
                        format!("{:.1} / {duration:.1} s", self.playback_time)
                    } else {
                        "No generated motion".into()
                    });
                });
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 12.0).max(55.0);
                if ui
                    .add(
                        egui::Slider::new(&mut self.playback_time, 0.0..=duration.max(0.01))
                            .show_value(false),
                    )
                    .changed()
                {
                    self.last_frame = None;
                }
            });
        });
        let position = self
            .project()
            .program
            .as_ref()
            .filter(|_| enabled)
            .map(|program| {
                let (pose, rapid) = program.pose_at(self.playback_time);
                (program.work_pose(pose).0, rapid)
            });
        let factor = if self.settings.inches { 25.4 } else { 1.0 };
        ui.horizontal(|ui| {
            for &(axis, index) in self.simulation_axes() {
                if let Some((values, _)) = position {
                    let value = values[index];
                    ui.label(if axis == 'A' {
                        format!("{axis}  {value:.2}°")
                    } else {
                        format!("{axis}  {:.3}", value / factor)
                    });
                } else {
                    ui.weak(format!("{axis}  —"));
                }
                ui.separator();
            }
            ui.label(match position {
                Some((_, true)) => "Rapid travel",
                Some((_, false)) => "Profile cut",
                None => "Not generated",
            });
        });
    }

    fn command_enabled(&self, command: Command) -> bool {
        let project = self.project();
        match command {
            Command::Import => {
                self.import.is_none()
                    && (self.workspace == Workspace::Tube || project.model.is_none())
            }
            Command::New | Command::Open | Command::Demo => self.import.is_none(),
            Command::NewSetup => project.model.is_some(),
            Command::Nesting => {
                project.setup.is_some()
                    && self.workspace == Workspace::Tube
                    && !project.components.is_empty()
            }
            Command::EditSetup | Command::Save => project.setup.is_some(),
            Command::Auto | Command::Profile => project.setup.is_some(),
            Command::Simulate | Command::Post | Command::Rapids => project.program.is_some(),
            Command::StepView => self.simulating,
            Command::Fit | Command::Face | Command::Edge => project.model.is_some(),
            Command::Stock => project.setup.is_some(),
            Command::Tools | Command::Machines | Command::Posts => true,
            _ => false,
        }
    }

    fn command(&mut self, command: Command, context: &egui::Context) {
        match command {
            Command::Import | Command::New => self.open_step(context, command == Command::Import),
            Command::NewSetup | Command::EditSetup => {
                self.close_properties();
                if let Some(model) = &self.project().model {
                    let scale = if model.source_inches { 25.4 } else { 1.0 };
                    let mut spans = [0usize, 1, 2].map(|axis| {
                        f64::from(model.bounds[1][axis] - model.bounds[0][axis]) * scale
                    });
                    let libraries = &self.settings.libraries;
                    let machines = if self.workspace == Workspace::Sheet {
                        &libraries.sheet
                    } else {
                        &libraries.tube
                    };
                    let tool = libraries
                        .tools
                        .iter()
                        .position(|tool| !tool.retired)
                        .unwrap();
                    let preset = &libraries.tools[tool].presets[0];
                    let requires_rotary =
                        self.workspace == Workspace::Tube && Self::requires_four_axis(model);
                    let Some(machine) = machines.iter().position(|machine| {
                        !machine.retired && (!requires_rotary || machine.four_axis)
                    }) else {
                        self.status = "Add a compatible machine in the Machine Library.".into();
                        return;
                    };
                    let mut setup = Setup {
                        machine,
                        tool,
                        source_inches: model.source_inches,
                        origin_source: if self.workspace == Workspace::Sheet {
                            cam::OriginSource::ModelBox
                        } else {
                            cam::OriginSource::StockBox
                        },
                        origin_index: usize::from(self.workspace != Workspace::Sheet),
                        offset_x: 12.7,
                        rapid: machines[machine].rapid,
                        feed: preset.feed,
                        cut_height: preset.height,
                        clearance: preset.clearance,
                        ..Setup::default()
                    };
                    if self.workspace == Workspace::Sheet {
                        let z = (0..3)
                            .min_by(|&a, &b| spans[a].total_cmp(&spans[b]))
                            .unwrap();
                        setup.x_mm = spans[(z + 1) % 3] + 25.4;
                        setup.y_mm = spans[(z + 2) % 3] + 25.4;
                    } else {
                        spans.sort_by(f64::total_cmp);
                        setup.x_mm =
                            f64::from(nesting::layout(model, &self.project().components).length_mm)
                                + 25.4;
                        setup.y_mm = spans[1];
                    }
                    self.creating_setup = command == Command::NewSetup;
                    self.setup_draft = if self.creating_setup {
                        Some(setup)
                    } else {
                        self.project().setup
                    };
                    self.setup_tab = SetupTab::Setup;
                    self.selection = Some(Selection::Setup);
                }
            }
            Command::Nesting => {
                self.close_properties();
                self.setup_draft = self.project().setup;
                self.nesting_order = Some(self.project().components.clone());
                self.setup_tab = SetupTab::Stock;
                self.selection = Some(Selection::Setup);
            }
            Command::Open => self.open_project(context),
            Command::Save => self.save_project(),
            Command::Demo => self.open_demo(context),
            Command::Auto | Command::Profile => {
                let project = self.project();
                if let Some(setup) = project.setup {
                    if !self.library_entries_available(setup) {
                        self.status = "Edit Setup and choose an available machine and tool.".into();
                        return;
                    }
                    match self.plan(setup, None, true) {
                        Ok(program) => {
                            let count = program.labels.len();
                            let preset_leads = self
                                .settings
                                .libraries
                                .tools
                                .get(setup.tool)
                                .and_then(|tool| tool.presets.get(setup.preset))
                                .map_or_else(cam::Leads::default, |preset| preset.leads);
                            let preset_leads = if program.structural_edge_cuts() {
                                cam::Leads::structural_edge_defaults()
                            } else {
                                preset_leads
                            };
                            let leads = if command == Command::Auto {
                                preset_leads
                            } else {
                                project
                                    .program
                                    .as_ref()
                                    .map_or(preset_leads, |program| program.leads)
                            };
                            self.profile = Some((program, vec![command == Command::Auto; count]));
                            self.profile_focus = None;
                            self.profile_leads = leads;
                            self.selection = Some(Selection::Toolpath(0));
                            self.reset_simulation();
                        }
                        Err(error) => self.status = error,
                    }
                }
            }
            Command::Simulate => {
                self.reset_simulation();
                self.simulating = true;
            }
            Command::StepView => self.reset_simulation(),
            Command::Fit => self.camera.fit(),
            Command::Face => self.camera.faces = !self.camera.faces,
            Command::Edge => self.camera.edges = !self.camera.edges,
            Command::Stock => self.camera.stock = !self.camera.stock,
            Command::Rapids => self.show_rapids = !self.show_rapids,
            Command::Post => self.export(),
            Command::Tools => {
                self.library = Some(library::Editor::new(
                    library::Page::Tools,
                    &self.settings.libraries,
                ))
            }
            Command::Machines => {
                self.library = Some(library::Editor::new(
                    library::Page::Machines,
                    &self.settings.libraries,
                ))
            }
            Command::Posts => {
                self.library = Some(library::Editor::new(
                    library::Page::Posts,
                    &self.settings.libraries,
                ))
            }
            _ => {}
        }
    }

    fn top_bar(&mut self, context: &egui::Context) {
        let palette = ribbon::Palette::new(self.settings.dark);
        egui::TopBottomPanel::top("project header")
            .frame(ribbon::frame(palette.header, 12, 4))
            .show(context, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(28.0);
                    if let Some(logo) = &self.logo {
                        ui.image((logo.id(), egui::vec2(19.0, 19.0)));
                    }
                    ui.label(egui::RichText::new("OpenCAM").size(15.0).strong());
                    let previous = self.workspace;
                    egui::ComboBox::from_id_salt("workspace")
                        .width(133.0)
                        .selected_text(self.workspace.name())
                        .show_ui(ui, |ui| {
                            for workspace in [Workspace::Tube, Workspace::Sheet] {
                                ui.selectable_value(
                                    &mut self.workspace,
                                    workspace,
                                    workspace.name(),
                                );
                            }
                        });
                    if previous != self.workspace {
                        self.selection = None;
                        self.profile = None;
                        self.reset_simulation();
                        self.camera = Camera::default();
                        if self.workspace == Workspace::Sheet {
                            self.camera.top();
                        }
                    }
                    ui.weak(
                        self.project()
                            .model
                            .as_ref()
                            .map_or("Untitled", |model| model.name.as_str()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(30.0, 27.0), egui::Sense::click());
                        if response.hovered() {
                            ui.painter().rect_filled(rect, 4, palette.hover);
                        }
                        icons::paint(
                            ui.painter(),
                            "settings",
                            rect.center() - egui::vec2(12.0, 12.0),
                            palette.icon,
                            true,
                        );
                        if response.on_hover_text("Application Settings").clicked() {
                            self.preferences_open = true;
                        }
                        if ui
                            .button(if self.settings.inches { "in" } else { "mm" })
                            .clicked()
                        {
                            self.settings.inches = !self.settings.inches;
                        }
                    });
                });
            });
        egui::TopBottomPanel::top("ribbon")
            .frame(ribbon::frame(palette.ribbon, 4, 3))
            .show(context, |ui| {
                dialog::scroll_area(ui, egui::ScrollArea::horizontal(), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (title, commands) in GROUPS {
                            let visible: Vec<_> = commands
                                .iter()
                                .copied()
                                .filter(|command| {
                                    (self.settings.demo || *command != Command::Demo)
                                        && !self.settings.hidden.contains(command.label())
                                })
                                .collect();
                            let width = (visible
                                .iter()
                                .map(|&command| ribbon::tile_width(ui, command) + 4.0)
                                .sum::<f32>()
                                + 4.0)
                                .max(82.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, 68.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(width);
                                    ui.horizontal(|ui| {
                                        ui.set_min_height(49.0);
                                        for command in visible {
                                            let active = match command {
                                                Command::Simulate => self.simulating,
                                                Command::Face => self.camera.faces,
                                                Command::Edge => self.camera.edges,
                                                Command::Stock => self.camera.stock,
                                                Command::Rapids => self.show_rapids,
                                                _ => false,
                                            };
                                            if ribbon::tile(
                                                ui,
                                                command,
                                                palette,
                                                self.command_enabled(command),
                                                active,
                                            ) {
                                                self.command(command, context);
                                            }
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.set_min_height(17.0);
                                        let caption_width = ui
                                            .painter()
                                            .layout_no_wrap(
                                                (*title).into(),
                                                egui::FontId::proportional(10.0),
                                                ui.visuals().text_color(),
                                            )
                                            .size()
                                            .x;
                                        ui.add_space(
                                            ((width - caption_width) * 0.5 - 10.0).max(0.0),
                                        );
                                        ui.label(egui::RichText::new(*title).size(10.0));
                                        let hidden: Vec<_> = commands
                                            .iter()
                                            .copied()
                                            .filter(|command| {
                                                (self.settings.demo || *command != Command::Demo)
                                                    && self
                                                        .settings
                                                        .hidden
                                                        .contains(command.label())
                                            })
                                            .collect();
                                        if !hidden.is_empty() {
                                            ui.menu_button("▾", |ui| {
                                                dialog::controls(ui);
                                                for command in hidden {
                                                    if ui
                                                        .add_enabled(
                                                            self.command_enabled(command),
                                                            egui::Button::new(command.label()),
                                                        )
                                                        .clicked()
                                                    {
                                                        self.command(command, context);
                                                        ui.close_menu();
                                                    }
                                                }
                                            });
                                        }
                                    });
                                },
                            );
                            ui.separator();
                        }
                    })
                });
            });
    }

    fn operations(&mut self, context: &egui::Context) {
        let palette = ribbon::Palette::new(self.settings.dark);
        egui::SidePanel::left("operations")
            .default_width(225.0)
            .min_width(170.0)
            .frame(ribbon::frame(palette.panel, 7, 4))
            .show(context, |ui| {
                ribbon::frame(palette.header, 9, 8).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.strong("CAM Operations");
                });
                dialog::scroll_area(
                    ui,
                    egui::ScrollArea::vertical().auto_shrink([false, false]),
                    |ui| {
                        let names: Vec<_> = self
                            .project()
                            .model
                            .iter()
                            .chain(&self.project().components)
                            .map(|model| model.name.clone())
                            .collect();
                        egui::CollapsingHeader::new("▣  Components")
                            .default_open(true)
                            .show(ui, |ui| {
                                for (index, name) in names.iter().enumerate() {
                                    let selection = Selection::Component(index);
                                    let row = ui.selectable_label(
                                        self.selection == Some(selection),
                                        format!("{}. {name}", index + 1),
                                    );
                                    if row.clicked() {
                                        self.selection = Some(selection);
                                        self.profile = None;
                                    }
                                    row.context_menu(|ui| {
                                        dialog::context_menu_style(ui);
                                        if self.workspace == Workspace::Tube
                                            && ui.button("Duplicate Component").clicked()
                                        {
                                            let part = if index == 0 {
                                                self.project().model.as_ref().unwrap()
                                            } else {
                                                &self.project().components[index - 1]
                                            };
                                            let part = std::sync::Arc::clone(part);
                                            self.project_mut().components.push(part);
                                            self.components_changed();
                                            ui.close_menu();
                                        }
                                        if ui.button("Remove Component").clicked() {
                                            let project = self.project_mut();
                                            if index == 0 {
                                                project.model = if project.components.is_empty() {
                                                    None
                                                } else {
                                                    Some(project.components.remove(0))
                                                };
                                                project.setup = None;
                                                project.inactive_setups.clear();
                                                project.post_fields.clear();
                                            } else {
                                                project.components.remove(index - 1);
                                            }
                                            self.components_changed();
                                            ui.close_menu();
                                        }
                                        if ui.button("Copy filename").clicked() {
                                            ui.ctx().copy_text(name.clone());
                                            ui.close_menu();
                                        }
                                    });
                                }
                            });
                        if self.project().setup.is_none() {
                            ui.weak("No CAM setups").context_menu(|ui| {
                                dialog::context_menu_style(ui);
                                if ui
                                    .add_enabled(
                                        self.setup_clipboard.is_some()
                                            && self.project().model.is_some(),
                                        egui::Button::new("Paste Setup"),
                                    )
                                    .clicked()
                                {
                                    self.close_properties();
                                    self.creating_setup = true;
                                    self.setup_draft = self.setup_clipboard;
                                    self.post_draft = self.post_clipboard.clone();
                                    self.setup_tab = SetupTab::Setup;
                                    self.apply_setup();
                                    self.selection = Some(Selection::Setup);
                                    ui.close_menu();
                                }
                            });
                            return;
                        }
                        let project = self.project();
                        let active = project.setup_number.max(1);
                        let mut setups: Vec<_> = project
                            .inactive_setups
                            .iter()
                            .map(|(number, _, _)| *number)
                            .collect();
                        setups.push(active);
                        setups.sort_unstable();
                        for number in setups {
                            ui.horizontal(|ui| {
                                let row = ui.selectable_label(
                                    self.selection == Some(Selection::Setup) && active == number,
                                    format!("▤  Setup {number}"),
                                );
                                if row.clicked() {
                                    self.activate_setup(number);
                                }
                                row.context_menu(|ui| {
                                    dialog::context_menu_style(ui);
                                    if ui.button("Copy").clicked() {
                                        self.activate_setup(number);
                                        self.setup_clipboard = self.project().setup;
                                        self.post_clipboard =
                                            self.project().post_fields.get(&number).cloned();
                                        ui.close_menu();
                                    }
                                    let cut = ui.button("Cut").clicked();
                                    if cut || ui.button("Delete").clicked() {
                                        self.activate_setup(number);
                                        if cut {
                                            self.setup_clipboard = self.project().setup;
                                            self.post_clipboard =
                                                self.project().post_fields.get(&number).cloned();
                                        }
                                        let project = self.project_mut();
                                        project.setup = None;
                                        project.post_fields.remove(&number);
                                        project.program = None;
                                        if let Some((next, setup, program)) =
                                            project.inactive_setups.pop()
                                        {
                                            project.setup_number = next;
                                            project.setup = Some(setup);
                                            project.program = program;
                                        }
                                        self.selection = None;
                                        self.profile = None;
                                        self.reset_simulation();
                                        ui.close_menu();
                                    }
                                });
                            });
                            if active != number {
                                continue;
                            }
                            let labels = self
                                .project()
                                .program
                                .as_ref()
                                .map(|p| p.labels.clone())
                                .unwrap_or_default();
                            ui.indent("toolpaths", |ui| {
                                for (index, label) in labels.into_iter().enumerate() {
                                    let selection = Selection::Toolpath(index);
                                    if ui
                                        .selectable_label(self.selection == Some(selection), label)
                                        .clicked()
                                    {
                                        self.selection = Some(selection);
                                        self.profile = None;
                                    }
                                }
                            });
                        }
                    },
                );
            });
    }

    fn activate_setup(&mut self, number: usize) {
        if number != self.project().setup_number {
            let project = self.project_mut();
            if let Some(index) = project
                .inactive_setups
                .iter()
                .position(|(n, _, _)| *n == number)
            {
                let (_, setup, program) = project.inactive_setups.remove(index);
                if let Some(old) = project.setup.replace(setup) {
                    project.inactive_setups.push((
                        project.setup_number,
                        old,
                        project.program.take(),
                    ));
                }
                project.setup_number = number;
                project.program = program;
            }
        }
        self.close_properties();
        self.setup_tab = SetupTab::Setup;
        self.reset_simulation();
        self.selection = Some(Selection::Setup);
    }

    fn close_properties(&mut self) {
        self.selection = None;
        self.profile = None;
        self.setup_draft = None;
        self.post_draft = None;
        self.creating_setup = false;
        self.nesting_order = None;
        self.camera.picking_origin = false;
    }

    fn apply_setup(&mut self) {
        if let Some(order) = self.nesting_order.take() {
            let project = self.project_mut();
            if !order
                .iter()
                .zip(&project.components)
                .all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
            {
                project.components = order;
                project.program = None;
                for (_, _, program) in &mut project.inactive_setups {
                    *program = None;
                }
                self.reset_simulation();
            }
        }
        if let Some(setup) = self.setup_draft.take() {
            if self.creating_setup {
                let project = self.project_mut();
                if let Some(old) = project.setup.take() {
                    project.inactive_setups.push((
                        project.setup_number.max(1),
                        old,
                        project.program.take(),
                    ));
                }
                project.last_setup_number = project.last_setup_number.max(project.setup_number) + 1;
                project.setup_number = project.last_setup_number;
            }
            if self.project().setup != Some(setup) {
                let project = self.project_mut();
                project.setup = Some(setup);
                project.program = None;
                self.reset_simulation();
            }
            if let Some(fields) = self.post_draft.take() {
                let project = self.project_mut();
                project.post_fields.insert(project.setup_number, fields);
            }
            self.status = "Setup applied".into();
        }
        self.close_properties();
    }

    fn properties(&mut self, context: &egui::Context) {
        let Some(selection @ (Selection::Setup | Selection::Toolpath(_))) = self.selection else {
            self.setup_draft = None;
            self.post_draft = None;
            self.nesting_order = None;
            self.creating_setup = false;
            return;
        };
        if selection == Selection::Setup && self.setup_draft.is_none() {
            self.setup_draft = self.project().setup;
        }
        if let Selection::Toolpath(_) = selection {
            self.setup_draft = None;
            self.post_draft = None;
            if self.profile.is_none() {
                let project = self.project();
                if let (Some(setup), Some(previous)) = (project.setup, &project.program) {
                    if let Ok(program) = self.plan(setup, None, true) {
                        let selected = program
                            .labels
                            .iter()
                            .map(|label| previous.labels.contains(label))
                            .collect();
                        let leads = previous.leads;
                        let focus = if let Selection::Toolpath(index) = selection {
                            previous.labels.get(index).and_then(|label| {
                                program.labels.iter().position(|name| name == label)
                            })
                        } else {
                            None
                        };
                        self.profile_leads = leads;
                        self.profile_focus = focus;
                        self.profile = Some((program, selected));
                    }
                }
            }
        }
        let palette = ribbon::Palette::new(self.settings.dark);
        egui::SidePanel::right("properties")
            .default_width(290.0)
            .frame(ribbon::frame(palette.panel, 10, 5))
            .show(context, |ui| {
                dialog::controls(ui);
                ribbon::frame(palette.header, 8, 5).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong(if selection == Selection::Setup {
                            "Setup Properties"
                        } else {
                            "Toolpath Properties"
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("×").clicked() {
                                self.close_properties();
                            }
                        });
                    });
                });
                if self.selection.is_none() {
                    return;
                }
                ui.add_space(8.0);
                dialog::scroll(ui, |ui| match selection {
                    Selection::Setup => self.setup_properties(ui),
                    Selection::Toolpath(_) => {
                        if let Some((program, selected)) = &mut self.profile {
                            ui.label(format!(
                                "{} selected contours",
                                selected.iter().filter(|&&on| on).count()
                            ));
                            for (index, (label, checked)) in
                                program.labels.iter().zip(selected).enumerate()
                            {
                                ui.horizontal(|ui| {
                                    let check = ui.checkbox(checked, "");
                                    let row = ui
                                        .selectable_label(self.profile_focus == Some(index), label);
                                    if check.clicked() || row.clicked() {
                                        self.profile_focus = Some(index);
                                    }
                                });
                            }
                            let factor = if self.settings.inches { 25.4 } else { 1.0 };
                            let unit = if self.settings.inches { "in" } else { "mm" };
                            let structural_edge = program.structural_edge_cuts();
                            lead_controls(
                                ui,
                                if structural_edge {
                                    "Lead-in · Angle from edge"
                                } else {
                                    "Lead-in"
                                },
                                &mut self.profile_leads.entry,
                                factor,
                                unit,
                                true,
                            );
                            lead_controls(
                                ui,
                                if structural_edge {
                                    "Lead-out · Along cut"
                                } else {
                                    "Lead-out"
                                },
                                &mut self.profile_leads.exit,
                                factor,
                                unit,
                                !structural_edge,
                            );
                            if structural_edge {
                                ui.weak("Off-edge travel is limited to 0.0625 in (1.5875 mm).");
                            }
                        }
                    }
                    Selection::Component(_) => {}
                });
                let enabled = if selection == Selection::Setup {
                    self.setup_draft.is_some_and(|setup| {
                        setup.origin_source != cam::OriginSource::SurfacePoint
                            || setup.surface_origin.is_some()
                    })
                } else {
                    self.profile
                        .as_ref()
                        .is_some_and(|(_, selected)| selected.contains(&true))
                };
                match dialog::footer(ui, Some(enabled)) {
                    Some(false) => self.close_properties(),
                    Some(true) if selection == Selection::Setup => self.apply_setup(),
                    Some(true) => {
                        if let Some((_, selected)) = &self.profile {
                            self.generate(Some(&selected.clone()));
                        }
                    }
                    None => {}
                }
            });
    }

    fn setup_properties(&mut self, ui: &mut egui::Ui) {
        let sheet = self.workspace == Workspace::Sheet;
        let factor = if self.settings.inches { 25.4 } else { 1.0 };
        let units = if self.settings.inches { "in" } else { "mm" };
        let number = if self.creating_setup {
            self.project()
                .last_setup_number
                .max(self.project().setup_number)
                + 1
        } else {
            self.project().setup_number.max(1)
        };
        ui.heading(format!("Setup {number}"));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.setup_tab, SetupTab::Setup, "Setup");
            ui.selectable_value(&mut self.setup_tab, SetupTab::Stock, "Stock");
            ui.selectable_value(&mut self.setup_tab, SetupTab::Post, "Post");
        });
        ui.separator();
        if self.setup_tab == SetupTab::Post {
            if self.post_draft.is_none() {
                self.post_draft = Some(if self.creating_setup {
                    PostFields::default()
                } else {
                    self.project()
                        .post_fields
                        .get(&number)
                        .cloned()
                        .unwrap_or_default()
                });
            }
            let fields = self.post_draft.as_mut().unwrap();
            ui.label("Program name or number");
            ui.add(egui::TextEdit::singleline(&mut fields.name).desired_width(f32::INFINITY));
            ui.label("Program comments");
            ui.add(
                egui::TextEdit::multiline(&mut fields.comments)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            return;
        }
        let stock = self.setup_tab == SetupTab::Stock;
        let libraries = &self.settings.libraries;
        let project = if sheet {
            &mut self.sheet
        } else {
            &mut self.tube
        };
        let Some(setup) = &mut self.setup_draft else {
            return;
        };
        let rectangular = !sheet
            && project
                .model
                .as_ref()
                .is_some_and(|model| cam::rectangular_section(model).is_some());
        if !stock {
            let requires_rotary = !sheet
                && project
                    .model
                    .as_ref()
                    .is_some_and(|model| Self::requires_four_axis(model));
            let machines = if sheet {
                &libraries.sheet
            } else {
                &libraries.tube
            };
            ui.strong("Machine");
            let choices: Vec<_> = machines
                .iter()
                .enumerate()
                .filter(|(_, machine)| !machine.retired && (!requires_rotary || machine.four_axis))
                .collect();
            if choices.is_empty() {
                ui.label("Add a four-axis machine in the Machine Library.");
                return;
            }
            let mut index = choices
                .iter()
                .position(|(i, _)| *i == setup.machine)
                .unwrap_or(0);
            choose(
                ui,
                "Setup machine",
                &mut index,
                choices.iter().map(|(_, machine)| machine.name.as_str()),
            );
            setup.machine = choices[index].0;
            let machine = &machines[setup.machine];
            setup.rapid = machine.rapid;
            ui.label(format!(
                "Rapid speed  {:.3} {units}/min",
                setup.rapid / factor
            ));
            ui.strong("Tool");
            let tools: Vec<_> = libraries
                .tools
                .iter()
                .enumerate()
                .filter(|(_, tool)| !tool.retired)
                .collect();
            let mut index = tools
                .iter()
                .position(|(i, _)| *i == setup.tool)
                .unwrap_or(0);
            choose(
                ui,
                "Setup tool",
                &mut index,
                tools.iter().map(|(_, tool)| tool.name.as_str()),
            );
            let tool_changed = setup.tool != tools[index].0;
            setup.tool = tools[index].0;
            if tool_changed {
                setup.preset = 0;
            }
            let tool = &libraries.tools[setup.tool];
            ui.label(format!(
                "Nozzle diameter  {:.3} {units}",
                tool.diameter / factor
            ));
            ui.strong("Material preset");
            let previous_preset = setup.preset;
            let active_preset = tool
                .presets
                .get(setup.preset)
                .filter(|preset| !preset.retired);
            egui::ComboBox::from_id_salt("Setup preset")
                .selected_text(
                    active_preset.map_or("Saved preset unavailable", |preset| &preset.name),
                )
                .show_ui(ui, |ui| {
                    for (index, preset) in
                        tool.presets.iter().enumerate().filter(|(_, p)| !p.retired)
                    {
                        ui.selectable_value(&mut setup.preset, index, &preset.name);
                    }
                });
            if setup.preset != previous_preset || tool_changed {
                let preset = &tool.presets[setup.preset];
                setup.feed = preset.feed;
                setup.cut_height = preset.height;
                setup.clearance = preset.clearance;
            }
            if ui
                .checkbox(&mut setup.source_inches, "STEP source uses inches")
                .changed()
            {
                setup.surface_origin = None;
            }
        }
        let structural = !sheet
            && project
                .model
                .as_ref()
                .and_then(|model| model.structural_section.as_ref())
                .is_some();
        if stock && (rectangular || structural) {
            let layout = cam::SetupLayout::new(project.model.as_ref().unwrap(), *setup, false);
            ui.strong(
                layout
                    .structural
                    .map_or("Rectangular tube", |section| section.kind),
            );
            ui.label(format!(
                "Width  {:.3} {units}",
                (layout.stock_max[1] - layout.stock_min[1]) / factor
            ));
            ui.label(format!(
                "Height  {:.3} {units}",
                (layout.stock_max[2] - layout.stock_min[2]) / factor
            ));
        }
        for (label, value, feed) in if stock {
            vec![
                ("Length", &mut setup.x_mm, false),
                (
                    if sheet { "Width" } else { "Outside diameter" },
                    &mut setup.y_mm,
                    false,
                ),
            ]
        } else {
            vec![
                ("Cut height", &mut setup.cut_height, false),
                ("Z clearance", &mut setup.clearance, false),
                ("Cut feed", &mut setup.feed, true),
            ]
        } {
            if stock && (rectangular || structural) && label == "Outside diameter" {
                continue;
            }
            let mut display = *value / factor;
            ui.horizontal(|ui| {
                ui.label(label);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let suffix = if feed {
                        format!(" {units}/min")
                    } else {
                        format!(" {units}")
                    };
                    if ui
                        .add(
                            egui::DragValue::new(&mut display)
                                .speed(0.01)
                                .range(0.001..=100_000.0 / factor)
                                .suffix(suffix),
                        )
                        .changed()
                    {
                        *value = display * factor;
                    }
                });
            });
        }
        if stock && !project.components.is_empty() {
            let model = project.model.as_ref().unwrap();
            ui.strong("Nesting");
            let mut gap = f64::from(setup.nest_gap) / factor;
            ui.horizontal(|ui| {
                ui.label("Part gap");
                if ui
                    .add(
                        egui::DragValue::new(&mut gap)
                            .range(0.0..=1000.0 / factor)
                            .speed(0.01)
                            .suffix(format!(" {units}")),
                    )
                    .changed()
                {
                    setup.nest_gap = (gap * factor) as f32;
                }
            });
            if let Some(order) = &mut self.nesting_order {
                ui.label("The main part stays first. Reordering updates the project layout.");
                let mut move_to = None;
                for (index, part) in order.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(index > 0, egui::Button::new("↑"))
                            .on_hover_text("Move earlier")
                            .clicked()
                        {
                            move_to = Some((index, index - 1));
                        }
                        if ui
                            .add_enabled(index + 1 < order.len(), egui::Button::new("↓"))
                            .on_hover_text("Move later")
                            .clicked()
                        {
                            move_to = Some((index, index + 1));
                        }
                        ui.label(format!("{}. {}", index + 2, part.name));
                    });
                }
                if let Some((a, b)) = move_to {
                    order.swap(a, b);
                }
            }
            let nest = nesting::layout_with_gap(
                model,
                self.nesting_order.as_deref().unwrap_or(&project.components),
                setup.nest_gap,
            );
            ui.label(format!(
                "{} parts · {:.3} {units} overall",
                nest.instances.len(),
                f64::from(nest.length_mm) / factor
            ));
            if f64::from(nest.length_mm) > setup.x_mm {
                ui.colored_label(
                    egui::Color32::from_rgb(190, 99, 35),
                    "The nest extends beyond the stock length.",
                );
            }
        }
        if stock {
            ui.separator();
            ui.label("Stock offset reference");
            let modes = [
                (cam::Placement::Minus, "-X"),
                (cam::Placement::Center, "Center"),
                (cam::Placement::Plus, "+X"),
            ];
            egui::ComboBox::from_id_salt("stock placement")
                .selected_text(
                    modes
                        .iter()
                        .find(|(mode, _)| *mode == setup.placement)
                        .unwrap()
                        .1,
                )
                .show_ui(ui, |ui| {
                    for (mode, label) in modes {
                        ui.selectable_value(&mut setup.placement, mode, label);
                    }
                });
            for (label, value) in [
                ("X offset", &mut setup.offset_x),
                ("Y offset from -Y", &mut setup.offset_y),
            ] {
                if !sheet && label.starts_with('Y') {
                    continue;
                }
                let mut display = *value / factor;
                ui.horizontal(|ui| {
                    ui.label(label);
                    if ui
                        .add(
                            egui::DragValue::new(&mut display)
                                .speed(0.01)
                                .suffix(format!(" {units}")),
                        )
                        .changed()
                    {
                        *value = display * factor;
                    }
                });
            }
            if let Some(model) = &project.model {
                let layout = cam::SetupLayout::new(model, *setup, sheet);
                if (0..if sheet { 2 } else { 1 }).any(|i| {
                    layout.stock_min[i] > layout.model_min[i] + 0.01
                        || layout.stock_max[i] < layout.model_max[i] - 0.01
                }) {
                    ui.colored_label(
                        egui::Color32::from_rgb(190, 99, 35),
                        "Part extends beyond the stock.",
                    );
                }
            }
        } else if project.model.is_some() {
            ui.separator();
            ui.strong("Work coordinates");
            let source = setup.origin_source;
            let source_label = |source| match source {
                cam::OriginSource::ModelBox => "Model Box",
                cam::OriginSource::StockBox => "Stock Box",
                cam::OriginSource::ModelPoint => "Model Point",
                cam::OriginSource::StockPoint => "Stock Point",
                cam::OriginSource::SurfacePoint => "Surface Point",
            };
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("origin source")
                    .selected_text(source_label(source))
                    .show_ui(ui, |ui| {
                        let modes = [
                            cam::OriginSource::ModelBox,
                            cam::OriginSource::StockBox,
                            cam::OriginSource::ModelPoint,
                            cam::OriginSource::StockPoint,
                            cam::OriginSource::SurfacePoint,
                        ];
                        let structural = !sheet
                            && project
                                .model
                                .as_ref()
                                .is_some_and(|model| model.structural_section.is_some());
                        for &available in &modes[..if structural { 5 } else { 2 }] {
                            ui.selectable_value(
                                &mut setup.origin_source,
                                available,
                                source_label(available),
                            );
                        }
                    });
                if ui
                    .button(if self.camera.picking_origin {
                        "Cancel pick"
                    } else {
                        "Pick point"
                    })
                    .clicked()
                {
                    self.camera.picking_origin = !self.camera.picking_origin;
                }
            });
            if source != setup.origin_source
                && matches!(
                    setup.origin_source,
                    cam::OriginSource::ModelPoint
                        | cam::OriginSource::StockPoint
                        | cam::OriginSource::SurfacePoint
                )
            {
                setup.origin_index = 0;
                self.camera.picking_origin = true;
            }
            if self.camera.picking_origin && setup.origin_source == cam::OriginSource::SurfacePoint
            {
                ui.label("Click a visible model or stock face.");
            }
        }
    }

    fn update_notice(&mut self, context: &egui::Context) {
        if let Some(check) = &self.update_check {
            match check.try_recv() {
                Ok(version) => {
                    self.available_update = version;
                    self.update_check = None;
                }
                Err(TryRecvError::Disconnected) => self.update_check = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(version) = &self.available_update else {
            return;
        };
        let mut open = true;
        let mut dismiss = false;
        egui::Window::new("OpenCAM update available")
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(context, |ui| {
                ui.label(format!(
                    "OpenCAM {version} is available. You’re running {VERSION}."
                ));
                ui.hyperlink_to("View release on GitHub", updates::RELEASES);
                dismiss = ui.button("Dismiss").clicked();
            });
        if !open || dismiss {
            self.available_update = None;
        }
    }

    fn preferences(&mut self, context: &egui::Context) {
        if !self.preferences_open {
            return;
        }
        let mut open = true;
        let draft = self
            .settings_draft
            .get_or_insert_with(|| self.settings.clone());
        let mut action = None;
        dialog::window(context, "Application Settings")
            .open(&mut open)
            .show(context, |ui| {
                dialog::controls(ui);
                dialog::scroll(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_min_width(100.0);
                            dialog::tab(ui, &mut self.toolbar_settings, false, "General");
                            dialog::tab(ui, &mut self.toolbar_settings, true, "Toolbar");
                        });
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            if self.toolbar_settings {
                                ui.heading("Toolbar");
                                for (title, commands) in GROUPS {
                                    ui.strong(*title);
                                    for &command in *commands {
                                        if command == Command::Demo && !draft.demo {
                                            continue;
                                        }
                                        let mut visible = !draft.hidden.contains(command.label());
                                        if ui.checkbox(&mut visible, command.label()).changed() {
                                            if visible {
                                                draft.hidden.remove(command.label());
                                            } else {
                                                self.settings.hidden.insert(command.label().into());
                                            }
                                        }
                                    }
                                }
                            } else {
                                ui.heading("General");
                                let dark = draft.dark;
                                ui.horizontal(|ui| {
                                    ui.label("Theme");
                                    egui::ComboBox::from_id_salt("theme")
                                        .selected_text(if dark { "Dark" } else { "Light" })
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(&mut draft.dark, false, "Light");
                                            ui.selectable_value(&mut draft.dark, true, "Dark");
                                        });
                                });
                                ui.checkbox(&mut draft.inches, "Use inches");
                                ui.checkbox(&mut draft.demo, "Show Demo commands");
                                ui.checkbox(
                                    &mut draft.check_updates,
                                    "Check for updates at startup",
                                );
                                ui.weak(format!("Version {VERSION}"));
                            }
                        });
                    })
                });
                action = dialog::footer(ui, Some(true));
            });
        if action == Some(true) {
            let draft = self.settings_draft.as_ref().unwrap();
            if draft.check_updates != self.settings.check_updates {
                if let Err(error) = updates::save_installer_preference(draft.check_updates) {
                    self.status = format!("Could not save the update setting: {error}");
                    return;
                }
                if !draft.check_updates {
                    self.update_check = None;
                    self.available_update = None;
                }
            }
            self.settings = self.settings_draft.take().unwrap();
            ribbon::set_theme(context, self.settings.dark);
        }
        if !open || action.is_some() {
            self.preferences_open = false;
            self.settings_draft = None;
        }
    }
}

impl eframe::App for OpenCam {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let (Some(surface), Some(gl)) = (&self.gpu_surface, gl) {
            surface.destroy(gl);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "settings", &self.settings);
    }

    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_import();
        if let Some(point) = self.camera.picked_surface.take() {
            if self.selection == Some(Selection::Setup) {
                if let Some(setup) = &mut self.setup_draft {
                    setup.surface_origin = Some(point);
                }
            }
            self.camera.picking_origin = false;
        }
        if let Some(index) = self.camera.picked_origin.take() {
            if self.selection == Some(Selection::Setup) {
                if let Some(setup) = &mut self.setup_draft {
                    setup.origin_index = index;
                }
            }
            self.camera.picking_origin = false;
        }
        if self.selection != Some(Selection::Setup)
            || context.input(|input| input.key_pressed(egui::Key::Escape))
        {
            self.camera.picking_origin = false;
        }
        self.top_bar(context);
        egui::TopBottomPanel::bottom("status").show(context, |ui| {
            ui.horizontal(|ui| {
                ui.small(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.weak(format!("OpenCAM {VERSION}"));
                });
            });
        });
        self.operations(context);
        self.properties(context);
        egui::CentralPanel::default()
            .frame(ribbon::frame(
                ribbon::Palette::new(self.settings.dark).ribbon,
                0,
                0,
            ))
            .show(context, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(34.0);
                    ui.add_space(10.0);
                    if self.simulating {
                        ui.label("Simulation");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        if ui.button("Fit").clicked() {
                            self.camera.fit();
                        }
                        if ui.button("Top").clicked() {
                            self.camera.top();
                        }
                        if ui.button("Iso").clicked() {
                            self.camera.iso();
                        }
                    });
                });
                let simulating = self.simulating;
                if simulating {
                    egui::TopBottomPanel::bottom("simulation transport")
                        .exact_height(64.0)
                        .frame(ribbon::frame(
                            ribbon::Palette::new(self.settings.dark).panel,
                            8,
                            4,
                        ))
                        .show_inside(ui, |ui| self.simulation_controls(ui));
                }
                {
                    let project = match self.workspace {
                        Workspace::Tube => &self.tube,
                        Workspace::Sheet => &self.sheet,
                    };
                    let stock = (self.camera.stock
                        || self.simulating
                        || self.selection == Some(Selection::Setup))
                    .then_some(self.setup_draft.or(project.setup))
                    .flatten();
                    self.camera.gpu = self.gpu_surface.clone();
                    self.camera.profile_focus = self.profile_focus;
                    self.camera.nest_gap = self
                        .setup_draft
                        .or(project.setup)
                        .map_or(nesting::GAP_MM, |setup| setup.nest_gap);
                    self.camera.nozzle_diameter = project
                        .setup
                        .and_then(|setup| self.settings.libraries.tools.get(setup.tool))
                        .map_or(1.27, |tool| tool.diameter);
                    self.camera.show(
                        ui,
                        project.model.as_deref(),
                        self.nesting_order.as_deref().unwrap_or(&project.components),
                        project.program.as_ref(),
                        simulating.then_some(self.playback_time),
                        self.show_rapids,
                        stock,
                        self.workspace == Workspace::Sheet,
                        self.profile
                            .as_mut()
                            .map(|(program, selected)| (&*program, selected.as_mut_slice())),
                        if !simulating {
                            match self.selection {
                                Some(Selection::Toolpath(i)) => Some(i),
                                _ => None,
                            }
                        } else {
                            None
                        },
                    );
                }
            });
        self.preferences(context);
        self.update_notice(context);
        let references = |page: library::Page, sheet: bool| {
            let mut assigned = Vec::new();
            for (workspace, project) in [
                (Workspace::Tube, &self.tube),
                (Workspace::Sheet, &self.sheet),
            ] {
                if page == library::Page::Tools || (workspace == Workspace::Sheet) == sheet {
                    assigned.extend(
                        project
                            .setup
                            .iter()
                            .chain(project.inactive_setups.iter().map(|(_, setup, _)| setup))
                            .map(|setup| {
                                if page == library::Page::Tools {
                                    setup.tool
                                } else {
                                    setup.machine
                                }
                            }),
                    );
                }
            }
            for setup in [self.setup_clipboard, self.setup_draft]
                .into_iter()
                .flatten()
            {
                assigned.push(if page == library::Page::Tools {
                    setup.tool
                } else {
                    setup.machine
                });
            }
            assigned
        };
        let assigned = self
            .library
            .as_ref()
            .map(|editor| references(editor.page, self.workspace == Workspace::Sheet))
            .unwrap_or_default();
        let assigned_tools = references(library::Page::Tools, false);
        let assigned_tube = references(library::Page::Machines, false);
        let assigned_sheet = references(library::Page::Machines, true);
        if let Some(editor) = &mut self.library {
            if let Some(apply) = editor.show(
                context,
                self.workspace == Workspace::Sheet,
                self.settings.inches,
                &assigned,
            ) {
                if apply {
                    let old = &self.settings.libraries;
                    let draft = &editor.draft;
                    let unavailable = assigned_tools.iter().any(|&i| {
                        old.tools.get(i).is_some_and(|t| !t.retired)
                            && draft.tools.get(i).is_none_or(|t| t.retired)
                    }) || [
                        (&assigned_tube, &old.tube, &draft.tube),
                        (&assigned_sheet, &old.sheet, &draft.sheet),
                    ]
                    .iter()
                    .any(|(assigned, old, draft)| {
                        assigned.iter().any(|&i| {
                            old.get(i).is_some_and(|m| !m.retired)
                                && draft.get(i).is_none_or(|m| m.retired)
                        })
                    });
                    if unavailable {
                        self.status = "A library entry marked for deletion is now assigned to a setup. Close to discard the edits.".into();
                        return;
                    }
                    if let Some(draft) = &mut self.settings_draft {
                        draft.libraries = editor.draft.clone();
                    }
                    self.settings.libraries = self.library.take().unwrap().draft;
                }
                self.library = None;
            }
        }
    }
}

fn lead_controls(
    ui: &mut egui::Ui,
    label: &str,
    lead: &mut cam::Lead,
    factor: f64,
    unit: &str,
    show_angle: bool,
) {
    ui.horizontal(|ui| {
        ui.checkbox(&mut lead.enabled, label);
        ui.separator();
    });
    ui.add_enabled_ui(lead.enabled, |ui| {
        let mut length = lead.length / factor;
        ui.horizontal(|ui| {
            ui.label("Length");
            if ui
                .add(
                    egui::DragValue::new(&mut length)
                        .range(0.01..=100.0 / factor)
                        .speed(0.01)
                        .suffix(format!(" {unit}")),
                )
                .changed()
            {
                lead.length = length * factor;
            }
        });
        if show_angle {
            ui.horizontal(|ui| {
                ui.label("Angle");
                ui.add(
                    egui::DragValue::new(&mut lead.angle)
                        .range(1.0..=135.0)
                        .suffix("°"),
                );
            });
        }
    });
}

fn choose<'a>(
    ui: &mut egui::Ui,
    id: &str,
    selected: &mut usize,
    labels: impl Iterator<Item = &'a str>,
) -> bool {
    let labels: Vec<_> = labels.collect();
    let before = *selected;
    *selected = (*selected).min(labels.len() - 1);
    egui::ComboBox::from_id_salt(id)
        .selected_text(labels[*selected])
        .show_ui(ui, |ui| {
            for (i, label) in labels.into_iter().enumerate() {
                ui.selectable_value(selected, i, label);
            }
        });
    *selected != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires OPENCAM_ANGLE_FIXTURES pointing to the prototype structural STEP files"]
    fn structural_end_leads_and_travel_clearance() {
        let root = std::env::var_os("OPENCAM_ANGLE_FIXTURES").unwrap();
        for (filename, kind, expected_roll) in [
            ("angle.step", "Angle iron", 90.0),
            ("angle-openings.step", "Angle iron", 90.0),
            ("channel.step", "Channel", 180.0),
            ("../expanded/Channel/C3X4.1.step", "Channel", 180.0),
            ("../expanded/Channel/C4X5.4.step", "Channel", 180.0),
            ("../expanded/Channel/C6X8.2.step", "Channel", 180.0),
        ] {
            let model = Model::read(&PathBuf::from(&root).join(filename)).unwrap();
            let section = model
                .structural_section
                .as_ref()
                .unwrap_or_else(|| panic!("{filename}: missing section"));
            assert_eq!(section.kind, kind, "{filename}");
            let mut spans =
                [0, 1, 2].map(|axis| f64::from(model.bounds[1][axis] - model.bounds[0][axis]));
            spans.sort_by(f64::total_cmp);
            let setup = Setup {
                x_mm: spans[2] + 50.0,
                y_mm: spans[1],
                ..Setup::default()
            };
            let base = cam::generate_selected(&model, setup, false, None).unwrap();
            assert!(base.structural_edge_cuts());
            assert!(base.four_axis);
            assert_eq!(base.labels, ["Contour 1", "Contour 2"]);
            let run = base
                .with_leads(setup, cam::Leads::structural_edge_defaults())
                .unwrap();
            let eps = 1e-6;
            for (index, cuts) in run.contours.iter().enumerate() {
                let entry = &run.moves[cuts.start];
                let exit = &run.moves[cuts.end - 1];
                let sign = if index == 0 { 1.0 } else { -1.0 };
                assert!(((entry.start.0[0] - entry.end.0[0]) * sign - 1.5875).abs() < eps);
                assert!(((entry.end.0[1] - entry.start.0[1]).abs() - 1.5875).abs() < eps);
                assert_eq!(entry.start.0[3], entry.end.0[3]);
                assert_eq!(exit.start.0[0], exit.end.0[0]);
                assert!(((exit.end.0[1] - exit.start.0[1]).abs() - 0.762).abs() < eps);
                assert_eq!(exit.start.0[3], exit.end.0[3]);
                let angle = (exit.end.0[3] - entry.end.0[3]).abs();
                assert!((angle - expected_roll).abs() < eps, "{filename}: {angle}");
                assert!(run.moves[cuts.end].rapid);
                assert!(run.moves[cuts.end].end.0[2] > exit.end.0[2]);
            }
            assert_eq!(
                run.render_mach4(true)
                    .lines()
                    .filter(|line| *line == "M3")
                    .count(),
                2
            );
            let transfer = &run.moves[run.contours[0].end..run.contours[1].start];
            assert_eq!(
                transfer
                    .iter()
                    .map(|motion| motion.axes)
                    .collect::<Vec<_>>(),
                ["Z", "A", "XY", "Z"]
            );
            let clear = transfer[0].end.0[2];
            assert!(clear > transfer[0].start.0[2]);
            let layout = cam::SetupLayout::new(&model, setup, false);
            let center = [1, 2].map(|i| (layout.model_min[i] + layout.model_max[i]) * 0.5);
            let radius = section
                .outline
                .iter()
                .map(|p| (p[0] - center[0]).hypot(p[1] - center[1]))
                .fold(0.0, f64::max);
            assert!((clear - radius - setup.clearance).abs() < eps);
            assert_eq!(run.pose_at(0.0).0 .0[2], clear);
            for movement in &transfer[1..3] {
                assert!(movement.rapid);
                assert_eq!(movement.start.0[2], clear);
                assert_eq!(movement.end.0[2], clear);
            }
            assert!(transfer[3].end.0[2] < clear);
            let context = egui::Context::default();
            let mut app = OpenCam::new(&eframe::CreationContext::_new_kittest(context.clone()));
            app.project_mut().model = Some(std::sync::Arc::new(model));
            app.command(Command::NewSetup, &context);
            app.apply_setup();
            assert_eq!(app.simulation_axes().len(), 4);
            app.command(Command::Auto, &context);
            assert_eq!(app.profile_leads.entry.length, 5.08);
            assert_eq!(app.profile_leads.exit.length, 0.762);
            assert!(app.generate(Some(&[false, true])), "{}", app.status);
            assert_eq!(
                app.project().program.as_ref().unwrap().labels,
                ["Contour 2"]
            );
            println!("{filename}: verified both end cuts, leads, selection and post");
        }
    }

    #[test]
    fn setup_post_fields_survive_save_and_escape_gcode_comments() {
        let fields = PostFields {
            name: "1200.TAP".into(),
            comments: "First line\nCheck (edge) before starting".into(),
        };
        let project = SavedSetup {
            source: "part.step".into(),
            components: Vec::new(),
            other_setups: Vec::new(),
            setup_number: 2,
            last_setup_number: 2,
            workspace: Workspace::Tube,
            setup: Setup::default(),
            post_fields: [(2, fields)].into(),
        };
        let restored: SavedSetup = ron::from_str(&ron::to_string(&project).unwrap()).unwrap();
        let fields = &restored.post_fields[&2];
        assert_eq!(fields.filename("default.tap"), "1200.tap");
        let mut program = "G90\n".to_owned();
        fields.insert_header(&mut program);
        assert_eq!(
            program,
            "(1200.TAP)\n(First line)\n(Check [edge] before starting)\nG90\n"
        );
    }

    #[test]
    fn imports_and_restores_more_than_one_hundred_nested_parts() {
        let ctx = egui::Context::default();
        let mut app = OpenCam::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let path =
            std::env::temp_dir().join(format!("opencam-large-nest-{}.step", std::process::id()));
        std::fs::write(&path, demo_source(Workspace::Tube).1).unwrap();
        let setup = Setup::default();
        app.import_path(
            &ctx,
            vec![path.clone()],
            Workspace::Tube,
            Some(setup),
            false,
        );
        fn wait(app: &mut OpenCam) {
            let timeout = Instant::now() + Duration::from_secs(10);
            while app.import.is_some() && Instant::now() < timeout {
                app.poll_import();
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(app.import.is_none(), "Import timed out");
        }
        wait(&mut app);
        app.import_path(&ctx, vec![path.clone(); 100], Workspace::Tube, None, true);
        wait(&mut app);
        let project = app.project();
        assert_eq!(project.setup.map(|setup| setup.x_mm), Some(setup.x_mm));
        let main = project.model.as_ref().unwrap();
        let nest = nesting::layout(main, &project.components);
        assert_eq!(nest.instances.len(), 101);
        let axis = (0..3)
            .max_by(|&a, &b| {
                (main.bounds[1][a] - main.bounds[0][a])
                    .total_cmp(&(main.bounds[1][b] - main.bounds[0][b]))
            })
            .unwrap();
        for pair in nest.instances.windows(2) {
            let end = pair[0].point(main.bounds[1])[axis];
            let start = pair[1].point(main.bounds[0])[axis];
            assert!((start - end - nesting::GAP_MM).abs() < 0.01);
        }
        assert!(f64::from(nest.length_mm) > setup.x_mm);
        assert!(!app.command_enabled(Command::Post));
        assert!(app.command_enabled(Command::Auto));
        let saved = SavedSetup {
            source: path.clone(),
            components: project.components.iter().map(|m| m.path.clone()).collect(),
            workspace: Workspace::Tube,
            other_setups: Vec::new(),
            setup_number: 1,
            last_setup_number: 1,
            post_fields: Default::default(),
            setup,
        };
        let saved: SavedSetup = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
        app.import_path(
            &ctx,
            std::iter::once(saved.source)
                .chain(saved.components)
                .collect(),
            saved.workspace,
            Some(saved.setup),
            false,
        );
        wait(&mut app);
        let restored = app.project();
        assert_eq!(restored.components.len(), 100);
        assert!(restored
            .components
            .iter()
            .all(|part| std::sync::Arc::ptr_eq(part, restored.model.as_ref().unwrap())));
        assert!(app.plan(setup, None, false).is_err());
        app.command(Command::NewSetup, &ctx);
        app.apply_setup();
        assert_eq!(app.project().setup_number, 2);
        assert_eq!(app.project().inactive_setups[0].0, 1);
        assert!(app.command_enabled(Command::Nesting));
        app.command(Command::Nesting, &ctx);
        app.setup_draft.as_mut().unwrap().nest_gap = 8.0;
        app.setup_draft.as_mut().unwrap().x_mm += 250.0;
        app.apply_setup();
        assert_eq!(app.project().setup.unwrap().nest_gap, 8.0);
        app.command(Command::Auto, &ctx);
        let selected = app.profile.as_ref().unwrap().1.clone();
        assert_eq!(selected.len(), 202);
        assert!(app.generate(Some(&selected)), "{}", app.status);
        let program = app.project().program.as_ref().unwrap();
        assert_eq!(program.contours.len(), 202);
        let cut_stations: Vec<_> = program
            .contours
            .iter()
            .map(|range| program.moves[range.start].start.0[0])
            .collect();
        assert!(cut_stations.windows(2).all(|pair| pair[0] > pair[1]));
        assert!(program.render(true).contains("G93"));
        let transit = &program.moves[program.contours[1].end..program.contours[2].start];
        assert!(transit.iter().any(|motion| motion.rapid
            && motion.axes == "X"
            && motion.start.0[2] == motion.end.0[2]));
        app.activate_setup(1);
        assert_eq!(app.project().setup.unwrap().x_mm, setup.x_mm);
        assert!(app.project().program.is_none());
        app.activate_setup(2);
        assert_eq!(app.project().program.as_ref().unwrap().contours.len(), 202);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_tabs_and_footer_fit_the_viewport() {
        fn label(output: &egui::FullOutput, name: &str) -> egui::Rect {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == name => {
                        Some(text.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing settings label {name}"))
        }

        for size in [egui::vec2(700.0, 450.0), egui::vec2(950.0, 1400.0)] {
            let context = egui::Context::default();
            let mut app = OpenCam::new(&eframe::CreationContext::_new_kittest(context.clone()));
            app.preferences_open = true;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let mut render = |events| {
                context.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |context| app.preferences(context),
                )
            };
            let click = |pos| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            render(vec![]);
            let general = render(vec![]);
            render(click(label(&general, "Use inches").center()));
            assert!(screen.contains_rect(label(&general, "Use inches")));
            assert!(
                label(&general, "OK").bottom() - label(&general, "Application Settings").top()
                    < 390.0
            );
            render(click(label(&general, "Toolbar").center()));
            let toolbar = render(vec![]);
            assert!(screen.contains_rect(label(&toolbar, "Import")));
            assert!(screen.contains_rect(label(&toolbar, "Close")));
            render(click(label(&toolbar, "Close").center()));
            assert!(!app.preferences_open);
            assert!(app.settings.inches);
            assert!(app.settings_draft.is_none());
        }
    }

    #[test]
    fn ribbon_switches_themes_and_enables_workflow_commands() {
        let ctx = egui::Context::default();
        let mut app = OpenCam::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let mut frame = eframe::Frame::_new_kittest();
        for (dark, width) in [(false, 1500.0), (true, 720.0)] {
            app.settings.dark = dark;
            ribbon::set_theme(&ctx, dark);
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 500.0),
                    )),
                    system_theme: Some(egui::Theme::Light),
                    ..Default::default()
                },
                |ctx| {
                    #[cfg(windows)]
                    ctx.fonts(|fonts| {
                        let fonts = fonts.lock();
                        let definitions = fonts.fonts.definitions();
                        assert_eq!(
                            definitions.families[&egui::FontFamily::Proportional][0],
                            "Segoe UI"
                        );
                        assert!(definitions.font_data.contains_key("Segoe UI"));
                    });
                    let style = ctx.style();
                    for text_style in [egui::TextStyle::Body, egui::TextStyle::Button] {
                        assert_eq!(
                            style.text_styles[&text_style],
                            egui::FontId::proportional(12.0)
                        );
                    }
                    eframe::App::update(&mut app, ctx, &mut frame);
                },
            );
            assert_eq!(ctx.style().visuals.dark_mode, dark);
            assert!(!output.shapes.is_empty());
        }
        assert!(!app.command_enabled(Command::Auto));
        assert!(!app.command_enabled(Command::Simulate));
        app.command(Command::Tools, &ctx);
        assert!(app.library.is_some());
        app.command(Command::Demo, &ctx);
        for _ in 0..200 {
            app.poll_import();
            if app.import.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.command_enabled(Command::NewSetup), "{}", app.status);
        assert!(app.selection.is_none());
        app.command(Command::NewSetup, &ctx);
        assert!(app.selection == Some(Selection::Setup));
        assert!(app.project().setup.is_none());
        app.close_properties();
        assert!(app.project().setup.is_none());
        app.command(Command::NewSetup, &ctx);
        app.apply_setup();
        let setup = app.project().setup.unwrap();
        app.command(Command::EditSetup, &ctx);
        app.setup_draft.as_mut().unwrap().offset_x = 10.0;
        app.close_properties();
        assert_eq!(app.project().setup.unwrap().offset_x, setup.offset_x);
        let saved = SavedSetup {
            source: app.project().model.as_ref().unwrap().path.clone(),
            components: Vec::new(),
            workspace: app.workspace,
            other_setups: Vec::new(),
            setup_number: 1,
            last_setup_number: 1,
            post_fields: Default::default(),
            setup,
        };
        let restored: SavedSetup = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
        assert_eq!(restored.setup.x_mm, setup.x_mm);
        app.command(Command::Profile, &ctx);
        assert!(app.profile.is_some(), "{}", app.status);
        app.close_properties();
        app.command(Command::Auto, &ctx);
        assert!(!app.command_enabled(Command::Simulate));
        let selected = app.profile.as_ref().unwrap().1.clone();
        assert!(selected.iter().all(|&selected| selected));
        assert!(app.generate(Some(&selected)));
        assert!(app.selection.is_none());
        assert!(app.command_enabled(Command::Simulate));
        let rotary = app
            .settings
            .libraries
            .tube
            .iter()
            .position(|machine| machine.four_axis)
            .unwrap();
        let three_axis = app
            .settings
            .libraries
            .tube
            .iter()
            .position(|machine| !machine.four_axis)
            .unwrap();
        app.project_mut().setup.as_mut().unwrap().machine = three_axis;
        assert_eq!(app.simulation_axes(), &[('X', 0), ('Z', 2), ('A', 3)]);
        app.project_mut().setup.as_mut().unwrap().machine = rotary;
        assert_eq!(
            app.simulation_axes(),
            &[('X', 0), ('Y', 1), ('Z', 2), ('A', 3)]
        );
        app.command(Command::Simulate, &ctx);
        assert!(app.simulating);
        app.command(Command::StepView, &ctx);
        assert!(!app.simulating);
        app.command(Command::Rapids, &ctx);
        assert!(!app.show_rapids);
    }

    #[test]
    fn demo_profiles_support_selection_playback_and_posting() {
        for workspace in [Workspace::Tube, Workspace::Sheet] {
            let (name, source) = demo_source(workspace);
            let dir = std::env::temp_dir().join(format!("opencam-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            std::fs::write(&path, source).unwrap();
            let model = Model::read(&path).unwrap();
            let mut spans =
                [0, 1, 2].map(|axis| f64::from(model.bounds[1][axis] - model.bounds[0][axis]));
            spans.sort_by(f64::total_cmp);
            let sheet = workspace == Workspace::Sheet;
            let setup = Setup {
                x_mm: spans[2] + 25.4,
                y_mm: if sheet { spans[2] + 25.4 } else { spans[1] },
                ..Setup::default()
            };
            let program = cam::generate_selected(&model, setup, sheet, None).unwrap();
            assert!(program.duration() > 0.0);
            assert_eq!(program.contours.len(), program.labels.len());
            assert!(program
                .pose_at(program.duration() * 0.5)
                .0
                 .0
                .iter()
                .all(|v| v.is_finite()));
            if sheet {
                assert_eq!(
                    program.labels.last().unwrap(),
                    &format!("Contour {}", program.labels.len())
                );
            } else {
                let layout = cam::SetupLayout::new(&model, setup, false);
                let points = layout.origin_points(cam::OriginSource::StockBox);
                assert_eq!(points.len(), 18);
                for x in [layout.stock_min[0], layout.stock_max[0]] {
                    assert_eq!(points.iter().filter(|(_, point)| point[0] == x).count(), 9);
                }
                assert_eq!(points[1].0, "+X center");
                assert_eq!(program.labels, ["Contour 1", "Contour 2"]);
                let transfer = &program.moves[program.contours[0].end..program.contours[1].start];
                assert_eq!(
                    transfer
                        .iter()
                        .map(|motion| motion.axes)
                        .collect::<Vec<_>>(),
                    ["Z", "X", "Z"]
                );
                assert!(transfer.iter().all(|motion| motion.rapid));
                assert_eq!(transfer[1].start.0[2], transfer[1].end.0[2]);
                assert!(transfer[1].start.0[2] > transfer[0].start.0[2]);
            }
            let shifted_setup = Setup {
                placement: cam::Placement::Plus,
                offset_x: 10.0,
                origin_source: cam::OriginSource::StockBox,
                origin_index: 1,
                ..setup
            };
            let shifted = cam::generate_selected(&model, shifted_setup, sheet, None).unwrap();
            let original_pose = program.pose_at(program.duration() * 0.5).0;
            let shifted_pose = shifted.pose_at(shifted.duration() * 0.5).0;
            assert_eq!(
                program.display_point(original_pose),
                shifted.display_point(shifted_pose)
            );
            assert_ne!(
                program.work_pose(original_pose).0[0],
                shifted.work_pose(shifted_pose).0[0]
            );
            assert_ne!(program.render(true), shifted.render(true));
            let layout = cam::SetupLayout::new(&model, shifted_setup, sheet);
            assert!((layout.stock_max[0] - layout.model_max[0] - 10.0).abs() < 1e-8);
            assert!(cam::generate_selected(
                &model,
                Setup {
                    offset_x: 100_000.0,
                    ..setup
                },
                sheet,
                None
            )
            .is_err());
            let selected: Vec<_> = (0..program.labels.len()).map(|i| i == 0).collect();
            let subset = cam::generate_selected(&model, setup, sheet, Some(&selected)).unwrap();
            assert_eq!(subset.labels, program.labels[..1]);
            assert!(subset.render(true).contains("\nG20\n"));
            assert!(subset.render(false).contains("\nG21\n"));
            assert!(subset.render(true).contains("NO TORCH COMMANDS"));
            let mach4 = subset.render_mach4(true);
            let blocks: Vec<_> = mach4.lines().collect();
            assert_eq!(
                blocks.iter().filter(|&&line| line == "M3").count(),
                subset.contours.len()
            );
            assert_eq!(
                blocks.iter().filter(|&&line| line == "M5").count(),
                subset.contours.len() + 1
            );
            assert_eq!(blocks[1], "M5");
            let mut torch_on = false;
            for block in blocks {
                match block {
                    "M3" => {
                        assert!(!torch_on);
                        torch_on = true;
                    }
                    "M5" => torch_on = false,
                    _ if block.starts_with("G0 ") => assert!(!torch_on),
                    _ if block.starts_with("G1 ") => assert!(torch_on),
                    _ => {}
                }
            }
            assert!(!torch_on);
            std::fs::remove_file(path).unwrap();
            std::fs::remove_dir(dir).unwrap();
        }
    }
}

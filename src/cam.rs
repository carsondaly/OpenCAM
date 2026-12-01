use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use crate::geometry::Model;

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Setup {
    pub placement: Placement,
    pub offset_x: f64,
    pub nest_gap: f32,
    pub offset_y: f64,
    pub origin_source: OriginSource,
    pub origin_index: usize,
    pub surface_origin: Option<SurfaceOrigin>,
    pub machine: usize,
    pub tool: usize,
    pub preset: usize,
    pub x_mm: f64,
    pub y_mm: f64,
    pub feed: f64,
    pub rapid: f64,
    pub clearance: f64,
    pub cut_height: f64,
    pub source_inches: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            placement: Placement::Plus,
            offset_x: 0.0,
            nest_gap: crate::nesting::GAP_MM,
            offset_y: 0.0,
            origin_source: OriginSource::ModelBox,
            origin_index: 0,
            surface_origin: None,
            machine: 0,
            tool: 0,
            preset: 0,
            x_mm: 304.8,
            y_mm: 152.4,
            feed: 600.0,
            rapid: 2000.0,
            clearance: 12.7,
            cut_height: 1.5,
            source_inches: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Placement {
    Minus,
    Center,
    Plus,
}

impl Placement {
    pub fn stock_start(self, extra: f64, offset: f64) -> f64 {
        match self {
            Self::Minus => -offset,
            Self::Center => -extra * 0.5 - offset,
            Self::Plus => -extra + offset,
        }
    }
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum OriginSource {
    ModelBox,
    StockBox,
    ModelPoint,
    StockPoint,
    SurfacePoint,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SurfaceOrigin {
    Model([f64; 3]),
    Stock { fraction: f64, y: f64, z: f64 },
}

/// Work in the model frame until export so origin changes do not move the actual cut.
pub struct SetupLayout<'a> {
    pub structural: Option<&'a crate::geometry::StructuralSection>,
    pub axes: [usize; 3],
    pub model_min: [f64; 3],
    pub model_max: [f64; 3],
    pub stock_min: [f64; 3],
    pub stock_max: [f64; 3],
    scale: f64,
    sheet: bool,
    pub rectangular: bool,
}

impl<'a> SetupLayout<'a> {
    pub fn new(model: &'a Model, setup: Setup, sheet: bool) -> Self {
        let [low, high] = model.bounds;
        let scale = if setup.source_inches { 25.4 } else { 1.0 };
        let spans = [0, 1, 2].map(|i| high[i] - low[i]);
        let axes = if sheet {
            let z = (0..3)
                .min_by(|&a, &b| spans[a].total_cmp(&spans[b]))
                .unwrap();
            [(z + 1) % 3, (z + 2) % 3, z]
        } else {
            let x = (0..3)
                .max_by(|&a, &b| spans[a].total_cmp(&spans[b]))
                .unwrap();
            [x, (x + 1) % 3, (x + 2) % 3]
        };
        let model_min = axes.map(|i| f64::from(low[i]) * scale);
        let model_max = axes.map(|i| f64::from(high[i]) * scale);
        let stock_x = model_min[0]
            + setup
                .placement
                .stock_start(setup.x_mm - (model_max[0] - model_min[0]), setup.offset_x);
        let rectangular = !sheet && rectangular_section(model).is_some();
        let structural = if sheet {
            None
        } else {
            model.structural_section.as_ref()
        };
        let width = if rectangular || structural.is_some() {
            model_max[1] - model_min[1]
        } else {
            setup.y_mm
        };
        let height = if rectangular || structural.is_some() {
            model_max[2] - model_min[2]
        } else {
            setup.y_mm
        };
        let stock_y = if sheet {
            model_min[1] - setup.offset_y
        } else {
            (model_min[1] + model_max[1] - width) / 2.0
        };
        let (stock_bottom, stock_top) = if sheet {
            (model_min[2], model_max[2])
        } else {
            (
                (model_min[2] + model_max[2] - height) / 2.0,
                (model_min[2] + model_max[2] + height) / 2.0,
            )
        };
        Self {
            structural,
            axes,
            model_min,
            model_max,
            stock_min: [stock_x, stock_y, stock_bottom],
            stock_max: [stock_x + setup.x_mm, stock_y + width, stock_top],
            scale,
            sheet,
            rectangular,
        }
    }

    pub fn origin_points(&self, source: OriginSource) -> Vec<(&'static str, [f64; 3])> {
        if let Some(section) = self.structural {
            if matches!(source, OriginSource::ModelPoint | OriginSource::StockPoint) {
                let ends = if source == OriginSource::ModelPoint {
                    [self.model_min[0], self.model_max[0]]
                } else {
                    [self.stock_min[0], self.stock_max[0]]
                };
                return section
                    .snaps
                    .iter()
                    .zip(ends)
                    .flat_map(|(points, x)| {
                        points
                            .iter()
                            .map(move |&[y, z]| ("End point", [x, y * self.scale, z * self.scale]))
                    })
                    .collect();
            }
        }
        let (lo, hi) = match source {
            OriginSource::ModelBox | OriginSource::ModelPoint | OriginSource::SurfacePoint => {
                (self.model_min, self.model_max)
            }
            OriginSource::StockBox | OriginSource::StockPoint => (self.stock_min, self.stock_max),
        };
        let cy = (lo[1] + hi[1]) * 0.5;
        let cz = (lo[2] + hi[2]) * 0.5;
        if self.sheet {
            vec![
                ("-X / -Y top", [lo[0], lo[1], hi[2]]),
                ("+X / -Y top", [hi[0], lo[1], hi[2]]),
                ("-X / +Y top", [lo[0], hi[1], hi[2]]),
                ("+X / +Y top", [hi[0], hi[1], hi[2]]),
                ("Top center", [(lo[0] + hi[0]) * 0.5, cy, hi[2]]),
            ]
        } else {
            let mut points = vec![
                ("-X center", [lo[0], cy, cz]),
                ("+X center", [hi[0], cy, cz]),
                ("-X top", [lo[0], cy, hi[2]]),
                ("+X top", [hi[0], cy, hi[2]]),
                ("-X bottom", [lo[0], cy, lo[2]]),
                ("+X bottom", [hi[0], cy, lo[2]]),
            ];
            if source == OriginSource::StockBox {
                // Append the lateral points so saved center, top and bottom indices still resolve.
                points.extend([
                    ("-X / -Y middle", [lo[0], lo[1], cz]),
                    ("-X / -Y top", [lo[0], lo[1], hi[2]]),
                    ("-X / -Y bottom", [lo[0], lo[1], lo[2]]),
                    ("-X / +Y middle", [lo[0], hi[1], cz]),
                    ("-X / +Y top", [lo[0], hi[1], hi[2]]),
                    ("-X / +Y bottom", [lo[0], hi[1], lo[2]]),
                    ("+X / -Y middle", [hi[0], lo[1], cz]),
                    ("+X / -Y top", [hi[0], lo[1], hi[2]]),
                    ("+X / -Y bottom", [hi[0], lo[1], lo[2]]),
                    ("+X / +Y middle", [hi[0], hi[1], cz]),
                    ("+X / +Y top", [hi[0], hi[1], hi[2]]),
                    ("+X / +Y bottom", [hi[0], hi[1], lo[2]]),
                ]);
            }
            points
        }
    }

    pub fn origin(&self, setup: Setup) -> [f64; 3] {
        if setup.origin_source == OriginSource::SurfacePoint {
            match setup.surface_origin {
                Some(SurfaceOrigin::Model(point)) => return point,
                Some(SurfaceOrigin::Stock { fraction, y, z }) => {
                    return [
                        self.stock_min[0] + fraction * (self.stock_max[0] - self.stock_min[0]),
                        y,
                        z,
                    ]
                }
                None => {}
            }
        }
        let points = self.origin_points(setup.origin_source);
        points[setup.origin_index.min(points.len() - 1)].1
    }

    pub fn apply_nest(&mut self, setup: Setup, length: f64) -> bool {
        let offset = setup
            .placement
            .stock_start(setup.x_mm - length, setup.offset_x);
        let fits = offset <= 0.01 && offset + setup.x_mm >= length - 0.01;
        let start = if fits {
            offset
        } else {
            setup
                .placement
                .stock_start(
                    setup.x_mm - (self.model_max[0] - self.model_min[0]),
                    setup.offset_x,
                )
                .min(0.0)
        };
        self.stock_min[0] = self.model_min[0] + start;
        self.stock_max[0] = self.stock_min[0] + setup.x_mm;
        self.model_max[0] = self.model_min[0] + length;
        fits
    }

    pub fn local(&self, point: [f32; 3]) -> [f64; 3] {
        self.axes.map(|i| f64::from(point[i]) * self.scale)
    }

    pub fn structural_stock_triangles(&self) -> Vec<[[f32; 3]; 3]> {
        let Some(section) = self.structural else {
            return Vec::new();
        };
        let [start, end] = [self.stock_min[0], self.stock_max[0]];
        let at = |x, [y, z]: [f64; 2]| self.world([x, y * self.scale, z * self.scale]);
        let mut faces = Vec::new();
        for x in [start, end] {
            faces.extend(section.cap.iter().map(|face| face.map(|p| at(x, p))));
        }
        for (&p, &q) in section
            .outline
            .iter()
            .zip(section.outline.iter().cycle().skip(1))
        {
            let [a, b, c, d] = [at(start, p), at(start, q), at(end, q), at(end, p)];
            faces.extend([[a, b, c], [a, c, d]]);
        }
        faces
    }

    pub fn world(&self, point: [f64; 3]) -> [f32; 3] {
        let mut world = [0.0; 3];
        for (i, axis) in self.axes.into_iter().enumerate() {
            world[axis] = (point[i] / self.scale) as f32;
        }
        world
    }
}

#[derive(Clone, Copy)]
pub struct Pose(pub [f64; 4]);

pub struct Move {
    pub start: Pose,
    pub end: Pose,
    pub rapid: bool,
    pub axes: &'static str,
    pub finish_time: f64,
}

pub struct Program {
    pub moves: Vec<Move>,
    pub labels: Vec<String>,
    pub contours: Vec<std::ops::Range<usize>>,
    pub rotary: bool,
    pub four_axis: bool,
    pub leads: Leads,
    lead_sides: Vec<LeadSide>,
    frame: Frame,
    initial: Pose,
    work_offset: [f64; 3],
    feed: f64,
}

#[derive(Clone, Copy)]
struct Frame {
    axes: [usize; 3],
    origin: [f64; 3],
    scale: f64,
}

impl Frame {
    fn local(self, point: [f32; 3]) -> [f64; 3] {
        std::array::from_fn(|i| f64::from(point[self.axes[i]]) * self.scale - self.origin[i])
    }

    fn world(self, point: [f64; 3]) -> [f32; 3] {
        let mut result = [0.0; 3];
        for i in 0..3 {
            result[self.axes[i]] = ((point[i] + self.origin[i]) / self.scale) as f32;
        }
        result
    }
}

impl Program {
    pub fn duration(&self) -> f64 {
        self.moves.last().map_or(0.0, |motion| motion.finish_time)
    }

    pub fn pose_at(&self, time: f64) -> (Pose, bool) {
        let time = time.clamp(0.0, self.duration());
        let i = self
            .moves
            .partition_point(|motion| motion.finish_time < time)
            .min(self.moves.len() - 1);
        let motion = &self.moves[i];
        let begin = if i == 0 {
            0.0
        } else {
            self.moves[i - 1].finish_time
        };
        let t = (time - begin) / (motion.finish_time - begin);
        (
            Pose(std::array::from_fn(|n| {
                motion.start.0[n] + t * (motion.end.0[n] - motion.start.0[n])
            })),
            motion.rapid,
        )
    }

    pub fn work_pose(&self, pose: Pose) -> Pose {
        Pose(std::array::from_fn(|i| {
            pose.0[i] - self.work_offset.get(i).copied().unwrap_or(0.0)
        }))
    }

    pub fn display_point(&self, pose: Pose) -> [f32; 3] {
        let [x, y, z, a] = pose.0;
        if self.rotary {
            let (sin, cos) = a.to_radians().sin_cos();
            self.frame.world([x, y * cos + z * sin, z * cos - y * sin])
        } else {
            self.frame.world([x, y, z])
        }
    }

    pub fn machine_display_point(&self, pose: Pose) -> [f32; 3] {
        let [x, y, z, _] = pose.0;
        self.frame.world([x, y, z])
    }

    pub fn rotary_display_transform(&self, angle: f64) -> ([[f32; 3]; 3], [f32; 3]) {
        let (sin, cos) = angle.to_radians().sin_cos();
        let [_, y, z] = self.frame.axes;
        let mut basis: [[f32; 3]; 3] =
            std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1.0 } else { 0.0 }));
        basis[y][y] = cos as f32;
        basis[y][z] = sin as f32;
        basis[z][y] = -sin as f32;
        basis[z][z] = cos as f32;
        let pivot = self.frame.world([0.0; 3]);
        let shift =
            std::array::from_fn(|i| pivot[i] - (0..3).map(|j| basis[j][i] * pivot[j]).sum::<f32>());
        (basis, shift)
    }

    pub fn render(&self, inches: bool) -> String {
        self.render_mach(inches, false)
    }

    pub fn render_mach4(&self, inches: bool) -> String {
        self.render_mach(inches, true)
    }

    fn render_mach(&self, inches: bool, torch: bool) -> String {
        let scale = if inches { 25.4 } else { 1.0 };
        let mut text = String::from(if torch {
            "(OPENCAM MACH 4 PLASMA)\nM5\nG90\n"
        } else {
            "(OPENCAM REVIEW ONLY - NO TORCH COMMANDS)\nG90\n"
        });
        text.push_str(if inches { "G20\n" } else { "G21\n" });
        text.push_str("G94\n");
        let initial = self.work_pose(self.initial).0;
        writeln!(text, "G0 Z{:.5} G09", initial[2] / scale).unwrap();
        if self.rotary {
            writeln!(text, "G0 A{:.5} G09", initial[3]).unwrap();
            if self.four_axis {
                writeln!(text, "G0 Y{:.5} G09", initial[1] / scale).unwrap();
            }
            writeln!(text, "G0 X{:.5} G09", initial[0] / scale).unwrap();
        } else {
            writeln!(
                text,
                "G0 X{:.5} Y{:.5} G09",
                initial[0] / scale,
                initial[1] / scale
            )
            .unwrap();
        }
        let mut inverse = false;
        let mut prior_time = 0.0;
        let mut contours = self.contours.iter().peekable();
        for (index, motion) in self.moves.iter().enumerate() {
            let contour = contours.peek();
            if torch && contour.is_some_and(|range| range.start == index) {
                text.push_str("M3\n");
            }
            let cut_end = torch && contour.is_some_and(|range| range.end == index + 1);
            let needs_inverse = self.rotary && !motion.rapid;
            if inverse != needs_inverse {
                text.push_str(if needs_inverse { "G93\n" } else { "G94\n" });
                inverse = needs_inverse;
            }
            text.push_str(if motion.rapid { "G0" } else { "G1" });
            for (axis, value) in "XYZA".chars().zip(self.work_pose(motion.end).0) {
                if motion.axes.contains(axis) {
                    let value = if axis == 'A' { value } else { value / scale };
                    write!(text, " {axis}{value:.5}").unwrap();
                }
            }
            if motion.rapid {
                text.push_str(" G09");
            } else {
                let feed = if inverse {
                    60.0 / (motion.finish_time - prior_time)
                } else {
                    self.feed / scale
                };
                write!(text, " F{feed:.6}").unwrap();
                if cut_end {
                    text.push_str(" G09");
                }
            }
            text.push('\n');
            if cut_end {
                text.push_str("M5\n");
                contours.next();
            }
            prior_time = motion.finish_time;
        }
        text.push_str("M30\n");
        text
    }
}

type Key = [i64; 2];

// Shared mesh edges cancel; the remaining edges are boundaries of the planar cap.
fn cap_loops(model: &Model, frame: Frame, third: f64) -> Result<Vec<Vec<[f64; 2]>>, String> {
    let points: Vec<_> = model
        .vertices
        .iter()
        .map(|&point| frame.local(point))
        .collect();
    let mut edges = BTreeMap::new();
    let mut vertices = BTreeMap::new();
    for triangle in &model.triangles {
        let points = triangle.map(|index| points[index]);
        if points.iter().any(|point| (point[2] - third).abs() > 0.007) {
            continue;
        }
        let keys: [Key; 3] = points.map(|point| {
            [
                (point[0] * 1000.0).round() as i64,
                (point[1] * 1000.0).round() as i64,
            ]
        });
        if keys[0] == keys[1] || keys[1] == keys[2] || keys[2] == keys[0] {
            continue;
        }
        for (key, point) in keys.into_iter().zip(points) {
            vertices.entry(key).or_insert([point[0], point[1]]);
        }
        for (a, b) in [(keys[0], keys[1]), (keys[1], keys[2]), (keys[2], keys[0])] {
            *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    let mut links: BTreeMap<Key, Vec<Key>> = BTreeMap::new();
    let mut unused = BTreeSet::new();
    for ((a, b), count) in edges {
        if count > 2 {
            return Err("The selected end face contains overlapping mesh triangles.".into());
        }
        if count == 1 {
            links.entry(a).or_default().push(b);
            links.entry(b).or_default().push(a);
            unused.insert((a, b));
        }
    }
    if unused.is_empty() || links.values().any(|neighbors| neighbors.len() != 2) {
        return Err("Could not recover closed contours from the planar faces.".into());
    }
    let mut loops = Vec::new();
    while let Some(&(first, next)) = unused.first() {
        let mut contour = vec![vertices[&first]];
        let (mut a, mut b) = (first, next);
        loop {
            if !unused.remove(&(a.min(b), a.max(b))) {
                return Err("The planar contours overlap.".into());
            }
            contour.push(vertices[&b]);
            if b == first {
                break;
            }
            let neighbors = &links[&b];
            (a, b) = (
                b,
                if neighbors[0] == a {
                    neighbors[1]
                } else {
                    neighbors[0]
                },
            );
        }
        if contour.len() < 4 || area(&contour) < 0.0001 {
            return Err("A contour is too small or has too few points.".into());
        }
        loops.push(contour);
    }
    loops.sort_by(|a, b| area(b).total_cmp(&area(a)));
    Ok(loops)
}

fn area(points: &[[f64; 2]]) -> f64 {
    points
        .windows(2)
        .map(|p| p[0][0] * p[1][1] - p[0][1] * p[1][0])
        .sum::<f64>()
        .abs()
        * 0.5
}

fn inside(point: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    polygon.windows(2).fold(false, |inside, edge| {
        let [[x1, y1], [x2, y2]] = [edge[0], edge[1]];
        if (y1 > point[1]) != (y2 > point[1])
            && point[0] < x1 + (x2 - x1) * (point[1] - y1) / (y2 - y1)
        {
            !inside
        } else {
            inside
        }
    })
}

fn program(frame: Frame, initial: Pose, rotary: bool, feed: f64) -> Program {
    Program {
        moves: Vec::new(),
        labels: Vec::new(),
        contours: Vec::new(),
        frame,
        initial,
        work_offset: [0.0; 3],
        rotary,
        four_axis: false,
        leads: Leads::default(),
        lead_sides: Vec::new(),
        feed,
    }
}

fn add(run: &mut Program, end: [f64; 4], axes: &'static str, rapid: bool, seconds: f64) {
    let start = run.moves.last().map_or(run.initial, |motion| motion.end);
    if start.0 == end || seconds <= 1e-9 {
        return;
    }
    let finish_time = run.duration() + seconds;
    run.moves.push(Move {
        start,
        end: Pose(end),
        axes,
        rapid,
        finish_time,
    });
}

pub fn generate_selected(
    model: &Model,
    setup: Setup,
    sheet: bool,
    selected: Option<&[bool]>,
) -> Result<Program, String> {
    if selected.is_some_and(|values| !values.contains(&true)) {
        return Err("Select at least one contour.".into());
    }
    let fields = [
        setup.x_mm,
        setup.y_mm,
        setup.feed,
        setup.rapid,
        setup.clearance,
        setup.cut_height,
    ];
    if fields
        .iter()
        .any(|n| !n.is_finite() || *n <= 0.0 || *n > 100_000.0)
        || setup.clearance <= setup.cut_height
    {
        return Err("Check stock dimensions, feed rates, and Z clearance.".into());
    }
    let scale = if setup.source_inches { 25.4 } else { 1.0 };
    let span = model.bounds[0].map(f64::from);
    let high = model.bounds[1].map(f64::from);
    let size: [f64; 3] = std::array::from_fn(|i| (high[i] - span[i]) * scale);
    if size.iter().any(|n| *n <= 0.01 || *n > 100_000.0) {
        return Err("The model dimensions are outside the supported range.".into());
    }
    if !setup.offset_x.is_finite() || !setup.offset_y.is_finite() {
        return Err("Check the stock offsets.".into());
    }
    let layout = SetupLayout::new(model, setup, sheet);
    if (0..if sheet { 2 } else { 1 }).any(|i| {
        layout.stock_min[i] > layout.model_min[i] + 0.01
            || layout.stock_max[i] < layout.model_max[i] - 0.01
    }) {
        return Err("The part falls outside the stock. Adjust stock size or offset.".into());
    }
    let mut run = if sheet {
        sheet_program(model, setup, size, scale, selected)
    } else if let Some(section) = layout
        .structural
        .filter(|section| supports_structural_ends(section))
    {
        structural_end_program(setup, &layout, section, selected)
    } else if let Some(section) = rectangular_section(model) {
        rectangular_program(model, setup, &layout, section, selected)
    } else {
        tube_program(model, setup, size, scale, selected)
    }?;
    let origin = layout.origin(setup);
    run.work_offset = std::array::from_fn(|i| origin[i] - run.frame.origin[i]);
    Ok(run)
}

fn sheet_program(
    model: &Model,
    setup: Setup,
    size: [f64; 3],
    scale: f64,
    selected: Option<&[bool]>,
) -> Result<Program, String> {
    let z = (0..3).min_by(|&a, &b| size[a].total_cmp(&size[b])).unwrap();
    let x = (z + 1) % 3;
    let y = (z + 2) % 3;
    if size[z] >= size[x].min(size[y]) * 0.25
        || setup.x_mm + 0.01 < size[x]
        || setup.y_mm + 0.01 < size[y]
    {
        return Err("Use an axis-aligned flat sheet that fits the configured X/Y stock.".into());
    }
    let [min, max] = model.bounds;
    let frame = Frame {
        axes: [x, y, z],
        origin: [
            f64::from(min[x]) * scale,
            f64::from(min[y]) * scale,
            f64::from(max[z]) * scale,
        ],
        scale,
    };
    // A shallow pocket or bevel can create contours that do not pass through the plate.
    let mut top = cap_loops(model, frame, 0.0)?;
    let bottom = cap_loops(model, frame, -size[z])?;
    let extent = |loop_points: &Vec<[f64; 2]>| -> [f64; 4] {
        loop_points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |bounds, &[x, y]| {
                [
                    bounds[0].min(x),
                    bounds[1].min(y),
                    bounds[2].max(x),
                    bounds[3].max(y),
                ]
            },
        )
    };
    if top.len() != bottom.len()
        || top.iter().zip(&bottom).any(|(a, b)| {
            (area(a) - area(b)).abs() > 0.10_f64.max(area(a) * 0.002)
                || extent(a)
                    .into_iter()
                    .zip(extent(b))
                    .any(|(a, b)| (a - b).abs() > 0.08)
        })
    {
        return Err(
            "The sheet must have matching top and bottom profiles with through openings.".into(),
        );
    }
    let outer = top.remove(0);
    if top.iter().any(|p| !inside(p[0], &outer)) {
        return Err("This STEP has more than one outside sheet boundary.".into());
    }
    top.push(outer);
    let mut run = program(
        frame,
        Pose([0.0, 0.0, setup.clearance, 0.0]),
        false,
        setup.feed,
    );
    let mut xy = [0.0, 0.0];
    for (i, contour) in top.iter().enumerate() {
        if selected.is_some_and(|selection| selection.get(i) != Some(&true)) {
            continue;
        }
        let entry = contour[0];
        let travel = (entry[0] - xy[0]).hypot(entry[1] - xy[1]);
        add(
            &mut run,
            [entry[0], entry[1], setup.clearance, 0.0],
            "XY",
            true,
            60.0 * travel / setup.rapid,
        );
        let z_time = 60.0 * (setup.clearance - setup.cut_height) / setup.rapid;
        add(
            &mut run,
            [entry[0], entry[1], setup.cut_height, 0.0],
            "Z",
            true,
            z_time,
        );
        let start = run.moves.len();
        for pair in contour.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            add(
                &mut run,
                [b[0], b[1], setup.cut_height, 0.0],
                "XY",
                false,
                60.0 * (b[0] - a[0]).hypot(b[1] - a[1]) / setup.feed,
            );
        }
        run.contours.push(start..run.moves.len());
        add(
            &mut run,
            [entry[0], entry[1], setup.clearance, 0.0],
            "Z",
            true,
            z_time,
        );
        xy = entry;
        run.labels.push(format!("Contour {}", i + 1));
        run.lead_sides.push(if i + 1 == top.len() {
            LeadSide::Exterior
        } else {
            LeadSide::Interior
        });
    }
    if run.labels.is_empty() {
        return Err("No matching contours were selected.".into());
    }
    Ok(run)
}

fn tube_program(
    model: &Model,
    setup: Setup,
    size: [f64; 3],
    scale: f64,
    selected: Option<&[bool]>,
) -> Result<Program, String> {
    let x = (0..3).max_by(|&a, &b| size[a].total_cmp(&size[b])).unwrap();
    let y = (x + 1) % 3;
    let z = (x + 2) % 3;
    let [min, max] = model.bounds;
    let center = |i: usize| (f64::from(min[i]) + f64::from(max[i])) * scale / 2.0;
    let face = Frame {
        axes: [y, z, x],
        origin: [center(y), center(z), f64::from(min[x]) * scale],
        scale,
    };
    let caps = [0.0, size[x]].map(|station| {
        cap_loops(model, face, station)
            .ok()
            .filter(|loops| loops.len() == 2 && loops[0].len() >= 12 && loops[1].len() >= 12)
    });
    let loops =
        caps.iter().flatten().next().ok_or(
            "Rotary preview requires a round tube with at least one square, unbroken end.",
        )?;
    let radius_of = |points: &Vec<[f64; 2]>| -> Option<f64> {
        let radius = points[0][0].hypot(points[0][1]);
        points
            .iter()
            .all(|p| (p[0].hypot(p[1]) - radius).abs() <= 0.12)
            .then_some(radius)
    };
    let outer = radius_of(&loops[0]).ok_or("The outside end contour is not circular.")?;
    let inner = radius_of(&loops[1]).ok_or("The inside end contour is not circular.")?;
    if outer <= inner || setup.x_mm + 0.01 < size[x] || (setup.y_mm - 2.0 * outer).abs() > 0.25 {
        return Err(
            "Set the stock length and outside diameter to match the imported round tube.".into(),
        );
    }
    if caps.iter().flatten().any(|rings| {
        radius_of(&rings[0]).is_none_or(|radius| (radius - outer).abs() > 0.12)
            || radius_of(&rings[1]).is_none_or(|radius| (radius - inner).abs() > 0.12)
    }) {
        return Err("The round tube end profiles do not match the configured section.".into());
    }
    let frame = Frame {
        axes: [x, y, z],
        origin: [f64::from(min[x]) * scale, center(y), center(z)],
        scale,
    };
    if model.vertices.iter().any(|&point| {
        let [_, y, z] = frame.local(point);
        y.hypot(z) > outer + 0.15
    }) {
        return Err("The part extends beyond the circular stock envelope.".into());
    }
    let samples = 180;
    let height = outer + setup.cut_height;
    let clear = outer + setup.clearance;
    let z_time = 60.0 * (clear - height) / setup.rapid;
    let arc_step = outer * std::f64::consts::TAU / samples as f64;
    let mut run = None;
    let mut angle = 0.0;
    for (end, cap) in caps.iter().enumerate().rev() {
        let index = caps.len() - 1 - end;
        if selected.is_some_and(|selection| selection.get(index) != Some(&true)) {
            continue;
        }
        let station = if end == 0 { 0.0 } else { size[x] };
        let coped = cap.is_none();
        let stations = if coped {
            cope_stations(model, frame, outer, size[x], samples, end == 1)?
        } else {
            vec![station; samples + 1]
        };
        let path = run.get_or_insert_with(|| {
            program(
                frame,
                Pose([stations[0], 0.0, clear, 0.0]),
                true,
                setup.feed,
            )
        });
        let current = path
            .moves
            .last()
            .map_or(path.initial, |motion| motion.end)
            .0[0];
        add(
            path,
            [stations[0], 0.0, clear, angle],
            "X",
            true,
            60.0 * (stations[0] - current).abs() / setup.rapid,
        );
        add(path, [stations[0], 0.0, height, angle], "Z", true, z_time);
        let start = path.moves.len();
        for pair in stations.windows(2) {
            angle += 360.0 / samples as f64;
            let seconds = 60.0 * (pair[1] - pair[0]).hypot(arc_step) / setup.feed;
            add(
                path,
                [pair[1], 0.0, height, angle],
                if coped { "XA" } else { "A" },
                false,
                seconds,
            );
        }
        path.contours.push(start..path.moves.len());
        add(
            path,
            [stations[samples], 0.0, clear, angle],
            "Z",
            true,
            z_time,
        );
        path.labels.push(format!("Contour {}", index + 1));
        path.lead_sides
            .push(LeadSide::End(if end == 0 { -1.0 } else { 1.0 }));
    }
    run.ok_or_else(|| "No matching contours were selected.".into())
}

fn cope_stations(
    model: &Model,
    frame: Frame,
    radius: f64,
    length: f64,
    count: usize,
    positive_end: bool,
) -> Result<Vec<f64>, String> {
    use std::f64::consts::{PI, TAU};
    let step = TAU / count as f64;
    let mut stations = vec![f64::INFINITY; count];
    for edge in &model.edges {
        let points: Vec<_> = edge.iter().map(|&point| frame.local(point)).collect();
        // Ignore longitudinal seams and inner-wall edges. A cope must be a closed loop on the outer cylinder.
        if !points.iter().all(|&[x, y, z]| {
            (if positive_end {
                x > length * 0.65
            } else {
                x < length * 0.35
            }) && (y.hypot(z) - radius).abs() < 0.025
        }) {
            continue;
        }
        for pair in points.windows(2) {
            let [[x0, y0, z0], [x1, y1, z1]] = [pair[0], pair[1]];
            let a = y0.atan2(z0).rem_euclid(TAU);
            let b = a + (y1.atan2(z1) - a + PI).rem_euclid(TAU) - PI;
            if (b - a).abs() < 1e-8 {
                continue;
            }
            let start = ((a.min(b) - 1e-8) / step).ceil() as i32;
            let end = ((a.max(b) + 1e-8) / step).floor() as i32;
            for grid in start..=end {
                let fraction = ((f64::from(grid) * step - a) / (b - a)).clamp(0.0, 1.0);
                let index = grid.rem_euclid(count as i32) as usize;
                let station = x0 + fraction * (x1 - x0);
                if stations[index].is_finite() && (stations[index] - station).abs() > 0.1 {
                    return Err("The cope has multiple axial positions at the same angle.".into());
                }
                stations[index] = station;
            }
        }
    }
    if stations.iter().any(|station| !station.is_finite()) {
        return Err("The STEP cope does not have a complete supported outside contour.".into());
    }
    stations.push(stations[0]);
    Ok(stations)
}

/// Square-end loops recovered from the STEP in its source units.
pub struct RectSection {
    pub outer: Vec<[f64; 2]>,
    pub inner: Vec<[f64; 2]>,
}

pub fn rectangular_section(model: &Model) -> Option<&RectSection> {
    model
        .rect_section
        .get_or_init(|| {
            let [low, high] = model.bounds;
            let spans = [0, 1, 2].map(|i| f64::from(high[i]) - f64::from(low[i]));
            let x = (0..3).max_by(|&a, &b| spans[a].total_cmp(&spans[b]))?;
            let (y, z) = ((x + 1) % 3, (x + 2) % 3);
            let cap = Frame {
                axes: [y, z, x],
                origin: [
                    (f64::from(low[y]) + f64::from(high[y])) * 0.5,
                    (f64::from(low[z]) + f64::from(high[z])) * 0.5,
                    f64::from(low[x]),
                ],
                scale: 1.0,
            };
            let section = [spans[y] * 0.5, spans[z] * 0.5];
            let rectangular = |points: &[[f64; 2]]| {
                if area(points) < 3.2 * section[0] * section[1] {
                    return false;
                }
                (0..2).all(|axis| {
                    [-1.0, 1.0].into_iter().all(|sign| {
                        let boundary = section[axis] * sign;
                        let other = 1 - axis;
                        let flat: f64 = points
                            .windows(2)
                            .filter(|edge| {
                                edge.iter()
                                    .all(|p| (p[axis] - boundary).abs() < section[axis] * 0.002)
                            })
                            .map(|edge| (edge[1][other] - edge[0][other]).abs())
                            .sum();
                        flat > section[other] * 0.5
                    })
                })
            };
            [0.0, spans[x]].into_iter().find_map(|station| {
                let Ok(loops) = cap_loops(model, cap, station) else {
                    return None;
                };
                let [outer, inner]: [Vec<[f64; 2]>; 2] = loops.try_into().ok()?;
                if rectangular(&outer)
                    && inside([0.0, 0.0], &inner)
                    && inner.iter().all(|&p| inside(p, &outer))
                {
                    Some(RectSection { outer, inner })
                } else {
                    None
                }
            })
        })
        .as_ref()
}

struct EndPlane {
    coefficients: [f64; 3],
    area: f64,
    min: [f64; 2],
    max: [f64; 2],
}

impl EndPlane {
    fn station(&self, [y, z]: [f64; 2]) -> f64 {
        let [a, b, c] = self.coefficients;
        a + b * y + c * z
    }
}

fn rectangular_ends(
    model: &Model,
    frame: Frame,
    length: f64,
    rim: &[[f64; 2]],
    wall_area: f64,
) -> Result<[EndPlane; 2], String> {
    let vertices: Vec<_> = model.vertices.iter().map(|&p| frame.local(p)).collect();
    let mut planes: Vec<EndPlane> = Vec::new();
    for triangle in &model.triangles {
        let [p, q, r] = triangle.map(|i| vertices[i]);
        let u: [f64; 3] = std::array::from_fn(|i| q[i] - p[i]);
        let v: [f64; 3] = std::array::from_fn(|i| r[i] - p[i]);
        let nx = u[1] * v[2] - u[2] * v[1];
        if nx.abs() < 1e-6 {
            continue;
        }
        let b = (u[0] * v[2] - u[2] * v[0]) / nx;
        let c = (u[1] * v[0] - u[0] * v[1]) / nx;
        if b.hypot(c) > 8.0 {
            continue;
        }
        let a = p[0] - b * p[1] - c * p[2];
        let coefficients = [a, b, c];
        let found = planes.iter_mut().find(|plane| {
            let [x, y, z] = plane.coefficients;
            (a - x).abs() < 0.03 && (b - y).abs() < 0.002 && (c - z).abs() < 0.002
        });
        let plane = match found {
            Some(plane) => plane,
            None => {
                planes.push(EndPlane {
                    coefficients,
                    area: 0.0,
                    min: [f64::INFINITY; 2],
                    max: [f64::NEG_INFINITY; 2],
                });
                planes.last_mut().unwrap()
            }
        };
        plane.area += nx.abs() * 0.5;
        for point in [p, q, r] {
            for i in 0..2 {
                plane.min[i] = plane.min[i].min(point[i + 1]);
                plane.max[i] = plane.max[i].max(point[i + 1]);
            }
        }
    }
    let half_widths: [f64; 2] = [0, 1].map(|i| rim.iter().map(|p| p[i].abs()).fold(0.0, f64::max));
    let mut ends = [None, None];
    for plane in planes {
        if (plane.area - wall_area).abs() > wall_area * 0.12
            || (0..2).any(|i| {
                (plane.min[i] + half_widths[i]).abs() > 0.15
                    || (plane.max[i] - half_widths[i]).abs() > 0.15
            })
        {
            continue;
        }
        let mut stations = rim.iter().map(|&point| plane.station(point));
        let first = stations.next().unwrap();
        let (lo, hi) = stations.fold((first, first), |(lo, hi), x| (lo.min(x), hi.max(x)));
        if lo >= -0.15 && hi <= length + 0.15 {
            let end = if lo.abs() < 0.15 && hi < length * 0.75 {
                0
            } else if (hi - length).abs() < 0.15 && lo > length * 0.25 {
                1
            } else {
                continue;
            };
            if ends[end].is_some() {
                return Err("Multiple planar faces match the same rectangular tube end.".into());
            }
            ends[end] = Some(plane);
        }
    }
    let [Some(near), Some(far)] = ends else {
        return Err("Could not confirm both planar rectangular tube end contours.".into());
    };
    Ok([near, far])
}

fn rectangular_program(
    model: &Model,
    setup: Setup,
    layout: &SetupLayout,
    section: &RectSection,
    selected: Option<&[bool]>,
) -> Result<Program, String> {
    let scale = if setup.source_inches { 25.4 } else { 1.0 };
    let rim: Vec<_> = section.outer.iter().map(|p| p.map(|v| v * scale)).collect();
    let length = layout.model_max[0] - layout.model_min[0];
    let frame = Frame {
        axes: layout.axes,
        scale,
        origin: [
            layout.model_min[0],
            (layout.model_min[1] + layout.model_max[1]) * 0.5,
            (layout.model_min[2] + layout.model_max[2]) * 0.5,
        ],
    };
    let area_wall = area(&rim) - area(&section.inner) * scale * scale;
    let ends = rectangular_ends(model, frame, length, &rim, area_wall)?;
    let signed_twice_area: f64 = rim
        .windows(2)
        .map(|e| e[0][0] * e[1][1] - e[0][1] * e[1][0])
        .sum();
    let direction = signed_twice_area.signum();
    let n = rim.len() - 1;
    let normal = |p: [f64; 2], q: [f64; 2]| {
        let [dy, dz] = [q[0] - p[0], q[1] - p[1]];
        let length = dy.hypot(dz);
        [direction * dz / length, -direction * dy / length]
    };
    let flat_angles: Vec<_> = rim
        .windows(2)
        .map(|edge| {
            let [p, q] = [edge[0], edge[1]];
            let dy = (p[0] - q[0]).abs();
            let dz = (p[1] - q[1]).abs();
            let [ny, nz] = normal(p, q);
            (dy.min(dz) < 1e-6).then_some(ny.atan2(nz).to_degrees())
        })
        .collect();
    let vertex_angles: Vec<_> = (0..n)
        .map(|i| {
            let previous = (i + n - 1) % n;
            if let Some(angle) = flat_angles[previous].or(flat_angles[i]) {
                return angle;
            }
            let a = normal(rim[previous], rim[i]);
            let b = normal(rim[i], rim[i + 1]);
            (a[0] + b[0]).atan2(a[1] + b[1]).to_degrees()
        })
        .collect();
    // Keep A fixed from one end of a straight wall to the other. Insert
    // separate rotary samples at a sharp corner and blend normals along arcs.
    let mut profile = vec![(rim[0], flat_angles[0].unwrap_or(vertex_angles[0]))];
    for (i, edge) in rim.windows(2).enumerate() {
        let start_angle = flat_angles[i].unwrap_or(vertex_angles[i]);
        let end_angle = flat_angles[i].unwrap_or(vertex_angles[(i + 1) % n]);
        for (from, to, target) in [
            (edge[0], edge[0], start_angle),
            (edge[0], edge[1], end_angle),
        ] {
            let previous = profile.last().unwrap().1;
            let turn = (target - previous + 180.0).rem_euclid(360.0) - 180.0;
            if from == to && turn.abs() < 1e-9 {
                continue;
            }
            let steps = (turn.abs() / 3.0).ceil().max(1.0) as usize;
            for step in 1..=steps {
                let t = step as f64 / steps as f64;
                let point = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t);
                profile.push((point, previous + turn * t));
            }
        }
    }
    let (start, start_angle) = profile[0];
    let last_angle = profile.last().unwrap().1;
    let turn = (start_angle - last_angle + 180.0).rem_euclid(360.0) - 180.0;
    let steps = (turn.abs() / 3.0).ceil() as usize;
    for step in 1..=steps {
        profile.push((start, last_angle + turn * step as f64 / steps as f64));
    }
    let clear = rim.iter().map(|p| p[0].hypot(p[1])).fold(0.0, f64::max) + setup.clearance;
    let inner: Vec<_> = section.inner.iter().map(|p| p.map(|v| v * scale)).collect();
    // Cut openings before releasing the part at its ends.
    let mut openings = rectangular_openings(model, frame, &rim, &inner, scale);
    let axial_extent = |points: &Vec<[f64; 4]>| {
        points
            .iter()
            .map(|point| point[0])
            .fold(f64::NEG_INFINITY, f64::max)
    };
    openings.sort_by(|a, b| axial_extent(b).total_cmp(&axial_extent(a)));
    let mut run = None;
    let count = openings.len();
    for (i, mut points) in openings.into_iter().enumerate() {
        if selected.is_some_and(|s| s.get(i) != Some(&true)) {
            continue;
        }
        let distances: Vec<_> = points
            .windows(2)
            .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
            .collect();
        append_four_axis_contour(
            &mut run,
            frame,
            setup,
            &mut points,
            distances.into_iter(),
            clear,
            i,
            LeadSide::Interior,
        )?;
    }
    for (i, end) in ends.iter().enumerate().rev() {
        let index = count + ends.len() - 1 - i;
        if selected.is_some_and(|s| s.get(index) != Some(&true)) {
            continue;
        }
        let mut points: Vec<_> = profile
            .iter()
            .map(|&(rim, angle)| {
                let (sin, cos) = angle.to_radians().sin_cos();
                let [y, z] = rim;
                [
                    end.station(rim),
                    y * cos - z * sin,
                    y * sin + z * cos,
                    angle,
                ]
            })
            .collect();
        let distances: Vec<_> = points
            .windows(2)
            .zip(profile.windows(2))
            .map(|(pair, edge)| {
                let [u, v] = [edge[0].0, edge[1].0];
                let distance = (pair[1][0] - pair[0][0]).hypot((v[0] - u[0]).hypot(v[1] - u[1]));
                let rotation = (edge[1].1 - edge[0].1).abs();
                distance.max(setup.feed * rotation / 1800.0)
            })
            .collect();
        append_four_axis_contour(
            &mut run,
            frame,
            setup,
            &mut points,
            distances.into_iter(),
            clear,
            index,
            LeadSide::End(if i == 0 { -1.0 } else { 1.0 }),
        )?;
    }
    run.ok_or_else(|| "No matching contours were selected.".into())
}

fn rectangular_openings(
    model: &Model,
    frame: Frame,
    rim: &[[f64; 2]],
    inner: &[[f64; 2]],
    scale: f64,
) -> Vec<Vec<[f64; 4]>> {
    let mut paths = Vec::new();
    let extent = |points: &[[f64; 2]]| {
        [0, 1].map(|axis| {
            points
                .iter()
                .map(|p| p[axis])
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], value| {
                    [lo.min(value), hi.max(value)]
                })
        })
    };
    let outer_limits = extent(rim);
    let inner_limits = extent(inner);
    for wall in 0..2 {
        let lateral = 1 - wall;
        let indices = [0, lateral + 1, wall + 1];
        let wall_frame = Frame {
            axes: indices.map(|i| frame.axes[i]),
            origin: indices.map(|i| frame.origin[i]),
            scale,
        };
        for side in 0..2 {
            let outer = outer_limits[wall][side];
            let inside_station = inner_limits[wall][side];
            let Ok(outer_loops) = cap_loops(model, wall_frame, outer) else {
                continue;
            };
            let Ok(inner_loops) = cap_loops(model, wall_frame, inside_station) else {
                continue;
            };
            let sign = if side == 0 { -1.0 } else { 1.0 };
            let angle: f64 = if wall == 0 {
                sign * 90.0
            } else if side == 0 {
                180.0
            } else {
                0.0
            };
            let (sin, cos) = angle.to_radians().sin_cos();
            for contour in outer_loops.iter().skip(1) {
                if !inside(contour[0], &outer_loops[0]) {
                    continue;
                }
                let limits = extent(contour);
                let contour_area = area(contour);
                if !inner_loops.iter().skip(1).any(|other| {
                    inside(other[0], &inner_loops[0])
                        && (area(other) - contour_area).abs() < 0.12_f64.max(contour_area * 0.01)
                        && extent(other)
                            .into_iter()
                            .flatten()
                            .zip(limits.into_iter().flatten())
                            .all(|(a, b)| (a - b).abs() < 0.15)
                }) {
                    continue;
                }
                paths.push(
                    contour
                        .iter()
                        .map(|&[x, other]| {
                            let (y, z) = if wall == 0 {
                                (outer, other)
                            } else {
                                (other, outer)
                            };
                            [x, y * cos - z * sin, y * sin + z * cos, angle]
                        })
                        .collect(),
                );
            }
        }
    }
    paths
}

#[cfg(test)]
mod rectangular_motion_tests {
    use super::*;

    #[test]
    #[ignore = "requires OPENCAM_PROTOTYPE pointing to the prototype with its STEP fixtures"]
    fn square_and_rectangular_ends_track_the_perimeter() {
        let root = std::path::PathBuf::from(std::env::var_os("OPENCAM_PROTOTYPE").unwrap());
        for filename in [
            "2x3 Tube test.step",
            "fixtures/expanded/Square/2x2-wall-0.188-L14.step",
            "fixtures/expanded/Rectangular/2x3-wall-0.125-L12.step",
            "fixtures/OpenCAM logo 2x3 tube.step",
        ] {
            let model = Model::read(&root.join(filename)).unwrap();
            let scale = if model.source_inches { 25.4 } else { 1.0 };
            let mut spans =
                [0, 1, 2].map(|i| f64::from(model.bounds[1][i] - model.bounds[0][i]) * scale);
            spans.sort_by(f64::total_cmp);
            let setup = Setup {
                x_mm: spans[2] + 25.4,
                y_mm: spans[1],
                source_inches: model.source_inches,
                ..Setup::default()
            };
            let program = generate_selected(&model, setup, false, None).unwrap();
            let section = rectangular_section(&model).unwrap();
            for range in &program.contours[program.contours.len() - 2..] {
                let moves = &program.moves[range.clone()];
                let mut flats = BTreeSet::new();
                for motion in moves {
                    let a = motion.start.0;
                    let b = motion.end.0;
                    assert!((a[3] - b[3]).abs() <= 3.000001, "{filename}");
                    if (a[3] - b[3]).abs() < 1e-6 && (a[1] - b[1]).abs() > 1.0 {
                        assert!((a[2] - b[2]).abs() <= 0.01, "{filename}");
                        flats.insert((a[3].rem_euclid(360.0) / 90.0).round() as i32 % 4);
                    }
                    let mut pose = Pose(std::array::from_fn(|i| (a[i] + b[i]) * 0.5));
                    pose.0[2] -= setup.cut_height;
                    let point = program.display_point(pose);
                    let [_, y, z] = program.frame.local(point);
                    let rim_distance = section
                        .outer
                        .windows(2)
                        .map(|edge| {
                            let [u, v] = [edge[0].map(|x| x * scale), edge[1].map(|x| x * scale)];
                            let d = [v[0] - u[0], v[1] - u[1]];
                            let t = (((y - u[0]) * d[0] + (z - u[1]) * d[1])
                                / (d[0] * d[0] + d[1] * d[1]))
                                .clamp(0.0, 1.0);
                            (y - u[0] - t * d[0]).hypot(z - u[1] - t * d[1])
                        })
                        .fold(f64::INFINITY, f64::min);
                    assert!(
                        rim_distance < 0.12,
                        "{filename}: {rim_distance} mm from rim"
                    );
                    let (basis, shift) = program.rotary_display_transform(pose.0[3]);
                    let machine_point = program.machine_display_point(pose);
                    for i in 0..3 {
                        let rotated =
                            shift[i] + (0..3).map(|j| basis[j][i] * point[j]).sum::<f32>();
                        assert!((rotated - machine_point[i]).abs() < 0.0001, "{filename}");
                    }
                }
                assert_eq!(flats.len(), 4, "{filename}");
                let angle = moves.last().unwrap().end.0[3] - moves[0].start.0[3];
                assert!((angle.abs() - 360.0).abs() < 1e-6, "{filename}");
            }
            assert!(program.render_mach4(true).contains(" Y"));
        }
    }
}

pub fn supports_structural_ends(section: &crate::geometry::StructuralSection) -> bool {
    matches!(section.kind, "Angle iron" | "Channel")
}

fn structural_end_program(
    setup: Setup,
    layout: &SetupLayout<'_>,
    section: &crate::geometry::StructuralSection,
    selected: Option<&[bool]>,
) -> Result<Program, String> {
    let frame = Frame {
        axes: layout.axes,
        scale: layout.scale,
        origin: [
            layout.model_min[0],
            (layout.model_min[1] + layout.model_max[1]) * 0.5,
            (layout.model_min[2] + layout.model_max[2]) * 0.5,
        ],
    };
    let rim: Vec<_> = section
        .outline
        .iter()
        .map(|p| {
            [
                p[0] * frame.scale - frame.origin[1],
                p[1] * frame.scale - frame.origin[2],
            ]
        })
        .collect();
    let n = rim.len();
    let area: f64 = (0..n)
        .map(|i| {
            let [y, z] = rim[i];
            let [next_y, next_z] = rim[(i + 1) % n];
            y * next_z - z * next_y
        })
        .sum();
    let winding = area.signum();
    let mut flats = [[None, None]; 2];
    for fixed in 0..2 {
        let lo = layout.model_min[fixed + 1] - frame.origin[fixed + 1];
        let hi = layout.model_max[fixed + 1] - frame.origin[fixed + 1];
        for (side, edge) in [lo, hi].into_iter().enumerate() {
            flats[fixed][side] = (0..n)
                .filter_map(|i| {
                    let p = rim[i];
                    let q = rim[(i + 1) % n];
                    let length = (q[1 - fixed] - p[1 - fixed]).abs();
                    (length > 0.01
                        && (p[fixed] - edge).abs() < 0.01
                        && (q[fixed] - edge).abs() < 0.01)
                        .then_some((i, length))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1));
        }
    }
    let channel = section.kind == "Channel";
    let ends = if channel {
        // The flange exteriors are the pair of opposite extreme flats
        // with the largest shared fraction of the transverse span.
        (0..2)
            .filter_map(|fixed| {
                let [(first, near), (last, far)] = [flats[fixed][0]?, flats[fixed][1]?];
                let across = 2 - fixed;
                let span = layout.model_max[across] - layout.model_min[across];
                Some((first, last, near.min(far) / span))
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(a, b, _)| (a, b))
    } else {
        let longest = |fixed: usize| {
            flats[fixed]
                .into_iter()
                .flatten()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        };
        longest(0).zip(longest(1))
    };
    let Some((first, last)) = ends else {
        return Err(format!(
            "Could not identify the outside faces of the {}.",
            section.kind
        ));
    };
    let route = |reverse: bool| {
        let mut segments = Vec::new();
        let mut i = first;
        loop {
            let (mut p, mut q) = (rim[i], rim[(i + 1) % n]);
            if reverse {
                std::mem::swap(&mut p, &mut q);
            }
            let [dy, dz] = [q[0] - p[0], q[1] - p[1]];
            let length = dy.hypot(dz);
            if length > 1e-6 {
                let sign = if reverse { -winding } else { winding };
                let angle = (sign * dz).atan2(-sign * dy).to_degrees();
                segments.push((p, q, angle, length));
            }
            if i == last {
                break;
            }
            i = if reverse {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            };
        }
        segments
    };
    let forward = route(false);
    let reverse = route(true);
    let supports_contact = |[y, z]: [f64; 2], angle: f64| {
        let (sin, cos) = angle.to_radians().sin_cos();
        rim.iter()
            .all(|p| (p[0] - y) * sin + (p[1] - z) * cos <= 0.01)
    };
    let total = |segments: &[(_, _, _, f64)]| segments.iter().map(|s| s.3).sum::<f64>();
    let segments = if channel {
        [forward, reverse]
            .into_iter()
            .find(|segments| {
                segments.len() >= 3
                    && segments
                        .iter()
                        .all(|&(start, _, angle, _)| supports_contact(start, angle))
            })
            .ok_or("Could not trace the channel web and both flanges from the exterior.")?
    } else if total(&forward) <= total(&reverse) {
        forward
    } else {
        reverse
    };
    let max_radius = rim.iter().map(|p| p[0].hypot(p[1])).fold(0.0, f64::max);
    let clear = max_radius + setup.clearance;
    // Bound the inward chord error of each interpolated rotary segment.
    let corner_step = if channel {
        3.0_f64.min((2.0 * setup.cut_height / max_radius).sqrt().to_degrees())
    } else {
        3.0
    };
    let length = layout.model_max[0] - frame.origin[0];
    let mut run = None;
    for (index, (station, sign)) in [(length, 1.0), (0.0, -1.0)].into_iter().enumerate() {
        if selected.is_some_and(|flags| flags.get(index) != Some(&true)) {
            continue;
        }
        let pose = |[y, z]: [f64; 2], angle: f64| {
            let (sin, cos) = angle.to_radians().sin_cos();
            [station, y * cos - z * sin, y * sin + z * cos, angle]
        };
        let mut angle = segments[0].2;
        let mut points = vec![pose(segments[0].0, angle)];
        let mut distances = Vec::new();
        for &(start, end, raw_angle, distance) in &segments {
            let turn = (raw_angle - angle + 180.0).rem_euclid(360.0) - 180.0;
            let steps = (turn.abs() / corner_step).ceil() as usize;
            for step in 1..=steps {
                let sample_angle = angle + turn * step as f64 / steps as f64;
                if channel && !supports_contact(start, sample_angle) {
                    return Err(
                        "Channel corner rotation would place stock above the torch contact plane."
                            .into(),
                    );
                }
                points.push(pose(start, sample_angle));
                // Equivalent distance for a 30°/s corner move under inverse-time feed.
                distances.push(setup.feed * turn.abs() / (1800.0 * steps as f64));
            }
            angle += turn;
            points.push(pose(end, angle));
            distances.push(distance);
        }
        append_four_axis_contour(
            &mut run,
            frame,
            setup,
            &mut points,
            distances.into_iter(),
            clear,
            index,
            LeadSide::StructuralEdge(sign),
        )?;
    }
    run.ok_or_else(|| "No matching structural end contours were selected.".into())
}

fn append_four_axis_contour(
    run: &mut Option<Program>,
    frame: Frame,
    setup: Setup,
    points: &mut [[f64; 4]],
    distances: impl Iterator<Item = f64>,
    clear: f64,
    index: usize,
    side: LeadSide,
) -> Result<(), String> {
    let previous_angle = run
        .as_ref()
        .and_then(|p| p.moves.last())
        .map_or(points[0][3], |m| m.end.0[3]);
    let turns = ((previous_angle - points[0][3]) / 360.0).round() * 360.0;
    for point in points.iter_mut() {
        point[2] += setup.cut_height;
        point[3] += turns;
    }
    if points.iter().flatten().any(|v| !v.is_finite()) || points.iter().any(|p| p[2] >= clear) {
        return Err("The toolpath exceeds the stock clearance.".into());
    }
    let [x, y, z, a] = points[0];
    let path = run.get_or_insert_with(|| {
        let mut result = program(frame, Pose([x, y, clear, a]), true, setup.feed);
        result.four_axis = true;
        result
    });
    let last = path.moves.last().map_or(path.initial, |m| m.end).0;
    add(
        path,
        [last[0], last[1], clear, a],
        "A",
        true,
        (a - last[3]).abs() / 30.0,
    );
    add(
        path,
        [x, y, clear, a],
        "XY",
        true,
        60.0 * (x - last[0]).hypot(y - last[1]) / setup.rapid,
    );
    add(path, points[0], "Z", true, 60.0 * (clear - z) / setup.rapid);
    let start = path.moves.len();
    for (&point, distance) in points.iter().skip(1).zip(distances) {
        add(path, point, "XYZA", false, 60.0 * distance / setup.feed);
    }
    path.contours.push(start..path.moves.len());
    let [x, y, z, a] = *points.last().unwrap();
    add(
        path,
        [x, y, clear, a],
        "Z",
        true,
        60.0 * (clear - z) / setup.rapid,
    );
    path.labels.push(format!("Contour {}", index + 1));
    path.lead_sides.push(side);
    Ok(())
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Lead {
    pub enabled: bool,
    pub length: f64,
    pub angle: f64,
}

impl Default for Lead {
    fn default() -> Self {
        Self {
            enabled: false,
            length: 5.0,
            angle: 45.0,
        }
    }
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Leads {
    pub entry: Lead,
    pub exit: Lead,
}

impl Leads {
    pub fn structural_edge_defaults() -> Self {
        Self {
            entry: Lead {
                enabled: true,
                length: 5.08,
                angle: 45.0,
            },
            exit: Lead {
                enabled: true,
                length: 0.762,
                angle: 45.0,
            },
        }
    }
}

#[derive(Clone, Copy)]
enum LeadSide {
    Interior,
    Exterior,
    End(f64),
    StructuralEdge(f64),
}

impl Program {
    pub fn structural_edge_cuts(&self) -> bool {
        self.lead_sides
            .iter()
            .any(|side| matches!(side, LeadSide::StructuralEdge(_)))
    }

    pub fn with_leads(self, setup: Setup, leads: Leads) -> Result<Self, String> {
        if !leads.entry.enabled && !leads.exit.enabled {
            return Ok(Self { leads, ..self });
        }
        let clear = self
            .moves
            .iter()
            .filter(|motion| motion.rapid)
            .map(|motion| motion.start.0[2].max(motion.end.0[2]))
            .fold(self.initial.0[2], f64::max);
        let axes = if self.four_axis {
            "XYZA"
        } else if self.rotary {
            "XZA"
        } else {
            "XY"
        };
        let mut result = program(self.frame, self.initial, self.rotary, self.feed);
        result.work_offset = self.work_offset;
        result.four_axis = self.four_axis;
        result.leads = leads;
        for (index, range) in self.contours.iter().enumerate() {
            let moves = &self.moves[range.clone()];
            let mut points = vec![moves[0].start.0];
            points.extend(moves.iter().map(|motion| motion.end.0));
            let label = &self.labels[index];
            let entry = lead_point(&self, &points, self.lead_sides[index], leads.entry, true)
                .ok_or_else(|| {
                    format!("{label}: lead-in does not fit. Shorten it or change its angle.")
                })?;
            let exit = lead_point(&self, &points, self.lead_sides[index], leads.exit, false)
                .ok_or_else(|| {
                    format!("{label}: lead-out does not fit. Shorten it or change its angle.")
                })?;
            let [x, y, z, a] = entry;
            if z >= clear || exit[2] >= clear {
                return Err(format!("{label}: lead exceeds travel clearance."));
            }
            if result.moves.is_empty() {
                result.initial = Pose([x, y, clear, a]);
            }
            let previous = result
                .moves
                .last()
                .map_or(result.initial, |motion| motion.end)
                .0;
            if self.rotary {
                add(
                    &mut result,
                    [previous[0], previous[1], clear, a],
                    "A",
                    true,
                    (a - previous[3]).abs() / 30.0,
                );
            }
            add(
                &mut result,
                [x, y, clear, a],
                if self.rotary && !self.four_axis {
                    "X"
                } else {
                    "XY"
                },
                true,
                60.0 * (x - previous[0]).hypot(y - previous[1]) / setup.rapid,
            );
            add(
                &mut result,
                entry,
                "Z",
                true,
                60.0 * (clear - z) / setup.rapid,
            );
            let start = result.moves.len();
            let lead_length = |lead: [f64; 4], cut: [f64; 4], nominal: f64| {
                if matches!(self.lead_sides[index], LeadSide::StructuralEdge(_)) {
                    (lead[0] - cut[0]).hypot(lead[1] - cut[1])
                } else {
                    nominal
                }
            };
            if leads.entry.enabled {
                add(
                    &mut result,
                    points[0],
                    axes,
                    false,
                    60.0 * lead_length(entry, points[0], leads.entry.length) / self.feed,
                );
            }
            for (i, motion) in moves.iter().enumerate() {
                let previous_time = range
                    .start
                    .checked_add(i)
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| self.moves.get(i))
                    .map_or(0.0, |m| m.finish_time);
                add(
                    &mut result,
                    motion.end.0,
                    motion.axes,
                    false,
                    motion.finish_time - previous_time,
                );
            }
            if leads.exit.enabled {
                add(
                    &mut result,
                    exit,
                    axes,
                    false,
                    60.0 * lead_length(exit, *points.last().unwrap(), leads.exit.length)
                        / self.feed,
                );
            }
            result.contours.push(start..result.moves.len());
            add(
                &mut result,
                [exit[0], exit[1], clear, exit[3]],
                "Z",
                true,
                60.0 * (clear - exit[2]) / setup.rapid,
            );
            result.labels.push(label.clone());
            result.lead_sides.push(self.lead_sides[index]);
        }
        Ok(result)
    }
}

fn lead_point(
    program: &Program,
    points: &[[f64; 4]],
    side: LeadSide,
    lead: Lead,
    entering: bool,
) -> Option<[f64; 4]> {
    let end = points.len() - 1;
    let (at, neighbor) = if entering {
        (points[0], points[1])
    } else {
        (points[end], points[end - 1])
    };
    if !lead.enabled {
        return Some(at);
    }
    if !lead.length.is_finite() || lead.length <= 0.0 || !(1.0..=135.0).contains(&lead.angle) {
        return None;
    }
    let (sin, cos) = lead.angle.to_radians().sin_cos();
    match side {
        LeadSide::StructuralEdge(sign) => {
            const EDGE_LIMIT: f64 = 1.5875;
            let direction = (neighbor[1] - at[1]).signum();
            let mut lead_point = at;
            if entering {
                let length = lead.length.min(EDGE_LIMIT / cos.abs());
                lead_point[0] += sign * length * sin;
                lead_point[1] -= direction * length * cos;
            } else {
                lead_point[1] -= direction * lead.length.min(EDGE_LIMIT);
            }
            Some(lead_point)
        }
        LeadSide::End(sign) => {
            let forward = if entering { cos < 0.0 } else { cos >= 0.0 };
            let mut distance = lead.length * cos.abs();
            for i in 0..end {
                let (a, b) = if forward {
                    (points[i], points[i + 1])
                } else {
                    (points[end - i], points[end - i - 1])
                };
                let [p, q] = [
                    program.display_point(Pose(a)),
                    program.display_point(Pose(b)),
                ];
                let segment = p
                    .iter()
                    .zip(q)
                    .map(|(u, v)| f64::from(*u - v).powi(2))
                    .sum::<f64>()
                    .sqrt()
                    * program.frame.scale;
                if segment < 1e-9 {
                    continue;
                }
                if distance <= segment {
                    let t = distance / segment;
                    let mut point: [f64; 4] = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * t);
                    point[3] += at[3]
                        - if forward {
                            points[0][3]
                        } else {
                            points[end][3]
                        };
                    point[0] += sign * lead.length * sin;
                    return Some(point);
                }
                distance -= segment;
            }
            None
        }
        LeadSide::Interior | LeadSide::Exterior => {
            let polygon: Vec<_> = points.iter().map(|p| [p[0], p[1]]).collect();
            let orientation: f64 = polygon
                .windows(2)
                .map(|e| e[0][0] * e[1][1] - e[1][0] * e[0][1])
                .sum();
            let [dx, dy] = [neighbor[0] - at[0], neighbor[1] - at[1]];
            let length = dx.hypot(dy);
            if length < 0.001 {
                return None;
            }
            let interior = matches!(side, LeadSide::Interior);
            let sign = orientation.signum()
                * if entering { 1.0 } else { -1.0 }
                * if interior { 1.0 } else { -1.0 };
            for tangent in [-cos, cos] {
                let [x, y] = [
                    lead.length * (tangent * dx - sign * sin * dy) / length,
                    lead.length * (tangent * dy + sign * sin * dx) / length,
                ];
                if (1..=16).all(|i| {
                    let t = f64::from(i) / 16.0;
                    inside([at[0] + t * x, at[1] + t * y], &polygon) == interior
                }) {
                    return Some([at[0] + x, at[1] + y, at[2], at[3]]);
                }
            }
            None
        }
    }
}

pub fn generate_nest(
    model: &Model,
    components: &[std::sync::Arc<Model>],
    setup: Setup,
    selected: Option<&[bool]>,
    preview: bool,
) -> Result<Program, String> {
    if !setup.nest_gap.is_finite() || !(0.0..=1000.0).contains(&setup.nest_gap) {
        return Err("The part gap must be between 0 and 1000 mm.".into());
    }
    let nest = crate::nesting::layout_with_gap(model, components, setup.nest_gap);
    let mut main_layout = SetupLayout::new(model, setup, false);
    let length = f64::from(nest.length_mm);
    if !main_layout.apply_nest(setup, length) && !preview {
        return Err(format!(
            "The nest needs {length:.1} mm plus the stock offset. Edit Setup to fit the parts."
        ));
    }
    let scale = if setup.source_inches { 25.4 } else { 1.0 };
    let source_scale: f64 = if model.source_inches { 25.4 } else { 1.0 };
    if (scale - source_scale).abs() > 0.01 {
        return Err("Use the detected STEP units for a nested setup.".into());
    }
    let x = main_layout.axes[0];
    let mut templates = std::collections::HashMap::new();
    let mut paths = Vec::with_capacity(nest.instances.len());
    for instance in &nest.instances {
        let part = instance.model;
        if part
            .structural_section
            .as_ref()
            .is_some_and(supports_structural_ends)
        {
            return Err("Structural end toolpaths currently require a single component.".into());
        }
        let source_inches = part.source_inches;
        let units = if source_inches { 25.4 } else { 1.0 };
        let mut part_setup = setup;
        let spans = [0, 1, 2].map(|i| f64::from(part.bounds[1][i] - part.bounds[0][i]) * units);
        let long = (0..3)
            .max_by(|&a, &b| spans[a].total_cmp(&spans[b]))
            .unwrap();
        let source_y = (long + 1) % 3;
        let swapped = instance.basis[source_y][main_layout.axes[1]].abs() < 0.01;
        let dims = if swapped {
            [spans[(long + 2) % 3], spans[source_y]]
        } else {
            [spans[source_y], spans[(long + 2) % 3]]
        };
        if (0..2).any(|i| {
            (dims[i] - (main_layout.model_max[i + 1] - main_layout.model_min[i + 1])).abs() > 0.25
        }) || rectangular_section(part).is_some() != main_layout.rectangular
        {
            return Err(format!(
                "{} does not match the main stock section.",
                part.name
            ));
        }
        if let std::collections::hash_map::Entry::Vacant(entry) = templates.entry(part.id) {
            part_setup.source_inches = source_inches;
            part_setup.x_mm = spans[long] + 25.4;
            part_setup.offset_x = 0.0;
            let program = generate_selected(part, part_setup, false, None)
                .map_err(|error| format!("{}: {error}", part.name))?;
            entry.insert(program);
        }
        let dx = f64::from(instance.point(part.bounds[0])[x] - model.bounds[0][x]) * scale;
        let angle = if swapped { 90.0 } else { 0.0 };
        paths.push((part.id, dx, angle));
    }
    let main = &templates[&model.id];
    let clearance = templates
        .values()
        .map(|p| p.initial.0[2])
        .fold(0.0, f64::max);
    let mut result = program(main.frame, main.initial, true, main.feed);
    result.four_axis = main.four_axis;
    let origin = main_layout.origin(setup);
    result.work_offset = std::array::from_fn(|i| origin[i] - result.frame.origin[i]);
    let mut index = 0;
    paths.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (id, dx, rotation) in paths {
        let template = &templates[&id];
        for (contour, range) in template.contours.iter().enumerate() {
            let ordinal = index;
            index += 1;
            if selected.is_some_and(|s| s.get(ordinal) != Some(&true)) {
                continue;
            }
            let cuts = &template.moves[range.clone()];
            let previous = result.moves.last().map_or(result.initial, |m| m.end).0;
            let angle = cuts[0].start.0[3] + rotation;
            let turn = ((previous[3] - angle) / 360.0).round() * 360.0 + rotation;
            let transform = |mut pose: [f64; 4]| {
                pose[0] += dx;
                pose[3] += turn;
                pose
            };
            let entry = transform(cuts[0].start.0);
            let [x, y, z, a] = entry;
            if result.moves.is_empty() {
                result.initial = Pose([x, y, clearance, a]);
            } else {
                add(
                    &mut result,
                    [previous[0], previous[1], clearance, a],
                    "A",
                    true,
                    (a - previous[3]).abs() / 30.0,
                );
                add(
                    &mut result,
                    [x, y, clearance, a],
                    if main.four_axis { "XY" } else { "X" },
                    true,
                    60.0 * (x - previous[0]).hypot(y - previous[1]) / setup.rapid,
                );
            }
            add(
                &mut result,
                entry,
                "Z",
                true,
                60.0 * (clearance - z) / setup.rapid,
            );
            let start = result.moves.len();
            for (i, motion) in cuts.iter().enumerate() {
                let previous_time = (range.start + i)
                    .checked_sub(1)
                    .map_or(0.0, |n| template.moves[n].finish_time);
                add(
                    &mut result,
                    transform(motion.end.0),
                    motion.axes,
                    false,
                    motion.finish_time - previous_time,
                );
            }
            result.contours.push(start..result.moves.len());
            result.labels.push(format!("Contour {}", ordinal + 1));
            result.lead_sides.push(template.lead_sides[contour]);
            let [x, y, z, a] = transform(cuts.last().unwrap().end.0);
            add(
                &mut result,
                [x, y, clearance, a],
                "Z",
                true,
                60.0 * (clearance - z) / setup.rapid,
            );
        }
    }
    if result.moves.is_empty() {
        return Err("Select at least one contour.".into());
    }
    Ok(result)
}

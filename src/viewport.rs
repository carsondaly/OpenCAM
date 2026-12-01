use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};

use crate::cam::{Program, Setup, SetupLayout};
use crate::geometry::Model;

pub struct Camera {
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: Vec2,
    pub gpu: Option<std::sync::Arc<crate::gpu_surface::GpuSurface>>,
    surface: Option<crate::surface_view::SurfaceImage>,
    pub faces: bool,
    pub edges: bool,
    pub stock: bool,
    pub picking_origin: bool,
    pub nest_gap: f32,
    pub profile_focus: Option<usize>,
    pub picked_origin: Option<usize>,
    pub picked_surface: Option<crate::cam::SurfaceOrigin>,
    pub nozzle_diameter: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: -0.65,
            pitch: 0.48,
            zoom: 1.0,
            pan: Vec2::ZERO,
            surface: None,
            gpu: None,
            faces: true,
            edges: false,
            stock: false,
            picking_origin: false,
            profile_focus: None,
            nest_gap: crate::nesting::GAP_MM,
            picked_origin: None,
            picked_surface: None,
            nozzle_diameter: 1.27,
        }
    }
}

impl Camera {
    pub fn fit(&mut self) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    pub fn iso(&mut self) {
        self.yaw = -0.65;
        self.pitch = 0.48;
        self.fit();
    }

    pub fn top(&mut self) {
        self.yaw = 0.0;
        self.pitch = std::f32::consts::FRAC_PI_2;
        self.fit();
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        model: Option<&Model>,
        components: &[std::sync::Arc<Model>],
        program: Option<&Program>,
        time: Option<f64>,
        show_rapids: bool,
        stock: Option<Setup>,
        sheet: bool,
        profile: Option<(&Program, &mut [bool])>,
        selected: Option<usize>,
    ) {
        let (response, painter) =
            ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let dark = ui.visuals().dark_mode;
        let background = if dark {
            Color32::from_rgb(21, 35, 50)
        } else {
            Color32::from_rgb(229, 237, 245)
        };
        let text = if dark {
            Color32::from_rgb(181, 202, 222)
        } else {
            Color32::from_rgb(65, 87, 112)
        };
        let top = if dark {
            Color32::from_rgb(32, 48, 64)
        } else {
            Color32::from_rgb(243, 247, 251)
        };
        let mut gradient = egui::Mesh::default();
        gradient.colored_vertex(response.rect.left_top(), top);
        gradient.colored_vertex(response.rect.right_top(), top);
        gradient.colored_vertex(response.rect.right_bottom(), background);
        gradient.colored_vertex(response.rect.left_bottom(), background);
        gradient.add_triangle(0, 1, 2);
        gradient.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(gradient));
        let Some(model) = model else {
            painter.text(
                response.rect.center(),
                egui::Align2::CENTER_CENTER,
                "Import a STEP file",
                egui::FontId::proportional(12.0),
                text,
            );
            return;
        };

        if response.dragged() {
            let delta = ui.input(|input| input.pointer.delta());
            if response.dragged_by(egui::PointerButton::Secondary) {
                self.pan += delta;
            } else {
                self.yaw += delta.x * 0.012;
                self.pitch = (self.pitch + delta.y * 0.012).clamp(-1.57, 1.57);
            }
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            self.zoom = (self.zoom * (scroll * 0.002).exp()).clamp(0.08, 40.0);
        }

        let nest = (!components.is_empty())
            .then(|| crate::nesting::layout_with_gap(model, components, self.nest_gap));
        self.draw_model(
            &painter,
            response.rect,
            model,
            nest.as_ref(),
            program,
            time,
            show_rapids,
            stock,
            sheet,
            profile,
            selected,
            &response,
        );
        painter.text(
            response.rect.left_bottom() + egui::vec2(12.0, -12.0),
            egui::Align2::LEFT_BOTTOM,
            "Drag to orbit  /  Right drag to pan  /  Scroll to zoom",
            egui::FontId::proportional(12.0),
            text,
        );
    }

    fn draw_model(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        model: &Model,
        nest: Option<&crate::nesting::Nest>,
        program: Option<&Program>,
        time: Option<f64>,
        show_rapids: bool,
        stock: Option<Setup>,
        sheet: bool,
        profile: Option<(&Program, &mut [bool])>,
        selected: Option<usize>,
        response: &egui::Response,
    ) {
        let [low, high] = nest.map_or(model.bounds, |nest| nest.bounds);
        let center: [f32; 3] = std::array::from_fn(|i| low[i] * 0.5 + high[i] * 0.5);
        let span = (0..3)
            .map(|i| (high[i] - low[i]).powi(2))
            .sum::<f32>()
            .sqrt()
            .max(0.001);
        let scale = rect.width().min(rect.height()) * 0.86 * self.zoom / span;
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let camera_rotate = |vertex: [f32; 3]| {
            let [x, y, z] = std::array::from_fn::<_, 3, _>(|i| vertex[i] - center[i]);
            let along = x * sy + y * cy;
            [x * cy - y * sy, along * sp + z * cp, along * cp - z * sp]
        };
        let playback = program
            .zip(time)
            .map(|(program, time)| program.pose_at(time).0);
        let stock_rotation = playback
            .zip(program)
            .filter(|_| crate::cam::rectangular_section(model).is_some())
            .map(|(pose, program)| (pose.0[3], program.rotary_display_transform(pose.0[3])));
        let rotate = |point: [f32; 3]| {
            let point = if let Some((_, (basis, shift))) = stock_rotation {
                std::array::from_fn(|i| {
                    shift[i] + (0..3).map(|j| basis[j][i] * point[j]).sum::<f32>()
                })
            } else {
                point
            };
            camera_rotate(point)
        };
        let offset = rect.center() + self.pan;
        let screen = |point| {
            let [x, y, _] = rotate(point);
            offset + egui::vec2(x * scale, -y * scale)
        };
        let layout = stock.map(|setup| {
            let mut layout = SetupLayout::new(model, setup, sheet);
            if let Some(nest) = nest {
                layout.apply_nest(setup, f64::from(nest.length_mm));
            }
            layout
        });
        let stock_faces = layout
            .as_ref()
            .map(SetupLayout::structural_stock_triangles)
            .unwrap_or_default();
        if let Some(layout) = &layout {
            if layout.structural.is_some() {
                let mut projected: Vec<_> = stock_faces
                    .iter()
                    .map(|face| {
                        (
                            face.iter().map(|&p| rotate(p)[2]).sum::<f32>(),
                            face.map(screen),
                        )
                    })
                    .collect();
                projected.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
                for (_, points) in projected {
                    painter.add(egui::Shape::convex_polygon(
                        points.to_vec(),
                        Color32::from_rgb(223, 188, 122),
                        Stroke::NONE,
                    ));
                }
            } else {
                draw_stock(painter, model, layout, sheet, screen);
            }
        }
        if let (true, Some(gpu)) = (self.faces, &self.gpu) {
            if rect.is_positive() {
                let [kx, ky, kz] = [
                    2.0 * scale / rect.width(),
                    2.0 * scale / rect.height(),
                    1.0 / span,
                ];
                let [tx, ty, tz] = rotate([0.0; 3]);
                let mut view = [
                    kx * cy,
                    ky * sy * sp,
                    kz * sy * cp,
                    0.0,
                    -kx * sy,
                    ky * cy * sp,
                    kz * cy * cp,
                    0.0,
                    0.0,
                    ky * cp,
                    -kz * sp,
                    0.0,
                    kx * tx + 2.0 * self.pan.x / rect.width(),
                    ky * ty - 2.0 * self.pan.y / rect.height(),
                    kz * tz,
                    1.0,
                ];
                if let Some((_, (basis, _))) = stock_rotation {
                    let unrotated = view;
                    for column in 0..3 {
                        for row in 0..3 {
                            view[column * 4 + row] = (0..3)
                                .map(|i| unrotated[i * 4 + row] * basis[column][i])
                                .sum();
                        }
                    }
                }
                let draws = if let Some(nest) = nest {
                    nest.instances
                        .iter()
                        .map(|instance| {
                            let mut matrix = [0.0; 16];
                            for column in 0..3 {
                                for row in 0..4 {
                                    matrix[column * 4 + row] = (0..3)
                                        .map(|i| view[i * 4 + row] * instance.basis[column][i])
                                        .sum();
                                }
                            }
                            for row in 0..4 {
                                matrix[12 + row] = view[12 + row]
                                    + (0..3)
                                        .map(|i| view[i * 4 + row] * instance.shift[i])
                                        .sum::<f32>();
                            }
                            (
                                matrix,
                                instance.model.id,
                                instance.model.gpu_vertices.clone(),
                            )
                        })
                        .collect()
                } else {
                    vec![(view, model.id, model.gpu_vertices.clone())]
                };
                gpu.draw(painter, rect, draws);
            }
        } else if self.faces {
            // Rasterize just the visible portion of the projected model, not the whole viewport.
            let mut bounds = Rect::NOTHING;
            for corner in 0..8 {
                bounds.extend_with(screen(std::array::from_fn(|i| {
                    if (corner >> i) & 1 == 0 {
                        low[i]
                    } else {
                        high[i]
                    }
                })));
            }
            let bounds = bounds.expand(2.0).intersect(rect);
            if bounds.is_positive() {
                let project = |point| {
                    let [x, y, z] = rotate(point);
                    [offset.x + x * scale, offset.y - y * scale, z]
                };
                crate::surface_view::draw(
                    painter,
                    &mut self.surface,
                    bounds,
                    [
                        self.yaw,
                        self.pitch,
                        scale,
                        stock_rotation.map_or(0.0, |(angle, _)| angle as f32),
                    ],
                    project,
                    model,
                );
            }
        }
        if (self.edges || self.gpu.is_none()) && nest.is_some() {
            for instance in nest.unwrap().instances.iter().skip(1) {
                for edge in &instance.model.edges {
                    painter.add(egui::Shape::line(
                        edge.iter().map(|&p| screen(instance.point(p))).collect(),
                        Stroke::new(0.8_f32, Color32::from_rgb(78, 108, 138)),
                    ));
                }
            }
        }
        if self.edges {
            for edge in &model.edges {
                painter.add(egui::Shape::line(
                    edge.iter().map(|&p| screen(p)).collect(),
                    Stroke::new(0.8_f32, Color32::from_rgb(55, 78, 101)),
                ));
            }
        }
        if let Some((preview, checked)) = profile {
            let segment = |motion: &crate::cam::Move| {
                [
                    screen(preview.display_point(motion.start)),
                    screen(preview.display_point(motion.end)),
                ]
            };
            let hovered = response.hover_pos().and_then(|pointer| {
                preview
                    .contours
                    .iter()
                    .enumerate()
                    .flat_map(|(i, range)| {
                        preview.moves[range.clone()]
                            .iter()
                            .map(move |motion| (i, distance_to_segment(pointer, segment(motion))))
                    })
                    .filter(|&(_, distance)| distance <= 8.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            });
            if let Some(i) = hovered {
                if response.clicked() {
                    checked[i] = !checked[i];
                }
                response.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            for (index, range) in preview.contours.iter().enumerate() {
                let focused = hovered.or(self.profile_focus) == Some(index);
                let color = if focused {
                    Color32::from_rgb(36, 162, 241)
                } else if checked[index] {
                    Color32::from_rgb(235, 119, 38)
                } else {
                    Color32::from_rgb(79, 120, 155)
                };
                for motion in &preview.moves[range.clone()] {
                    painter.line_segment(
                        segment(motion),
                        Stroke::new(if focused { 4.0_f32 } else { 2.0_f32 }, color),
                    );
                }
            }
        } else if let Some(program) = program {
            let screen = |point| {
                let [x, y, _] = rotate(point);
                offset + egui::vec2(x * scale, -y * scale)
            };
            for (index, motion) in program.moves.iter().enumerate() {
                if motion.rapid && !show_rapids {
                    continue;
                }
                let start = screen(program.display_point(motion.start));
                let end = screen(program.display_point(motion.end));
                let color = if motion.rapid {
                    Color32::from_rgb(81, 171, 224)
                } else if selected.is_some_and(|i| {
                    program
                        .contours
                        .get(i)
                        .is_some_and(|range| range.contains(&index))
                }) {
                    Color32::from_rgb(255, 147, 38)
                } else {
                    Color32::from_rgb(194, 112, 48)
                };
                if motion.rapid {
                    let length = start.distance(end);
                    if length > 0.5 {
                        let mut i = 0.0;
                        while i < length.min(4000.0) {
                            let delta = end - start;
                            painter.line_segment(
                                [
                                    start + delta * (i / length),
                                    start + delta * ((i + 5.0).min(length) / length),
                                ],
                                Stroke::new(1.5_f32, color),
                            );
                            i += 9.0;
                        }
                    }
                } else {
                    painter.line_segment([start, end], Stroke::new(2.0_f32, color));
                }
            }
            if let Some(pose) = playback {
                draw_torch(painter, self.nozzle_diameter, |dx, dy, dz| {
                    let mut point = pose;
                    point.0[0] += dx;
                    point.0[1] += dy;
                    point.0[2] += dz;
                    let [x, y, depth] = if stock_rotation.is_some() {
                        camera_rotate(program.machine_display_point(point))
                    } else {
                        rotate(program.display_point(point))
                    };
                    (offset + egui::vec2(x * scale, -y * scale), depth)
                });
            }
        }

        if let (Some(setup), Some(layout)) = (stock, layout) {
            if self.picking_origin && setup.origin_source == crate::cam::OriginSource::SurfacePoint
            {
                let hit = response
                    .interact_pointer_pos()
                    .or_else(|| response.hover_pos())
                    .and_then(|pointer| {
                        let model_faces = model
                            .triangles
                            .iter()
                            .map(|indices| indices.map(|i| model.vertices[i]));
                        let project = |point| (screen(point), rotate(point)[2]);
                        if self.faces {
                            if let Some(point) = surface_hit(pointer, model_faces, project) {
                                return Some((
                                    point,
                                    crate::cam::SurfaceOrigin::Model(layout.local(point)),
                                ));
                            }
                        }
                        surface_hit(pointer, stock_faces.iter().copied(), project).map(|point| {
                            let [x, y, z] = layout.local(point);
                            let fraction = ((x - layout.stock_min[0])
                                / (layout.stock_max[0] - layout.stock_min[0]))
                                .clamp(0.0, 1.0);
                            (point, crate::cam::SurfaceOrigin::Stock { fraction, y, z })
                        })
                    });
                if let Some((point, origin)) = hit {
                    painter.circle_filled(screen(point), 5.0, Color32::from_rgb(75, 179, 242));
                    response.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    if response.clicked() {
                        self.picked_surface = Some(origin);
                        response.ctx.request_repaint();
                    }
                }
            } else if self.picking_origin {
                let points = layout.origin_points(setup.origin_source);
                let pointer = response
                    .interact_pointer_pos()
                    .or_else(|| response.hover_pos());
                let hovered = pointer.and_then(|pointer| {
                    points
                        .iter()
                        .enumerate()
                        .map(|(i, (_, point))| (i, pointer.distance(screen(layout.world(*point)))))
                        .filter(|(_, distance)| *distance <= 12.0)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(i, _)| i)
                });
                if let Some(index) = hovered {
                    response.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    if response.clicked() {
                        self.picked_origin = Some(index);
                        response.ctx.request_repaint();
                    }
                }
                for (i, (label, point)) in points.iter().enumerate() {
                    let point = screen(layout.world(*point));
                    let color = if hovered == Some(i) {
                        Color32::from_rgb(75, 179, 242)
                    } else {
                        Color32::from_rgb(247, 159, 58)
                    };
                    painter.circle_filled(point, 5.0, color);
                    if points.len() <= 6 || hovered.or(Some(setup.origin_index)) == Some(i) {
                        painter.text(
                            point + egui::vec2(7.0, -6.0),
                            egui::Align2::LEFT_BOTTOM,
                            *label,
                            egui::FontId::proportional(11.0),
                            color,
                        );
                    }
                }
            } else {
                let point = screen(layout.world(layout.origin(setup)));
                let color = Color32::from_rgb(157, 79, 187);
                let stroke = Stroke::new(1.4_f32, color);
                painter.circle_stroke(point, 5.0, stroke);
                for delta in [egui::vec2(8.0, 0.0), egui::vec2(0.0, 8.0)] {
                    painter.line_segment([point - delta, point + delta], stroke);
                }
                painter.text(
                    point + egui::vec2(10.0, -4.0),
                    egui::Align2::LEFT_BOTTOM,
                    "Work origin",
                    egui::FontId::proportional(11.0),
                    color,
                );
            }
        }
        let axis_start = rect.left_bottom() + egui::vec2(30.0, -46.0);
        for (axis, color) in [
            (egui::vec2(cy, -sy * sp), Color32::from_rgb(214, 91, 81)),
            (egui::vec2(-sy, -cy * sp), Color32::from_rgb(61, 169, 120)),
            (egui::vec2(0.0, -cp), Color32::from_rgb(74, 149, 218)),
        ] {
            painter.line_segment(
                [axis_start, axis_start + axis * 21.0],
                Stroke::new(2.0_f32, color),
            );
        }
    }
}

fn draw_stock(
    painter: &egui::Painter,
    model: &Model,
    layout: &SetupLayout,
    sheet: bool,
    screen: impl Fn([f32; 3]) -> Pos2,
) {
    let [low, high] = [layout.stock_min, layout.stock_max];
    let point = |p| screen(layout.world(p));
    let fill = Color32::from_rgba_unmultiplied(205, 149, 60, 125);
    let edge = Stroke::new(1.0_f32, Color32::from_rgb(175, 126, 54));
    if sheet {
        let points = [
            (low[0], low[1]),
            (high[0], low[1]),
            (high[0], high[1]),
            (low[0], high[1]),
        ]
        .map(|(x, y)| point([x, y, high[2]]));
        painter.add(egui::Shape::convex_polygon(points.to_vec(), fill, edge));
    } else {
        let ring = |x| {
            (0..32)
                .map(|i| {
                    let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / 32.0).sin_cos();
                    point([
                        x,
                        (high[1] + low[1] + (high[1] - low[1]) * sin) * 0.5,
                        (high[2] + low[2] + (high[2] - low[2]) * cos) * 0.5,
                    ])
                })
                .collect::<Vec<_>>()
        };
        let section = if layout.rectangular {
            crate::cam::rectangular_section(model)
        } else {
            None
        };
        let rectangular_ring = |x, points: &[[f64; 2]]| {
            let [model_min, model_max] = model.bounds;
            let ratio = (high[1] - low[1])
                / f64::from(model_max[layout.axes[1]] - model_min[layout.axes[1]]);
            points
                .iter()
                .take(points.len() - 1)
                .map(|&[y, z]| {
                    point([
                        x,
                        (low[1] + high[1]) * 0.5 + y * ratio,
                        (low[2] + high[2]) * 0.5 + z * ratio,
                    ])
                })
                .collect::<Vec<_>>()
        };
        let start = section.map_or_else(
            || ring(low[0]),
            |section| rectangular_ring(low[0], &section.outer),
        );
        let end = section.map_or_else(
            || ring(high[0]),
            |section| rectangular_ring(high[0], &section.outer),
        );
        let mut silhouette: Vec<_> = start.iter().chain(&end).copied().collect();
        silhouette.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        let half = |points: Vec<Pos2>| {
            let mut hull: Vec<Pos2> = Vec::new();
            for point in points {
                while hull.len() >= 2 {
                    let ab = hull[hull.len() - 1] - hull[hull.len() - 2];
                    let bc = point - hull[hull.len() - 1];
                    if ab.x * bc.y > ab.y * bc.x {
                        break;
                    }
                    hull.pop();
                }
                hull.push(point);
            }
            hull.pop();
            hull
        };
        let mut hull = half(silhouette.clone());
        silhouette.reverse();
        hull.extend(half(silhouette));
        if hull.len() >= 3 {
            painter.add(egui::Shape::convex_polygon(hull, fill, edge));
        }
        if let Some(section) = section {
            painter.add(egui::Shape::closed_line(start, edge));
            for x in [low[0], high[0]] {
                painter.add(egui::Shape::closed_line(
                    rectangular_ring(x, &section.inner),
                    edge,
                ));
            }
        }
        painter.add(egui::Shape::closed_line(end, edge));
    }
}

fn distance_to_segment(point: Pos2, [start, end]: [Pos2; 2]) -> f32 {
    let delta = end - start;
    let t = ((point - start).dot(delta) / delta.length_sq().max(f32::EPSILON)).clamp(0.0, 1.0);
    point.distance(start + delta * t)
}

fn draw_torch(
    painter: &egui::Painter,
    nozzle_diameter: f64,
    project: impl Fn(f64, f64, f64) -> (Pos2, f32),
) {
    let tip = nozzle_diameter * 0.5;
    let collar = 4.0_f64.max(tip);
    let body = [
        (6.0, 0.0),
        (6.0, 4.0),
        (9.0, 6.0),
        (28.0, 6.0),
        (32.0, 4.5),
        (32.0, 0.0),
    ];
    let nozzle = [
        (0.0, 0.0),
        (0.0, tip),
        (6.0, collar),
        (8.0, collar),
        (8.0, 0.0),
    ];
    let mut faces = Vec::new();
    for (profile, rgb) in [
        (body.as_slice(), [78.0, 97.0, 119.0]),
        (nozzle.as_slice(), [175.0, 144.0, 91.0]),
    ] {
        for row in profile.windows(2) {
            for segment in 0..16 {
                let (sin, cos) = (f64::from(segment) * std::f64::consts::TAU / 16.0).sin_cos();
                let (next_sin, next_cos) =
                    (f64::from(segment + 1) * std::f64::consts::TAU / 16.0).sin_cos();
                let [(z0, r0), (z1, r1)] = [row[0], row[1]];
                let quad = [
                    project(r0 * cos, r0 * sin, z0),
                    project(r0 * next_cos, r0 * next_sin, z0),
                    project(r1 * next_cos, r1 * next_sin, z1),
                    project(r1 * cos, r1 * sin, z1),
                ];
                let depth = quad.iter().map(|point| point.1).sum::<f32>();
                let shade = 0.83 + 0.28 * (cos * 0.5 + sin * 0.6);
                let color = rgb.map(|channel| (channel * shade) as u8);
                let color = Color32::from_rgb(color[0], color[1], color[2]);
                for indices in [[0, 1, 2], [0, 2, 3]] {
                    let points = indices.map(|i| quad[i].0);
                    let u = points[1] - points[0];
                    let v = points[2] - points[0];
                    if (u.x * v.y - u.y * v.x).abs() > 0.0001 {
                        faces.push((depth, points, color));
                    }
                }
            }
        }
    }
    faces.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut mesh = egui::Mesh::default();
    for (_, points, color) in faces {
        let base = mesh.vertices.len() as u32;
        for point in points {
            mesh.colored_vertex(point, color);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn surface_hit(
    pointer: Pos2,
    faces: impl Iterator<Item = [[f32; 3]; 3]>,
    project: impl Fn([f32; 3]) -> (Pos2, f32),
) -> Option<[f32; 3]> {
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    faces
        .filter_map(|face| {
            let [(a, d0), (b, d1), (c, d2)] = face.map(&project);
            let denominator = cross(b - a, c - a);
            if denominator.abs() < 0.0001 {
                return None;
            }
            let u = cross(pointer - a, c - a) / denominator;
            let v = cross(b - a, pointer - a) / denominator;
            let w = 1.0 - u - v;
            if u.min(v).min(w) < -0.00001 {
                return None;
            }
            let point = std::array::from_fn(|i| face[0][i] * w + face[1][i] * u + face[2][i] * v);
            Some((w * d0 + u * d1 + v * d2, point))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, point)| point)
}

#[cfg(test)]
mod origin_tests {
    use super::*;

    #[test]
    fn surface_pick_uses_visible_triangle_and_reconstructs_the_hit() {
        let faces = [4.0, 1.0].map(|z| [[0.0, 0.0, z], [10.0, 0.0, z], [0.0, 10.0, z]]);
        let project = |[x, y, z]: [f32; 3]| (Pos2::new(x, y), z);
        assert_eq!(
            surface_hit(Pos2::new(2.0, 3.0), faces.into_iter(), project),
            Some([2.0, 3.0, 1.0])
        );
        assert!(surface_hit(Pos2::new(8.0, 8.0), faces.into_iter(), project).is_none());
    }
}

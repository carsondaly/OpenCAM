use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use truck_meshalgo::prelude::{MeshedShape, RobustMeshableShape};
use truck_stepio::r#in::{
    alias::{ElementarySurface, Surface},
    ruststep::{
        ast::{EntityInstance, Name, Parameter},
        parser,
    },
    Table,
};

const MAX_SOURCE_BYTES: u64 = 30 * 1024 * 1024;
const MAX_TRIANGLES: usize = 100_000;

pub struct StructuralSection {
    pub outline: Vec<[f64; 2]>,
    pub snaps: [Vec<[f64; 2]>; 2],
    pub cap: Vec<[[f64; 2]; 3]>,
    pub kind: &'static str,
}

pub struct Model {
    pub name: String,
    pub source_inches: bool,
    pub path: PathBuf,
    pub vertices: Vec<[f32; 3]>,
    pub id: u64,
    pub gpu_vertices: std::sync::Arc<Vec<f32>>,
    pub triangles: Vec<[usize; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub triangle_normals: Vec<[usize; 3]>,
    pub edges: Vec<Vec<[f32; 3]>>,
    pub structural_section: Option<StructuralSection>,
    pub rect_section: std::sync::OnceLock<Option<crate::cam::RectSection>>,
    pub bounds: [[f32; 3]; 2],
}

impl Model {
    pub fn read(path: &Path) -> Result<Self, String> {
        let input = File::open(path).map_err(|error| format!("Could not open STEP: {error}"))?;
        let mut bytes = Vec::new();
        input
            .take(MAX_SOURCE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("Could not read STEP: {error}"))?;
        if bytes.len() as u64 > MAX_SOURCE_BYTES {
            return Err("The STEP file exceeds the 30 MB preview limit.".into());
        }
        let source = std::str::from_utf8(&bytes)
            .map_err(|_| "STEP text is not valid UTF-8 or ASCII.".to_string())?;
        if source.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
            return Err("Open a single STEP part. Assembly placement is not supported yet.".into());
        }
        let mut exchange = parser::parse(source).map_err(|_| "Could not parse this STEP file.")?;
        let data = exchange
            .data
            .first_mut()
            .ok_or("No STEP data section found.")?;
        // Use the exact spatial circle to trim circular edges. Some exporters
        // supply an extended rational pcurve whose trimming stalls tessellation.
        let circles: std::collections::HashSet<_> = data
            .entities
            .iter()
            .filter_map(|entity| match entity {
                EntityInstance::Simple { id, record } if record.name == "CIRCLE" => Some(*id),
                _ => None,
            })
            .collect();
        for entity in &mut data.entities {
            let EntityInstance::Simple { record, .. } = entity else {
                continue;
            };
            if !matches!(record.name.as_str(), "SURFACE_CURVE" | "SEAM_CURVE") {
                continue;
            }
            let Parameter::List(params) = &mut record.parameter else {
                continue;
            };
            if let [_, Parameter::Ref(Name::Entity(curve)), _, Parameter::Enumeration(preference)] =
                params.as_mut_slice()
            {
                if circles.contains(curve) {
                    *preference = "CURVE_3D".into();
                }
            }
        }
        let table = Table::from_data_section(data);
        if table.shell.len() != 1 {
            return Err("The STEP preview currently requires exactly one shell.".into());
        }
        let holder = table.shell.values().next().ok_or("No STEP shell found.")?;
        let shell = table
            .to_compressed_shell(holder)
            .map_err(|error| format!("Unsupported STEP geometry: {error:?}"))?;
        let source_inches = source.split_once("DATA;").is_some_and(|(_, data)| {
            data.split(';')
                .filter(|entity| entity.contains("CONVERSION_BASED_UNIT"))
                .any(|entity| {
                    entity.contains("LENGTH_UNIT")
                        && entity
                            .split('\'')
                            .any(|value| value.eq_ignore_ascii_case("inch"))
                })
        });
        let tolerance = if source_inches { 0.008 / 25.4 } else { 0.04 };
        let mut meshed = shell.robust_triangulation(tolerance);
        if meshed.faces.iter().any(|face| face.surface.is_none()) {
            return Err("At least one STEP face could not be tessellated.".into());
        }
        let edges = meshed
            .edges
            .iter()
            .map(|edge| {
                edge.curve
                    .0
                    .iter()
                    .map(|p| [p.x as f32, p.y as f32, p.z as f32])
                    .collect()
            })
            .collect();
        for (face, tessellated) in shell.faces.iter().zip(&mut meshed.faces) {
            let Surface::ElementarySurface(surface) = &face.surface else {
                continue;
            };
            let ElementarySurface::CylindricalSurface(cylinder) = surface.as_ref() else {
                continue;
            };
            let [boundary] = face.boundaries.as_slice() else {
                continue;
            };
            if boundary.len() != 4 {
                continue;
            }
            let is_closed = |index: usize| {
                let (a, b) = shell.edges[index].vertices;
                a == b
            };
            let closed: Vec<_> = boundary
                .iter()
                .filter(|edge| is_closed(edge.index))
                .collect();
            let seams: Vec<_> = boundary
                .iter()
                .filter(|edge| !is_closed(edge.index))
                .collect();
            let ([a, b], [forward, back]) = (closed.as_slice(), seams.as_slice()) else {
                continue;
            };
            if a.index == b.index
                || forward.index != back.index
                || forward.orientation == back.orientation
            {
                continue;
            }
            let Some(original) = &tessellated.surface else {
                continue;
            };
            if let Some(band) = crate::cylinder_mesh::cylindrical_band(
                cylinder,
                [
                    &meshed.edges[a.index].curve.0,
                    &meshed.edges[b.index].curve.0,
                ],
                original,
                tolerance,
            ) {
                tessellated.surface = Some(band);
            }
        }
        let structural_section = {
            let bounds = shell.vertices.iter().fold(
                [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
                |mut b, p| {
                    for (i, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                        b[0][i] = b[0][i].min(v);
                        b[1][i] = b[1][i].max(v);
                    }
                    b
                },
            );
            let span = [0, 1, 2].map(|i| bounds[1][i] - bounds[0][i]);
            let x = (0..3).max_by(|&a, &b| span[a].total_cmp(&span[b])).unwrap();
            let (y, z) = ((x + 1) % 3, (x + 2) % 3);
            let project = |p: [f64; 3]| [p[y], p[z]];
            let mut caps = [None, None];
            for (face, mesh) in shell.faces.iter().zip(&meshed.faces) {
                let [wire] = face.boundaries.as_slice() else {
                    continue;
                };
                let points: Vec<_> = wire
                    .iter()
                    .map(|edge| {
                        let mut points: Vec<_> = meshed.edges[edge.index]
                            .curve
                            .0
                            .iter()
                            .map(|p| [p.x, p.y, p.z])
                            .collect();
                        if !edge.orientation {
                            points.reverse();
                        }
                        // STEP pcurves can wrap analytic lines. Use the sampled edge geometry.
                        let line = points.len() == 2;
                        (line, points)
                    })
                    .collect();
                let lines: Vec<_> = points
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (line, _))| line.then_some(i))
                    .collect();
                if ![6, 8, 12].contains(&lines.len()) {
                    continue;
                }
                let Some(end) = (0..2).find(|&end| {
                    points
                        .iter()
                        .flat_map(|(_, points)| points)
                        .all(|p| (p[x] - bounds[end][x]).abs() <= tolerance)
                }) else {
                    continue;
                };
                let outline: Vec<_> = points
                    .iter()
                    .flat_map(|(_, points)| {
                        points.iter().take(points.len().saturating_sub(1)).copied()
                    })
                    .map(project)
                    .collect();
                let area = outline
                    .iter()
                    .zip(outline.iter().cycle().skip(1))
                    .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                    .sum::<f64>()
                    .abs()
                    * 0.5;
                if area < span[y] * span[z] * 0.02
                    || area > span[y] * span[z] * 0.85
                    || project_span(&outline, 0) < span[y] * 0.99
                    || project_span(&outline, 1) < span[z] * 0.99
                {
                    continue;
                }
                let mut snaps = Vec::new();
                for (i, &index) in lines.iter().enumerate() {
                    let previous = lines[(i + lines.len() - 1) % lines.len()];
                    let line = &points[index].1;
                    let prior = (index + points.len() - 1) % points.len();
                    let corner = if previous == prior {
                        line[0]
                    } else {
                        let curve = &points[prior].1;
                        curve[curve.len() / 2]
                    };
                    let middle =
                        std::array::from_fn(|j| (line[0][j] + line.last().unwrap()[j]) * 0.5);
                    snaps.extend([project(corner), project(middle)]);
                }
                let surface = mesh.surface.as_ref().unwrap();
                let triangles = surface
                    .tri_faces()
                    .iter()
                    .map(|triangle| {
                        triangle.map(|vertex| {
                            let p = surface.positions()[vertex.pos];
                            project([p.x, p.y, p.z])
                        })
                    })
                    .collect();
                caps[end] = Some((outline, snaps, triangles));
            }
            match caps {
                [Some((outline, near, cap)), Some((_, far, _))] if near.len() == far.len() => {
                    let kind = match near.len() {
                        12 => "Angle iron",
                        16 => "Channel",
                        _ => "I-beam",
                    };
                    Some(StructuralSection {
                        outline,
                        snaps: [near, far],
                        cap,
                        kind,
                    })
                }
                _ => None,
            }
        };
        let mesh = meshed.to_polygon();
        let faces = mesh.tri_faces();
        let triangles: Vec<_> = mesh
            .tri_faces()
            .iter()
            .map(|triangle| triangle.map(|vertex| vertex.pos))
            .collect();
        if triangles.is_empty() || triangles.len() > MAX_TRIANGLES {
            return Err("STEP tessellation is empty or exceeds the triangle budget.".into());
        }
        let vertices: Vec<_> = mesh
            .positions()
            .iter()
            .map(|point| [point.x as f32, point.y as f32, point.z as f32])
            .collect();
        if vertices.is_empty() || vertices.iter().flatten().any(|value| !value.is_finite()) {
            return Err("STEP contains invalid coordinates.".into());
        }
        if triangles
            .iter()
            .flatten()
            .any(|&index| index >= vertices.len())
        {
            return Err("STEP tessellation contains invalid face indices.".into());
        }
        let mut normals: Vec<_> = mesh
            .normals()
            .iter()
            .map(|n| [n.x as f32, n.y as f32, n.z as f32])
            .collect();
        let mut triangle_normals = Vec::with_capacity(triangles.len());
        for face in faces {
            if let [Some(a), Some(b), Some(c)] = face.map(|vertex| vertex.nor) {
                if [a, b, c].iter().any(|&i| i >= normals.len()) {
                    return Err("STEP tessellation contains invalid surface normals.".into());
                }
                triangle_normals.push([a, b, c]);
            } else {
                let [a, b, c] = face.map(|vertex| vertices[vertex.pos]);
                let ab: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
                let ac: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
                let mut normal = [
                    ab[1] * ac[2] - ab[2] * ac[1],
                    ab[2] * ac[0] - ab[0] * ac[2],
                    ab[0] * ac[1] - ab[1] * ac[0],
                ];
                let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
                if length > 0.0 {
                    normal.iter_mut().for_each(|v| *v /= length);
                }
                triangle_normals.push([normals.len(); 3]);
                normals.push(normal);
            }
        }
        let mut bounds = [vertices[0]; 2];
        for vertex in &vertices {
            for (axis, value) in vertex.iter().copied().enumerate() {
                bounds[0][axis] = bounds[0][axis].min(value);
                bounds[1][axis] = bounds[1][axis].max(value);
            }
        }
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let mut gpu_vertices = Vec::with_capacity(triangles.len() * 18);
        for (triangle, normal_indices) in triangles.iter().zip(&triangle_normals) {
            for (&vertex, &normal) in triangle.iter().zip(normal_indices) {
                gpu_vertices.extend(vertices[vertex]);
                gpu_vertices.extend(normals[normal]);
            }
        }
        static MODEL_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Ok(Self {
            id: MODEL_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            gpu_vertices: std::sync::Arc::new(gpu_vertices),
            name,
            source_inches,
            path: path.into(),
            vertices,
            triangles,
            normals,
            triangle_normals,
            edges,
            bounds,
            structural_section,
            rect_section: std::sync::OnceLock::new(),
        })
    }
}

fn project_span(points: &[[f64; 2]], axis: usize) -> f64 {
    let (lo, hi) = points
        .iter()
        .map(|p| p[axis])
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    hi - lo
}

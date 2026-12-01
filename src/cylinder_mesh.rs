use std::f64::consts::TAU;

use truck_meshalgo::prelude::*;
use truck_stepio::r#in::alias::CylindricalSurface;

/// Mesh a complete cylindrical band using matching angular samples on its two trim curves.
/// An unwrapped strip cannot connect across the cylindrical parameter seam.
pub fn cylindrical_band(
    cylinder: &CylindricalSurface,
    trims: [&[Point3]; 2],
    original: &PolygonMesh,
    tolerance: f64,
) -> Option<PolygonMesh> {
    let entity = cylinder.entity();
    let transform = cylinder.transform();
    let origin = transform.transform_point(entity.origin());
    let axis = transform.transform_vector(entity.axis()).normalize();
    band(origin, axis, trims, original, tolerance)
}

fn band(
    origin: Point3,
    axis: Vector3,
    trims: [&[Point3]; 2],
    original: &PolygonMesh,
    tolerance: f64,
) -> Option<PolygonMesh> {
    let radial = |point: Point3| {
        let delta = point - origin;
        delta - axis * delta.dot(axis)
    };
    let start = *trims[0].first()?;
    let radius = radial(start).magnitude();
    if radius <= tolerance {
        return None;
    }
    if trims
        .iter()
        .flat_map(|ring| ring.iter())
        .any(|&point| (radial(point).magnitude() - radius).abs() > tolerance)
    {
        return None;
    }
    let u = radial(start) / radius;
    let v = axis.cross(u);
    let angle = |point: Point3| {
        let delta = radial(point);
        delta.dot(v).atan2(delta.dot(u))
    };
    let rings = [
        ring(trims[0], angle, tolerance)?,
        ring(trims[1], angle, tolerance)?,
    ];
    let mut angles: Vec<_> = rings.iter().flatten().map(|(angle, _)| *angle).collect();
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    if angles.len() < 12 || angles.last()? - angles.first()? < TAU * 0.8 {
        return None;
    }

    let mut attributes = StandardAttributes::default();
    for angle in angles {
        for ring in &rings {
            let point = interpolate(ring, angle)?;
            attributes.positions.push(point);
            attributes.normals.push(radial(point).normalize());
        }
    }
    let direction = original.tri_faces().iter().flatten().find_map(|vertex| {
        let normal = original.normals().get(vertex.nor?)?;
        let cosine = radial(original.positions()[vertex.pos])
            .normalize()
            .dot(normal);
        (cosine.abs() > 0.8).then_some(cosine.signum())
    })?;
    let count = attributes.positions.len() / 2;
    if direction < 0.0 {
        attributes.normals.iter_mut().for_each(|n| *n = -*n);
    }
    let station = |a: Point3, b: Point3| (b - a).dot(axis);
    let initial_width = station(attributes.positions[0], attributes.positions[1]);
    if initial_width.abs() <= tolerance
        || attributes
            .positions
            .chunks_exact(2)
            .any(|pair| station(pair[0], pair[1]) * initial_width.signum() <= tolerance)
    {
        return None;
    }
    let faces = (0..count)
        .flat_map(|i| {
            let start = 2 * i;
            let end = 2 * ((i + 1) % count);
            [[start, end, end + 1], [start, end + 1, start + 1]].map(|mut triangle| {
                if initial_width.signum() != direction {
                    triangle.swap(1, 2);
                }
                triangle.map(|index| StandardVertex {
                    pos: index,
                    uv: None,
                    nor: Some(index),
                })
            })
        })
        .collect();
    PolygonMesh::try_new(attributes, faces).ok()
}

fn ring(
    points: &[Point3],
    angle: impl Fn(Point3) -> f64,
    tolerance: f64,
) -> Option<Vec<(f64, Point3)>> {
    if points.len() < 13 || (*points.first()? - *points.last()?).magnitude() > tolerance {
        return None;
    }
    let mut result = Vec::new();
    let mut sweep: f64 = 0.0;
    for pair in points.windows(2) {
        let a = angle(pair[0]);
        let delta = (angle(pair[1]) - a + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
        if delta.abs() < 1e-10
            || delta.abs() > TAU / 8.0
            || (sweep != 0.0 && sweep.signum() != delta.signum())
        {
            return None;
        }
        result.push((a.rem_euclid(TAU), pair[0]));
        sweep += delta;
    }
    if (sweep.abs() - TAU).abs() > 1e-6 {
        return None;
    }
    result.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(result)
}

fn interpolate(ring: &[(f64, Point3)], angle: f64) -> Option<Point3> {
    let index = ring.partition_point(|point| point.0 < angle);
    let (mut a, p) = ring[(index + ring.len() - 1) % ring.len()];
    let (mut b, q) = ring[index % ring.len()];
    if a > angle {
        a -= TAU;
    }
    if b < angle {
        b += TAU;
    }
    (b > a).then(|| p + (q - p) * ((angle - a) / (b - a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_band_with_different_trim_samples_stays_on_the_short_arc() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let sampled = |steps, cope: bool| {
            (0..=steps)
                .map(|index| {
                    let angle = TAU * f64::from(index) / f64::from(steps);
                    let (sin, cos) = angle.sin_cos();
                    Point3::new(cos, sin, if cope { 0.2 * cos } else { 10.0 })
                })
                .collect::<Vec<_>>()
        };
        let near = sampled(40, true);
        let far = sampled(56, false);
        let original = PolygonMesh::new(
            StandardAttributes {
                positions: vec![near[0], near[1], far[0]],
                normals: vec![Vector3::new(1.0, 0.0, 0.0)],
                ..Default::default()
            },
            [[0, 1, 2].map(|pos| StandardVertex {
                pos,
                uv: None,
                nor: Some(0),
            })]
            .into_iter()
            .collect(),
        );
        let mesh = band(origin, axis, [&near, &far], &original, 0.001).unwrap();
        assert!(mesh.tri_faces().len() > 100);
        assert!(mesh.tri_faces().iter().all(|triangle| {
            let points = triangle.map(|vertex| mesh.positions()[vertex.pos]);
            points
                .iter()
                .all(|a| points.iter().all(|b| (a.x - b.x).hypot(a.y - b.y) < 0.17))
        }));
        assert!(band(
            origin,
            axis,
            [&near[..near.len() - 1], &far],
            &original,
            0.001
        )
        .is_none());
    }
}

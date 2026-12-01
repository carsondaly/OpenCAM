use eframe::egui::{self, Color32, Pos2, Rect};

pub struct SurfaceImage {
    key: ([f32; 4], [usize; 2], [f32; 4]),
    texture: egui::TextureHandle,
}

pub fn draw(
    painter: &egui::Painter,
    cache: &mut Option<SurfaceImage>,
    bounds: Rect,
    camera: [f32; 4],
    project: impl Fn([f32; 3]) -> [f32; 3],
    model: &crate::geometry::Model,
) {
    let px = painter.ctx().pixels_per_point().min(1.5);
    let factor = px.min(1600.0 / bounds.width().max(bounds.height()));
    let size =
        [bounds.width(), bounds.height()].map(|length| (length * factor).ceil().max(1.0) as usize);
    let zero = project([0.0; 3]);
    let key = (
        camera,
        size,
        [
            zero[0] - bounds.min.x,
            zero[1] - bounds.min.y,
            bounds.width(),
            bounds.height(),
        ],
    );
    if cache.as_ref().is_none_or(|image| image.key != key) {
        let positions: Vec<_> = model
            .vertices
            .iter()
            .map(|&p| {
                let [x, y, depth] = project(p);
                [
                    (x - bounds.min.x) * size[0] as f32 / bounds.width(),
                    (y - bounds.min.y) * size[1] as f32 / bounds.height(),
                    depth,
                ]
            })
            .collect();
        let lights: Vec<_> = model
            .normals
            .iter()
            .map(|&normal| {
                let [x, y, z] = project(normal);
                let [ox, oy, oz] = zero;
                // Convert projected directions back to view units for the camera-space light.
                let [x, y, z] = [(x - ox) / camera[2], (oy - y) / camera[2], z - oz];
                0.55 + 0.45 * (0.22 * x + 0.42 * y - 0.88 * z).max(0.0)
            })
            .collect();
        let mut raster = Raster::new(size);
        for (&triangle, &normals) in model.triangles.iter().zip(&model.triangle_normals) {
            let points = triangle.map(|i| positions[i]);
            raster.triangle(points, normals.map(|i| lights[i]));
        }
        let image = egui::ColorImage {
            size,
            pixels: raster.pixels,
        };
        if let Some(cache) = cache {
            cache.texture.set(image, egui::TextureOptions::LINEAR);
            cache.key = key;
        } else {
            *cache = Some(SurfaceImage {
                key,
                texture: painter.ctx().load_texture(
                    "STEP surface",
                    image,
                    egui::TextureOptions::LINEAR,
                ),
            });
        }
    }
    painter.image(
        cache.as_ref().unwrap().texture.id(),
        bounds,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

struct Raster {
    size: [usize; 2],
    depth: Vec<f32>,
    pixels: Vec<Color32>,
}

impl Raster {
    fn new(size: [usize; 2]) -> Self {
        let len = size[0] * size[1];
        Self {
            size,
            depth: vec![f32::INFINITY; len],
            pixels: vec![Color32::TRANSPARENT; len],
        }
    }

    fn triangle(&mut self, [a, b, c]: [[f32; 3]; 3], light: [f32; 3]) {
        let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| {
            (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
        };
        let area = edge(a, b, c[0], c[1]);
        if area.abs() < 0.0001 {
            return;
        }
        let inv_area = area.recip();
        let range = |i: usize| {
            let start = a[i].min(b[i]).min(c[i]).floor().max(0.0) as usize;
            let end = a[i].max(b[i]).max(c[i]).ceil().min(self.size[i] as f32) as usize;
            start..end
        };
        let cols = range(0);
        for row in range(1) {
            let y = row as f32 + 0.5;
            for col in cols.clone() {
                let x = col as f32 + 0.5;
                let u = edge(b, c, x, y) * inv_area;
                let v = edge(c, a, x, y) * inv_area;
                let w = 1.0 - u - v;
                if u.min(v).min(w) < -0.00001 {
                    continue;
                }
                let depth = u * a[2] + v * b[2] + w * c[2];
                let i = row * self.size[0] + col;
                if depth >= self.depth[i] {
                    continue;
                }
                self.depth[i] = depth;
                let shade = u * light[0] + v * light[1] + w * light[2];
                self.pixels[i] = Color32::from_rgb(
                    (155.0 * shade) as u8,
                    (189.0 * shade) as u8,
                    (215.0 * shade) as u8,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersecting_depth_ranges_resolve_per_pixel_in_either_order() {
        let flat = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let crossing = [[0.0, 0.0, -4.0], [10.0, 0.0, 6.0], [0.0, 10.0, -4.0]];
        let render = |reverse| {
            let mut image = Raster::new([10, 10]);
            let layers = [(flat, 1.0), (crossing, 0.5)];
            for (points, light) in if reverse {
                [layers[1], layers[0]]
            } else {
                layers
            } {
                image.triangle(points, [light; 3]);
            }
            image.pixels
        };
        let pixels = render(false);
        assert_eq!(pixels, render(true));
        assert!(pixels[11].r() < pixels[16].r());
    }
}

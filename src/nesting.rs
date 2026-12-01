use crate::geometry::Model;
use std::sync::Arc;

pub const GAP_MM: f32 = 6.0;

pub struct Instance<'a> {
    pub model: &'a Model,
    pub basis: [[f32; 3]; 3],
    pub shift: [f32; 3],
}

impl Instance<'_> {
    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| {
            self.shift[i] + (0..3).map(|j| self.basis[j][i] * p[j]).sum::<f32>()
        })
    }
}

pub struct Nest<'a> {
    pub instances: Vec<Instance<'a>>,
    pub bounds: [[f32; 3]; 2],
    pub length_mm: f32,
}

fn frame(model: &Model) -> ([usize; 3], [f32; 3]) {
    let spans = [0, 1, 2].map(|i| model.bounds[1][i] - model.bounds[0][i]);
    let axis = (0..3)
        .max_by(|&a, &b| spans[a].total_cmp(&spans[b]))
        .unwrap();
    ([axis, (axis + 1) % 3, (axis + 2) % 3], spans)
}

fn unit(model: &Model) -> f32 {
    if model.source_inches {
        25.4
    } else {
        1.0
    }
}

pub fn layout<'a>(main: &'a Model, extra: &'a [Arc<Model>]) -> Nest<'a> {
    layout_with_gap(main, extra, GAP_MM)
}

pub fn layout_with_gap<'a>(main: &'a Model, extra: &'a [Arc<Model>], gap_mm: f32) -> Nest<'a> {
    let (target, main_spans) = frame(main);
    let x = target[0];
    let mut bounds = main.bounds;
    let mut next = bounds[1][x];
    let gap = gap_mm / unit(main);
    let mut instances = Vec::with_capacity(extra.len() + 1);
    instances.push(Instance {
        model: main,
        basis: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        shift: [0.; 3],
    });
    for model in extra {
        let (mut source, spans) = frame(model);
        let scale = unit(model) / unit(main);
        let mismatch = |a: usize, b: usize| {
            (main_spans[target[1]] - spans[a] * scale).abs()
                + (main_spans[target[2]] - spans[b] * scale).abs()
        };
        let swap = mismatch(source[2], source[1]) + 0.001 < mismatch(source[1], source[2]);
        if swap {
            source.swap(1, 2);
        }
        let mut basis = [[0.; 3]; 3];
        let mut shift = [0.; 3];
        next += gap;
        for i in 0..3 {
            let (from, to) = (source[i], target[i]);
            let sign = if swap && i == 2 { -1.0 } else { 1.0 };
            basis[from][to] = sign * scale;
            shift[to] = if i == 0 {
                next - model.bounds[0][from] * scale
            } else {
                (main.bounds[0][to] + main.bounds[1][to]
                    - sign * scale * (model.bounds[0][from] + model.bounds[1][from]))
                    * 0.5
            };
            let lo = shift[to] + model.bounds[if sign > 0.0 { 0 } else { 1 }][from] * sign * scale;
            let hi = shift[to] + model.bounds[if sign > 0.0 { 1 } else { 0 }][from] * sign * scale;
            bounds[0][to] = bounds[0][to].min(lo);
            bounds[1][to] = bounds[1][to].max(hi);
        }
        next += spans[source[0]] * scale;
        instances.push(Instance {
            model,
            basis,
            shift,
        });
    }
    Nest {
        instances,
        bounds,
        length_mm: (next - main.bounds[0][x]) * unit(main),
    }
}

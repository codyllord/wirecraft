//! Painting the pattern surface and the current distribution.

use super::current;
use super::draw::Pen;
use super::pattern::{colour, Surface, RANGE_DB};
use super::scene::{Floor, Point};
use egui::{Align2, Color32, FontId, Mesh, Pos2, Rect, Shape, Stroke, Vec2};
use model::Antenna;
use nec::FreqResult;

const SURFACE_ALPHA: u8 = 150;

/// How brightly a patch is lit by a fixed lamp, for a sense of shape.
fn shade(c: [Point; 4]) -> f64 {
    let d = |a: Point, b: Point| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    // diagonals, so a patch pinched to a triangle at a pole still has a normal
    let (u, v) = (d(c[2], c[0]), d(c[3], c[1]));
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if length == 0.0 {
        return 1.0;
    }
    let lamp = [0.36, -0.48, 0.8];
    let facing = (n[0] * lamp[0] + n[1] * lamp[1] + n[2] * lamp[2]) / length;
    0.55 + 0.45 * facing.abs()
}

impl Pen<'_> {
    pub(super) fn surface(&self, s: &Surface) {
        // far patches first, so nearer ones cover them
        let mut order: Vec<(f64, usize)> = s
            .patches
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let sum: f64 = p.corners.iter().map(|&c| self.camera.depth(c)).sum();
                (sum, i)
            })
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut mesh = Mesh::default();
        for (_, i) in order {
            let patch = &s.patches[i];
            let base = colour(patch.level);
            let lit = shade(patch.corners);
            let scaled = |v: u8| (f64::from(v) * lit) as u8;
            let fill = Color32::from_rgba_unmultiplied(
                scaled(base.r()),
                scaled(base.g()),
                scaled(base.b()),
                SURFACE_ALPHA,
            );
            let first = mesh.vertices.len() as u32;
            for corner in patch.corners {
                mesh.colored_vertex(self.camera.screen(corner), fill);
            }
            mesh.add_triangle(first, first + 1, first + 2);
            mesh.add_triangle(first, first + 2, first + 3);
        }
        self.painter.add(Shape::mesh(mesh));
    }

    /// Colour key down the left edge.
    pub(super) fn scale_bar(&self, rect: Rect, s: &Surface) {
        const STEPS: u32 = 30;
        let top = rect.left_top() + Vec2::new(4.0, 78.0);
        let height = (rect.height() - 96.0).clamp(40.0, 180.0);
        let step = height / STEPS as f32;
        for i in 0..STEPS {
            let level = 1.0 - f64::from(i) / f64::from(STEPS - 1);
            let cell = Rect::from_min_size(
                top + Vec2::new(0.0, step * i as f32),
                Vec2::new(10.0, step + 0.5),
            );
            self.painter.rect_filled(cell, 0.0, colour(level));
        }
        let font = FontId::proportional(11.0);
        for below in [0.0, 10.0, 20.0, 30.0] {
            let y = height * (below / RANGE_DB) as f32;
            let at = Pos2::new(top.x + 14.0, top.y + y);
            let label = format!("{:.0} dBi", s.max_dbi - below);
            let text = self.colours.text;
            self.painter
                .text(at, Align2::LEFT_CENTER, label, font.clone(), text);
        }
    }

    pub(super) fn currents(&self, a: &Antenna, floor: &Floor, r: &FreqResult) {
        let runs = current::along_wires(a, floor, &r.currents);
        let mut peak: Option<(f64, Point)> = None;
        for run in &runs {
            for pair in run.windows(2) {
                let level = (pair[0].level + pair[1].level) / 2.0;
                self.line(pair[0].at, pair[1].at, Stroke::new(4.0, colour(level)));
                let curve = Stroke::new(1.5, self.colours.text);
                self.line(pair[0].out, pair[1].out, curve);
            }
            for (i, sample) in run.iter().enumerate() {
                if i % 3 == 0 {
                    let tie = self.colours.text.gamma_multiply(0.35);
                    self.line(sample.at, sample.out, Stroke::new(1.0, tie));
                }
                if peak.is_none_or(|(level, _)| sample.level > level) {
                    peak = Some((sample.level, sample.out));
                }
            }
        }
        if let Some((_, at)) = peak {
            let above = Vec2::new(0.0, -4.0);
            let text = self.colours.text;
            self.text(at, above, Align2::CENTER_BOTTOM, "most current", text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shading_stays_in_range_even_for_pinched_patches() {
        let flat = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        assert!((0.55..=1.0).contains(&shade(flat)));
        assert_eq!(shade([[0.0; 3]; 4]), 1.0);
    }
}

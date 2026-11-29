//! Polar pattern plot: linear in dB, outer ring at the pattern maximum.

use egui::{Align2, Color32, FontId, Pos2, Sense, Shape, Stroke, Ui, Vec2};

/// Gain this far below the maximum sits at the centre.
const RANGE_DB: f64 = 30.0;

/// Plot radius, 0 to 1, for a gain relative to the maximum.
fn radius(gain_dbi: f64, max_dbi: f64) -> f64 {
    ((gain_dbi - max_dbi + RANGE_DB) / RANGE_DB).clamp(0.0, 1.0)
}

fn on_circle(centre: Pos2, r: f32, angle_deg: f64) -> Pos2 {
    let a = angle_deg.to_radians() as f32;
    // screen y grows downwards
    centre + Vec2::new(r * a.cos(), -r * a.sin())
}

pub struct Polar<'a> {
    /// (angle in degrees counterclockwise from the right, dBi)
    pub points: &'a [(f64, f64)],
    /// A second curve to compare with, drawn grey. May be empty.
    pub kept: &'a [(f64, f64)],
    pub max_dbi: f64,
    /// Draw only the upper half (over ground).
    pub half: bool,
    /// Labels at 0, 90 and 180 degrees.
    pub labels: [&'a str; 3],
}

impl Polar<'_> {
    pub fn show(&self, ui: &mut Ui, size: f32) {
        let height = if self.half { size * 0.6 } else { size };
        let (response, painter) = ui.allocate_painter(Vec2::new(size, height), Sense::hover());
        let rect = response.rect;
        // margin for the labels outside the ring
        let r = size / 2.0 - 32.0;
        let centre = if self.half {
            Pos2::new(rect.center().x, rect.bottom() - 16.0)
        } else {
            rect.center()
        };
        let grid = Stroke::new(1.0, ui.visuals().weak_text_color().gamma_multiply(0.5));
        let text = ui.visuals().text_color();
        let font = FontId::proportional(11.0);
        let end = if self.half { 180 } else { 360 };
        for below_max in [0.0, 10.0, 20.0] {
            let ring = r * radius(self.max_dbi - below_max, self.max_dbi) as f32;
            let arc: Vec<Pos2> = (0..=end)
                .step_by(5)
                .map(|a| on_circle(centre, ring, f64::from(a)))
                .collect();
            painter.add(Shape::line(arc, grid));
            let label = format!("{:.0}", self.max_dbi - below_max);
            let at = on_circle(centre, ring, 67.5);
            painter.text(at, Align2::LEFT_BOTTOM, label, font.clone(), text);
        }
        for spoke in (0..=end).step_by(30) {
            let edge = on_circle(centre, r, f64::from(spoke));
            painter.line_segment([centre, edge], grid);
        }
        let anchors = [
            Align2::LEFT_CENTER,
            Align2::CENTER_BOTTOM,
            Align2::RIGHT_CENTER,
        ];
        for ((label, anchor), angle) in self.labels.iter().zip(anchors).zip([0.0, 90.0, 180.0]) {
            let at = on_circle(centre, r + 3.0, angle);
            painter.text(at, anchor, label, font.clone(), text);
        }
        let curve = |points: &[(f64, f64)]| -> Vec<Pos2> {
            points
                .iter()
                .map(|&(angle, gain)| {
                    on_circle(centre, r * radius(gain, self.max_dbi) as f32, angle)
                })
                .collect()
        };
        let grey = ui.visuals().weak_text_color();
        painter.add(Shape::line(curve(self.kept), Stroke::new(1.5, grey)));
        let orange = Color32::from_rgb(240, 140, 40);
        painter.add(Shape::line(curve(self.points), Stroke::new(2.0, orange)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_scale() {
        assert_eq!(radius(7.0, 7.0), 1.0);
        assert_eq!(radius(-8.0, 7.0), 0.5);
        assert_eq!(radius(-999.99, 7.0), 0.0);
    }
}

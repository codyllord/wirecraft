//! Wire preview: an orthographic view you can turn by dragging.

use egui::{Align2, Color32, FontId, Pos2, Sense, Stroke, Ui, Vec2};
use model::Antenna;

#[derive(Clone, Copy)]
pub struct View {
    /// Turn about the vertical axis, radians.
    yaw: f64,
    /// Tilt towards a top view, radians.
    pitch: f64,
}

impl Default for View {
    fn default() -> Self {
        View {
            yaw: -0.6,
            pitch: 0.35,
        }
    }
}

impl View {
    /// Model coordinates to (right, up) on screen, in metres.
    fn project(self, p: [f64; 3]) -> (f64, f64) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let right = p[0] * cy - p[1] * sy;
        let depth = p[0] * sy + p[1] * cy;
        (right, p[2] * cp + depth * sp)
    }
}

/// Centre and largest dimension of what has to fit in view.
fn bounds(a: &Antenna) -> ([f64; 3], f64) {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for p in a.wires.iter().flat_map(|w| [w.start, w.end]) {
        for i in 0..3 {
            low[i] = low[i].min(p[i]);
            high[i] = high[i].max(p[i]);
        }
    }
    if a.is_grounded() {
        low[2] = low[2].min(0.0);
    }
    let centre = [0, 1, 2].map(|i| (low[i] + high[i]) / 2.0);
    let size = (0..3).map(|i| high[i] - low[i]).fold(0.0, f64::max);
    (centre, size.max(1e-3))
}

pub fn show(ui: &mut Ui, antenna: &Antenna, view: &mut View, height: f32) {
    let size = Vec2::new(ui.available_width(), height);
    let (response, painter) = ui.allocate_painter(size, Sense::drag());
    let drag = response.drag_delta();
    view.yaw += f64::from(drag.x) * 0.01;
    view.pitch = (view.pitch + f64::from(drag.y) * 0.01).clamp(0.0, std::f64::consts::FRAC_PI_2);
    if antenna.wires.is_empty() {
        return;
    }
    let rect = response.rect;
    let (centre, extent) = bounds(antenna);
    let scale = 0.8 * f64::from(rect.width().min(rect.height())) / extent;
    let screen = |p: [f64; 3]| -> Pos2 {
        let (x, y) = view.project([0, 1, 2].map(|i| p[i] - centre[i]));
        rect.center() + Vec2::new((x * scale) as f32, -(y * scale) as f32)
    };
    let faint = Stroke::new(1.0, ui.visuals().weak_text_color().gamma_multiply(0.4));
    let text = ui.visuals().text_color();
    let font = FontId::proportional(11.0);
    // ground (or, in free space, a reference plane under the antenna)
    let floor = if antenna.is_grounded() {
        0.0
    } else {
        centre[2] - extent / 2.0
    };
    let half = extent * 0.6;
    for i in -3..=3 {
        let t = half * f64::from(i) / 3.0;
        let (x, y) = (centre[0] + t, centre[1] + t);
        let (x0, x1) = (centre[0] - half, centre[0] + half);
        let (y0, y1) = (centre[1] - half, centre[1] + half);
        painter.line_segment([screen([x, y0, floor]), screen([x, y1, floor])], faint);
        painter.line_segment([screen([x0, y, floor]), screen([x1, y, floor])], faint);
    }
    for (end, label) in [([half, 0.0], "x"), ([0.0, half], "y")] {
        let tip = screen([centre[0] + end[0], centre[1] + end[1], floor]);
        painter.text(tip, Align2::CENTER_CENTER, label, font.clone(), text);
    }
    for w in &antenna.wires {
        let stroke = Stroke::new(2.5, Color32::from_rgb(240, 140, 40));
        painter.line_segment([screen(w.start), screen(w.end)], stroke);
    }
    let point = |name: &str, at: f64| {
        let w = &antenna.wires[antenna.wire_index(name)?];
        Some(screen(
            [0, 1, 2].map(|i| w.start[i] + at * (w.end[i] - w.start[i])),
        ))
    };
    for load in &antenna.loads {
        if let Some(p) = point(&load.wire, load.at) {
            painter.circle_filled(p, 4.0, Color32::from_rgb(170, 110, 220));
        }
    }
    if let Some(p) = point(&antenna.feed.wire, antenna.feed.at) {
        painter.circle_filled(p, 5.0, Color32::from_rgb(60, 170, 250));
        painter.text(
            p + Vec2::new(8.0, 0.0),
            Align2::LEFT_CENTER,
            "feed",
            font.clone(),
            text,
        );
    }
    let scale_note = format!("largest dimension {extent:.2} m, drag to turn");
    painter.text(
        rect.left_bottom(),
        Align2::LEFT_BOTTOM,
        scale_note,
        font,
        text,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_and_top_views() {
        let front = View {
            yaw: 0.0,
            pitch: 0.0,
        };
        assert_eq!(front.project([1.0, 5.0, 2.0]), (1.0, 2.0));
        let top = View {
            yaw: 0.0,
            pitch: std::f64::consts::FRAC_PI_2,
        };
        let (x, y) = top.project([1.0, 5.0, 2.0]);
        assert!((x - 1.0).abs() < 1e-9 && (y - 5.0).abs() < 1e-9);
    }
}

//! Viewing angle, zoom, and fitting the model into a rectangle.

use super::scene::Point;
use egui::{Pos2, Rect, Vec2};

#[derive(Clone, Copy)]
pub struct View {
    /// Turn about the vertical axis, radians.
    yaw: f64,
    /// Tilt towards a top view, radians.
    pitch: f64,
    zoom: f64,
    /// Moved by hand, in points.
    pan: Vec2,
    /// Frame the wires alone, not the ground under them.
    pub close_up: bool,
}

impl Default for View {
    fn default() -> Self {
        View {
            yaw: -0.6,
            pitch: 0.35,
            zoom: 1.0,
            pan: Vec2::ZERO,
            close_up: false,
        }
    }
}

impl View {
    /// Forget zoom and pan but keep the angle, for when what is being framed changes.
    pub fn reframe(&mut self) {
        (self.zoom, self.pan) = (1.0, Vec2::ZERO);
    }

    /// Back to the starting angle and zoom, keeping the choice of framing.
    pub fn reset(&mut self) {
        *self = View {
            close_up: self.close_up,
            ..View::default()
        };
    }

    pub fn turn(&mut self, dx: f64, dy: f64) {
        self.yaw += dx * 0.01;
        self.pitch = (self.pitch + dy * 0.01).clamp(0.0, std::f64::consts::FRAC_PI_2);
    }

    pub fn pan_by(&mut self, by: Vec2) {
        self.pan += by;
    }

    pub fn zoom_by(&mut self, scroll: f64) {
        self.zoom = (self.zoom * (scroll * 0.002).exp()).clamp(0.25, 20.0);
    }

    /// Model coordinates to (right, up) on screen, in metres.
    fn project(self, p: Point) -> (f64, f64) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let right = p[0] * cy - p[1] * sy;
        let depth = p[0] * sy + p[1] * cy;
        (right, p[2] * cp + depth * sp)
    }

    /// How far away a point is along the line of sight; bigger is farther.
    pub fn depth(self, p: Point) -> f64 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        (p[0] * sy + p[1] * cy) * cp - p[2] * sp
    }
}

/// Maps model points to the screen so that a set of points fills a rectangle. Zooming in
/// closes on the `focus` point (the antenna), which drifts to the middle as it grows, so it
/// cannot be pushed out of view the way zooming about the middle of the whole scene does.
pub struct Camera {
    view: View,
    scale: f64,
    middle: (f64, f64),
    centre: Pos2,
}

impl Camera {
    pub fn fit(view: View, points: &[Point], focus: Point, rect: Rect) -> Self {
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &p in points {
            let (x, y) = view.project(p);
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let wide = (high.0 - low.0).max(1e-6);
        let tall = (high.1 - low.1).max(1e-6);
        // leave a margin for the labels around the edges
        let room = rect.shrink2(Vec2::new(60.0, 24.0));
        let scale = (f64::from(room.width()) / wide).min(f64::from(room.height()) / tall);
        let whole = ((low.0 + high.0) / 2.0, (low.1 + high.1) / 2.0);
        let target = view.project(focus);
        // 0 at no zoom, towards 1 as it grows: the focus ends up 1/zoom as far from centre
        let shift = 1.0 - view.zoom.max(1.0).powi(-2);
        Camera {
            view,
            scale: scale.max(1e-6) * view.zoom,
            middle: (
                whole.0 + shift * (target.0 - whole.0),
                whole.1 + shift * (target.1 - whole.1),
            ),
            centre: rect.center() + view.pan,
        }
    }

    pub fn depth(&self, p: Point) -> f64 {
        self.view.depth(p)
    }

    pub fn screen(&self, p: Point) -> Pos2 {
        let (x, y) = self.view.project(p);
        let dx = (x - self.middle.0) * self.scale;
        let dy = (y - self.middle.1) * self.scale;
        self.centre + Vec2::new(dx as f32, -dy as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_and_top_views() {
        let mut view = View {
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
            pan: Vec2::ZERO,
            close_up: false,
        };
        assert_eq!(view.project([1.0, 5.0, 2.0]), (1.0, 2.0));
        view.pitch = std::f64::consts::FRAC_PI_2;
        let (x, y) = view.project([1.0, 5.0, 2.0]);
        assert!((x - 1.0).abs() < 1e-9 && (y - 5.0).abs() < 1e-9);
    }

    #[test]
    fn nearer_things_have_less_depth() {
        let mut view = View::default();
        (view.yaw, view.pitch) = (0.0, 0.0);
        assert!(view.depth([0.0, -5.0, 0.0]) < view.depth([0.0, 5.0, 0.0]));
        view.pitch = std::f64::consts::FRAC_PI_2;
        // seen from above, higher is nearer
        assert!(view.depth([0.0, 0.0, 5.0]) < view.depth([0.0, 0.0, 0.0]));
    }

    #[test]
    fn zooming_in_closes_on_the_focus() {
        // like an antenna high above its ground
        let points = [[0.0, 0.0, 0.0], [0.0, 0.0, 32.0], [20.0, 20.0, 0.0]];
        let focus = points[1];
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 300.0));
        let mut view = View::default();
        let mut last = f32::INFINITY;
        for _ in 0..8 {
            let at = Camera::fit(view, &points, focus, rect).screen(focus);
            let off_centre = (at - rect.center()).length();
            assert!(
                rect.contains(at) && off_centre <= last + 0.01,
                "{off_centre}"
            );
            last = off_centre;
            view.zoom_by(400.0);
        }
        // at the zoom limit it is a twentieth as far out as it started
        let started = (Camera::fit(View::default(), &points, focus, rect).screen(focus)
            - rect.center())
        .length();
        assert!(last < started / 10.0, "{last} of {started}");
    }

    #[test]
    fn everything_lands_inside_the_rectangle() {
        let points = [[-30.0, 0.0, 0.0], [30.0, 5.0, 0.0], [0.0, -8.0, 12.0]];
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 300.0));
        let camera = Camera::fit(View::default(), &points, points[0], rect);
        for p in points {
            assert!(rect.contains(camera.screen(p)), "{p:?}");
        }
    }
}

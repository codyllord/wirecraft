//! Which way the antenna is seen from, and the orthographic projection that follows.

use crate::scene::Point;

/// The starting angle of the 3D view: a little round from the side and a little above.
pub const DEFAULT_YAW: f64 = -0.6;
pub const DEFAULT_PITCH: f64 = 0.35;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Angle {
    /// Turn about the vertical axis, radians.
    pub yaw: f64,
    /// Tilt towards a top view, radians: 0 is level, pi/2 straight down.
    pub pitch: f64,
}

impl Default for Angle {
    fn default() -> Self {
        Angle {
            yaw: DEFAULT_YAW,
            pitch: DEFAULT_PITCH,
        }
    }
}

impl Angle {
    /// Model coordinates to (right, up) on screen, in metres.
    pub fn project(self, p: Point) -> (f64, f64) {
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

/// Centre of the box around the wires.
pub fn middle_of(a: &model::Antenna) -> Point {
    let ends = || a.wires.iter().flat_map(|w| [w.start, w.end]);
    [0, 1, 2].map(|i| {
        let low = ends().map(|p| p[i]).fold(f64::INFINITY, f64::min);
        let high = ends().map(|p| p[i]).fold(f64::NEG_INFINITY, f64::max);
        (low + high) / 2.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_and_top_views() {
        let mut angle = Angle {
            yaw: 0.0,
            pitch: 0.0,
        };
        assert_eq!(angle.project([1.0, 5.0, 2.0]), (1.0, 2.0));
        angle.pitch = std::f64::consts::FRAC_PI_2;
        let (x, y) = angle.project([1.0, 5.0, 2.0]);
        assert!((x - 1.0).abs() < 1e-9 && (y - 5.0).abs() < 1e-9);
    }

    #[test]
    fn nearer_things_have_less_depth() {
        let mut angle = Angle {
            yaw: 0.0,
            pitch: 0.0,
        };
        assert!(angle.depth([0.0, -5.0, 0.0]) < angle.depth([0.0, 5.0, 0.0]));
        angle.pitch = std::f64::consts::FRAC_PI_2;
        // seen from above, higher is nearer
        assert!(angle.depth([0.0, 0.0, 5.0]) < angle.depth([0.0, 0.0, 0.0]));
    }
}

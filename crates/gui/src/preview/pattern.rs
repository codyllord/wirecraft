//! The far field as a surface: distance from the centre and colour both show gain.

use super::scene::{Floor, Point};
use egui::Color32;
use model::Antenna;
use nec::FreqResult;

/// Gain this far below the maximum sits at the centre, as on the polar plots.
pub const RANGE_DB: f64 = 30.0;
/// Radius of the strongest direction, as a share of the floor's width.
const REACH: f64 = 0.55;

/// 0 at `RANGE_DB` or more below the maximum, 1 at the maximum.
fn level(gain_dbi: f64, max_dbi: f64) -> f64 {
    ((gain_dbi - max_dbi + RANGE_DB) / RANGE_DB).clamp(0.0, 1.0)
}

/// Blue (weak) through green and yellow to red (strongest).
pub fn colour(level: f64) -> Color32 {
    const STOPS: [[f64; 3]; 5] = [
        [40.0, 60.0, 190.0],
        [30.0, 160.0, 200.0],
        [60.0, 180.0, 80.0],
        [230.0, 200.0, 50.0],
        [220.0, 60.0, 50.0],
    ];
    let at = level.clamp(0.0, 1.0) * (STOPS.len() - 1) as f64;
    let i = (at.floor() as usize).min(STOPS.len() - 2);
    let t = at - i as f64;
    let [r, g, b] = [0, 1, 2].map(|c| (STOPS[i][c] + t * (STOPS[i + 1][c] - STOPS[i][c])) as u8);
    Color32::from_rgb(r, g, b)
}

pub struct Patch {
    pub corners: [Point; 4],
    /// Of the patch's four corners, averaged.
    pub level: f64,
}

pub struct Surface {
    pub patches: Vec<Patch>,
    pub max_dbi: f64,
}

/// Distinct angles in rising order.
fn angles(values: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut v: Vec<f64> = values.collect();
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    v
}

fn key(theta: f64, phi: f64) -> (i64, i64) {
    ((theta * 100.0).round() as i64, (phi * 100.0).round() as i64)
}

impl Surface {
    /// Centred under the antenna on the ground, or on the antenna itself in free space.
    pub fn new(a: &Antenna, floor: &Floor, r: &FreqResult) -> Option<Self> {
        let max_dbi = r.peak()?.gain_dbi;
        let radius = REACH * (floor.x.1 - floor.x.0).max(floor.y.1 - floor.y.0);
        let ends = || a.wires.iter().flat_map(|w| [w.start, w.end]);
        let middle = |i: usize| {
            let low = ends().map(|p| p[i]).fold(f64::INFINITY, f64::min);
            let high = ends().map(|p| p[i]).fold(f64::NEG_INFINITY, f64::max);
            (low + high) / 2.0
        };
        let z0 = if a.is_grounded() { 0.0 } else { middle(2) };
        let centre = [middle(0), middle(1), z0];
        let gains: std::collections::HashMap<_, _> = r
            .pattern
            .iter()
            .map(|p| (key(p.theta_deg, p.phi_deg), p.gain_dbi))
            .collect();
        let thetas = angles(r.pattern.iter().map(|p| p.theta_deg));
        let phis = angles(r.pattern.iter().map(|p| p.phi_deg));
        let point = |theta: f64, phi: f64| -> Option<(Point, f64)> {
            let level = level(*gains.get(&key(theta, phi))?, max_dbi);
            let (st, ct) = theta.to_radians().sin_cos();
            let (sp, cp) = phi.to_radians().sin_cos();
            let reach = radius * level;
            let at = [
                centre[0] + reach * st * cp,
                centre[1] + reach * st * sp,
                centre[2] + reach * ct,
            ];
            Some((at, level))
        };
        let mut patches = Vec::new();
        for t in thetas.windows(2) {
            for p in phis.windows(2) {
                let four = [
                    point(t[0], p[0]),
                    point(t[1], p[0]),
                    point(t[1], p[1]),
                    point(t[0], p[1]),
                ];
                if let [Some(a), Some(b), Some(c), Some(d)] = four {
                    patches.push(Patch {
                        corners: [a.0, b.0, c.0, d.0],
                        level: (a.1 + b.1 + c.1 + d.1) / 4.0,
                    });
                }
            }
        }
        Some(Surface { patches, max_dbi })
    }

    pub fn points(&self) -> impl Iterator<Item = Point> + '_ {
        self.patches.iter().flat_map(|p| p.corners)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Ground, Kind, Template};

    #[test]
    fn levels_and_colours() {
        assert_eq!(level(7.0, 7.0), 1.0);
        assert_eq!(level(-999.99, 7.0), 0.0);
        assert_eq!(colour(0.0), Color32::from_rgb(40, 60, 190));
        assert_eq!(colour(1.0), Color32::from_rgb(220, 60, 50));
    }

    // needs the engine: scripts/build-necpp.sh
    #[test]
    fn the_surface_over_ground_stays_above_it() {
        let a = Template::sized(Kind::Dipole, 14.1).build(Ground::Perfect {}, None);
        let mesh = model::Mesh::new(&a, 14.1);
        let request = nec::Request::Pattern { step_deg: 5 };
        let sweep = nec::Sweep::single(14.1);
        let r = nec::solve(&nec::default_engine(), &a, &mesh, sweep, request).unwrap();
        let surface = Surface::new(&a, &Floor::new(&a), &r[0]).unwrap();
        assert_eq!(surface.patches.len(), 18 * 72);
        assert!(surface.points().all(|p| p[2] > -1e-6));
    }
}

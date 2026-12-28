//! How finely each wire is cut into segments.

use crate::{Antenna, Wire};

/// Default segments per wavelength.
const PER_WAVELENGTH: f64 = 40.0;
/// More segments than this in one solve are refused. The solver's matrix takes 16 bytes per
/// segment pair (under 0.6 GB here) and its time grows with the cube; without a limit, a
/// mistyped length takes all of the machine's memory.
pub const MAX_SEGMENTS: u64 = 6000;
/// Segments shorter than this many radii break the thin-wire assumption.
pub(crate) const MIN_LENGTH_PER_RADIUS: f64 = 8.0;

pub fn wavelength_m(freq_mhz: f64) -> f64 {
    299.792458 / freq_mhz
}

/// Segment count for every wire, in wire order.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub segments: Vec<u32>,
}

/// Odd, so that `at = 0.5` lands exactly on a segment.
fn odd(n: u32) -> u32 {
    n | 1
}

fn auto_segments(wire: &Wire, freq_mhz: f64) -> u32 {
    let wanted = (wire.length_m() * PER_WAVELENGTH / wavelength_m(freq_mhz)).ceil();
    let most = (wire.length_m() / (MIN_LENGTH_PER_RADIUS * wire.radius_m())).floor();
    // float-to-int casts saturate, and NaN becomes 0
    let n = odd(wanted.min(most).max(1.0) as u32);
    if f64::from(n) > most && n > 2 {
        n - 2
    } else {
        n
    }
}

impl Mesh {
    /// Mesh suited to `freq_mhz`; for a sweep pass the highest frequency.
    pub fn new(antenna: &Antenna, freq_mhz: f64) -> Self {
        let segments = antenna
            .wires
            .iter()
            // an even count would put a centre feed off centre, and move it on refinement
            .map(|w| {
                w.segments.map_or_else(
                    || auto_segments(w, freq_mhz),
                    |n| if n == 0 { 0 } else { odd(n) },
                )
            })
            .collect();
        Mesh { segments }
    }

    /// Roughly twice as fine, for convergence checks. Fixed segment counts are refined too.
    pub fn refined(&self) -> Self {
        Mesh {
            segments: self.segments.iter().map(|n| 2 * n + 1).collect(),
        }
    }

    /// 1-based segment holding the point `at` (0..=1) of wire `index`.
    pub fn segment_at(&self, index: usize, at: f64) -> u32 {
        let n = self.segments[index];
        ((at * f64::from(n)).floor() as u32 + 1).min(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::DIPOLE;

    #[test]
    fn mesh_is_odd_and_follows_frequency() {
        let a = Antenna::from_toml(DIPOLE).unwrap();
        let low = Mesh::new(&a, 14.2);
        let high = Mesh::new(&a, 28.4);
        assert_eq!(low.segments[0] % 2, 1);
        assert!(high.segments[0] > low.segments[0]);
        assert_eq!(low.refined().segments[0], 2 * low.segments[0] + 1);
    }

    #[test]
    fn fixed_counts_are_made_odd() {
        let mut a = Antenna::from_toml(DIPOLE).unwrap();
        a.wires[0].segments = Some(20);
        assert_eq!(Mesh::new(&a, 14.2).segments, [21]);
    }

    #[test]
    fn feed_positions_map_to_segments() {
        let mesh = Mesh { segments: vec![21] };
        assert_eq!(mesh.segment_at(0, 0.0), 1);
        assert_eq!(mesh.segment_at(0, 0.5), 11);
        assert_eq!(mesh.segment_at(0, 1.0), 21);
    }

    #[test]
    fn fat_wires_are_not_cut_too_short() {
        let mut a = Antenna::from_toml(DIPOLE).unwrap();
        a.wires[0].diameter_mm = 200.0;
        let n = Mesh::new(&a, 300.0).segments[0];
        assert!(a.wires[0].length_m() / f64::from(n) >= 8.0 * 0.1, "{n}");
    }
}

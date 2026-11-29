//! Current along each wire, laid out as points to draw. No drawing here.

use super::scene::{Floor, Point};
use model::Antenna;
use nec::SegmentCurrent;

/// Height of the strongest current's curve, as a share of the floor's width.
const REACH: f64 = 0.12;

pub struct Sample {
    /// On the wire.
    pub at: Point,
    /// Offset from the wire by the current: the far side of zero means reversed phase.
    pub out: Point,
    /// 0 to 1 of the strongest current anywhere.
    pub level: f64,
}

/// One run of samples per wire. Wire tags are wire order from 1.
pub fn along_wires(a: &Antenna, floor: &Floor, currents: &[SegmentCurrent]) -> Vec<Vec<Sample>> {
    let strongest = currents
        .iter()
        .copied()
        .max_by(|x, y| x.magnitude_a.total_cmp(&y.magnitude_a));
    let Some(strongest) = strongest.filter(|c| c.magnitude_a > 0.0) else {
        return Vec::new();
    };
    let reach = REACH * (floor.x.1 - floor.x.0).max(floor.y.1 - floor.y.0);
    (1u32..)
        .zip(&a.wires)
        .map(|(tag, w)| {
            let mine: Vec<&SegmentCurrent> = currents.iter().filter(|c| c.tag == tag).collect();
            let rise = (w.end[2] - w.start[2]).abs();
            // upwards from a flatter wire, sideways from a steeper one
            let axis = if rise < 0.7 * w.length_m() { 2 } else { 0 };
            let count = mine.len() as f64;
            mine.iter()
                .enumerate()
                .map(|(i, c)| {
                    let t = (i as f64 + 0.5) / count;
                    let at = [0, 1, 2].map(|k| w.start[k] + t * (w.end[k] - w.start[k]));
                    let level = c.magnitude_a / strongest.magnitude_a;
                    let turned = (c.phase_deg - strongest.phase_deg).to_radians().cos() < 0.0;
                    let mut out = at;
                    out[axis] += reach * level * if turned { -1.0 } else { 1.0 };
                    Sample { at, out, level }
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Ground, Kind, Template};

    #[test]
    fn reversed_phase_goes_the_other_way() {
        let a = Template::sized(Kind::Dipole, 14.1).build(Ground::Perfect {}, None);
        let current = |magnitude_a, phase_deg| SegmentCurrent {
            tag: 1,
            magnitude_a,
            phase_deg,
        };
        let currents = [current(1.0, 10.0), current(0.5, 190.0)];
        let runs = along_wires(&a, &Floor::new(&a), &currents);
        let height = a.wires[0].start[2];
        assert!(runs[0][0].out[2] > height && runs[0][1].out[2] < height);
        assert_eq!(runs[0][1].level, 0.5);
        assert!(along_wires(&a, &Floor::new(&a), &[current(0.0, 0.0)]).is_empty());
    }
}

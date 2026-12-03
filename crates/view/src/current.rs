//! Current along each wire, laid out as points to draw. No drawing here.

use crate::scene::{Floor, Point};
use model::{Antenna, Wire};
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

fn reach(floor: &Floor) -> f64 {
    REACH * (floor.x.1 - floor.x.0).max(floor.y.1 - floor.y.0)
}

/// Upwards from a flatter wire, sideways from a steeper one.
fn offset_axis(w: &Wire) -> usize {
    if (w.end[2] - w.start[2]).abs() < 0.7 * w.length_m() {
        2
    } else {
        0
    }
}

/// Everywhere a curve could go, so the view can be framed before there is a solution.
pub fn envelope(a: &Antenna, floor: &Floor) -> Vec<Point> {
    let far = reach(floor);
    a.wires
        .iter()
        .flat_map(|w| {
            let axis = offset_axis(w);
            [w.start, w.end].into_iter().flat_map(move |p| {
                [-far, far].map(|d| {
                    let mut out = p;
                    out[axis] += d;
                    out
                })
            })
        })
        .collect()
}

/// Which side of its wire each segment's curve belongs: +1 or -1. The side changes only where
/// the phase jumps by more than 90 degrees between neighbours, which is a reversal at a null;
/// slow drift does not count. The strongest segment of the wire is put on the + side.
///
/// Wires are judged separately: a phase is relative to its wire's own direction, so comparing
/// two wires would invent reversals wherever they point opposite ways.
fn sides(mine: &[&SegmentCurrent]) -> Vec<f64> {
    let mut side = 1.0;
    let mut previous = None;
    let mut sides: Vec<f64> = mine
        .iter()
        .map(|c| {
            let turned = previous.is_some_and(|p: f64| (c.phase_deg - p).to_radians().cos() < 0.0);
            if turned {
                side = -side;
            }
            previous = Some(c.phase_deg);
            side
        })
        .collect();
    let strongest =
        (0..mine.len()).max_by(|&a, &b| mine[a].magnitude_a.total_cmp(&mine[b].magnitude_a));
    if strongest.is_some_and(|i| sides[i] < 0.0) {
        sides.iter_mut().for_each(|s| *s = -*s);
    }
    sides
}

/// One run of samples per wire. Wire tags are wire order from 1.
pub fn along_wires(a: &Antenna, floor: &Floor, currents: &[SegmentCurrent]) -> Vec<Vec<Sample>> {
    let strongest = currents.iter().map(|c| c.magnitude_a).fold(0.0, f64::max);
    if strongest <= 0.0 {
        return Vec::new();
    }
    let far = reach(floor);
    (1u32..)
        .zip(&a.wires)
        .map(|(tag, w)| {
            let mine: Vec<&SegmentCurrent> = currents.iter().filter(|c| c.tag == tag).collect();
            let axis = offset_axis(w);
            let count = mine.len() as f64;
            mine.iter()
                .zip(sides(&mine))
                .enumerate()
                .map(|(i, (c, side))| {
                    let t = (i as f64 + 0.5) / count;
                    let at = [0, 1, 2].map(|k| w.start[k] + t * (w.end[k] - w.start[k]));
                    let level = c.magnitude_a / strongest;
                    let mut out = at;
                    out[axis] += far * level * side;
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

    fn current(tag: u32, magnitude_a: f64, phase_deg: f64) -> SegmentCurrent {
        SegmentCurrent {
            tag,
            magnitude_a,
            phase_deg,
        }
    }

    fn above(currents: &[SegmentCurrent]) -> Vec<bool> {
        let a = Template::sized(Kind::Yagi, 14.1).build(Ground::Perfect {}, None);
        let runs = along_wires(&a, &Floor::new(&a), currents);
        let height = a.wires[0].start[2];
        runs.iter().flatten().map(|s| s.out[2] > height).collect()
    }

    #[test]
    fn the_curve_crosses_only_at_a_real_reversal() {
        let reversal = [current(1, 1.0, 10.0), current(1, 0.5, 190.0)];
        assert_eq!(above(&reversal), [true, false]);
        // drifting through quadrature is not a reversal
        let drift = [
            current(1, 1.0, 0.0),
            current(1, 0.9, 88.0),
            current(1, 0.9, 92.0),
        ];
        assert_eq!(above(&drift), [true, true, true]);
    }

    #[test]
    fn wires_are_not_compared_with_each_other() {
        // two wires carrying one current but pointing opposite ways read 180 degrees apart
        let two = [current(1, 1.0, 0.0), current(2, 0.8, 180.0)];
        assert_eq!(above(&two), [true, true]);
        let a = Template::sized(Kind::Dipole, 14.1).build(Ground::Perfect {}, None);
        assert!(along_wires(&a, &Floor::new(&a), &[current(1, 0.0, 0.0)]).is_empty());
    }
}

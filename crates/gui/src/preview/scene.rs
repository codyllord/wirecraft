//! What goes into the 3D view besides the wires: sizes, spacings and labels. No drawing here.

use model::{Antenna, Wire};

pub type Point = [f64; 3];

pub const PERSON_M: f64 = 1.75;
/// Below this antenna size a person would dwarf it, so none is drawn.
const SMALLEST_FOR_PERSON_M: f64 = 3.0;

/// 1, 2 or 5 times a power of ten, giving about `cells` steps across `span`.
pub fn nice_step(span: f64, cells: f64) -> f64 {
    let raw = span / cells;
    let decade = 10f64.powf(raw.log10().floor());
    let multiple = match raw / decade {
        m if m < 1.5 => 1.0,
        m if m < 3.5 => 2.0,
        m if m < 7.5 => 5.0,
        _ => 10.0,
    };
    multiple * decade
}

pub fn metres(v: f64) -> String {
    if v.abs() >= 1.0 {
        format!("{v:.2} m")
    } else {
        format!("{:.0} cm", v * 100.0)
    }
}

/// The reference plane: a square grid of whole `step`s around the antenna.
pub struct Floor {
    pub z: f64,
    pub step: f64,
    pub x: (f64, f64),
    pub y: (f64, f64),
}

impl Floor {
    pub fn new(a: &Antenna) -> Self {
        let ends: Vec<Point> = a.wires.iter().flat_map(|w| [w.start, w.end]).collect();
        let range = |i: usize| {
            ends.iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |r, p| {
                    (r.0.min(p[i]), r.1.max(p[i]))
                })
        };
        let (x, y, z) = (range(0), range(1), range(2));
        let height = if a.is_grounded() { z.1 } else { z.1 - z.0 };
        // wide enough for the antenna, and not a postage stamp under a tall one
        let span = (x.1 - x.0).max(y.1 - y.0).max(height).max(1e-3) * 1.3;
        let step = nice_step(span, 6.0);
        let around = |(low, high): (f64, f64)| {
            let middle = (low + high) / 2.0;
            let first = ((middle - span / 2.0) / step).floor() * step;
            let last = ((middle + span / 2.0) / step).ceil() * step;
            (first, last)
        };
        // in free space the plane is only a reference, set below the antenna
        let floor_z = if a.is_grounded() {
            0.0
        } else {
            z.0 - span / 3.0
        };
        Floor {
            z: floor_z,
            step,
            x: around(x),
            y: around(y),
        }
    }

    /// Grid line positions from one edge to the other.
    pub fn lines(&self, (low, high): (f64, f64)) -> impl Iterator<Item = f64> + '_ {
        let count = ((high - low) / self.step).round() as u32;
        (0..=count).map(move |i| low + self.step * f64::from(i))
    }

    pub fn corners(&self) -> [Point; 4] {
        let (x, y, z) = (self.x, self.y, self.z);
        [[x.0, y.0, z], [x.1, y.0, z], [x.1, y.1, z], [x.0, y.1, z]]
    }
}

/// Where to stand the scale figure, if one makes sense.
pub fn person_at(a: &Antenna, floor: &Floor) -> Option<Point> {
    let size = (floor.x.1 - floor.x.0).max(floor.y.1 - floor.y.0);
    (a.is_grounded() && size >= SMALLEST_FOR_PERSON_M).then_some([
        floor.x.0 + 0.85 * (floor.x.1 - floor.x.0),
        floor.y.0 + 0.15 * (floor.y.1 - floor.y.0),
        0.0,
    ])
}

/// One wire per distinct length, so a ring of radials or a pair of elements is labelled once.
pub fn wires_to_label(a: &Antenna) -> Vec<&Wire> {
    let mut chosen: Vec<&Wire> = Vec::new();
    for w in &a.wires {
        if !chosen
            .iter()
            .any(|c| (c.length_m() - w.length_m()).abs() < 0.005)
        {
            chosen.push(w);
        }
    }
    chosen
}

/// One wire end per distinct height above ground, for the height markers.
pub fn heights_to_mark(a: &Antenna) -> Vec<Point> {
    let mut chosen: Vec<Point> = Vec::new();
    for p in a.wires.iter().flat_map(|w| [w.start, w.end]) {
        if p[2] > 0.0 && !chosen.iter().any(|c| (c[2] - p[2]).abs() < 0.005) {
            chosen.push(p);
        }
    }
    chosen
}

/// The support a Yagi's elements sit on, as the element centres in order along it. Found from
/// the geometry, so it also shows for a project file: three or more level, parallel wires whose
/// centres share a line square to them. It is a drawing aid; the boom is not simulated.
pub fn boom(a: &Antenna) -> Option<Vec<Point>> {
    const TOLERANCE_M: f64 = 0.005;
    let centre = |w: &Wire| [0, 1, 2].map(|i| (w.start[i] + w.end[i]) / 2.0);
    let along = |w: &Wire| {
        let d = [w.end[0] - w.start[0], w.end[1] - w.start[1]];
        let length = d[0].hypot(d[1]);
        let level = (w.end[2] - w.start[2]).abs() < TOLERANCE_M && length > TOLERANCE_M;
        level.then(|| [d[0] / length, d[1] / length])
    };
    let first = a.wires.first().filter(|_| a.wires.len() >= 3)?;
    let element = along(first)?;
    let square = [-element[1], element[0]];
    let origin = centre(first);
    let mut centres = Vec::new();
    for w in &a.wires {
        let d = along(w)?;
        let parallel = (d[0] * element[1] - d[1] * element[0]).abs() < 1e-3;
        let c = centre(w);
        let (dx, dy) = (c[0] - origin[0], c[1] - origin[1]);
        let off_line = (dx * element[0] + dy * element[1]).abs();
        if !parallel || off_line > TOLERANCE_M || (c[2] - origin[2]).abs() > TOLERANCE_M {
            return None;
        }
        centres.push((dx * square[0] + dy * square[1], c));
    }
    centres.sort_by(|p, q| p.0.total_cmp(&q.0));
    Some(centres.into_iter().map(|(_, c)| c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Ground, Kind, Template};

    fn antenna(kind: Kind, freq_mhz: f64, ground: Ground) -> Antenna {
        Template::sized(kind, freq_mhz).build(ground, None)
    }

    #[test]
    fn steps_are_round_numbers() {
        assert_eq!(nice_step(13.0, 6.0), 2.0);
        assert_eq!(nice_step(40.0, 6.0), 5.0);
        assert!((nice_step(1.3, 6.0) - 0.2).abs() < 1e-12);
    }

    #[test]
    fn floor_covers_the_antenna_in_whole_steps() {
        let a = antenna(Kind::Efhw, 7.1, Ground::Perfect {});
        let floor = Floor::new(&a);
        for p in a.wires.iter().flat_map(|w| [w.start, w.end]) {
            assert!(floor.x.0 <= p[0] && p[0] <= floor.x.1);
            assert!(floor.y.0 <= p[1] && p[1] <= floor.y.1);
        }
        let lines: Vec<f64> = floor.lines(floor.x).collect();
        assert_eq!(lines.last(), Some(&floor.x.1));
        assert_eq!(floor.z, 0.0);
    }

    #[test]
    fn a_yagi_has_a_boom_and_other_antennas_do_not() {
        let yagi = antenna(Kind::Yagi, 14.1, Ground::Perfect {});
        let centres = boom(&yagi).unwrap();
        assert_eq!(centres.len(), 3);
        // in order from one end to the other, whichever way round
        assert!((centres[1][0]).abs() < 1e-9, "driven element in the middle");
        for kind in [Kind::Dipole, Kind::Vertical, Kind::Efhw] {
            assert!(
                boom(&antenna(kind, 14.1, Ground::Perfect {})).is_none(),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn repeats_are_labelled_once() {
        let a = antenna(Kind::Vertical, 14.1, Ground::Perfect {});
        assert_eq!(wires_to_label(&a).len(), 2); // radiator and one radial
        assert_eq!(heights_to_mark(&a).len(), 2); // base and tip
    }

    #[test]
    fn no_person_beside_a_tiny_or_floating_antenna() {
        let floating = antenna(Kind::Dipole, 14.1, Ground::Free {});
        assert!(person_at(&floating, &Floor::new(&floating)).is_none());
        let tiny = antenna(Kind::Dipole, 1296.0, Ground::Perfect {});
        assert!(person_at(&tiny, &Floor::new(&tiny)).is_none());
        let hf = antenna(Kind::Dipole, 14.1, Ground::Perfect {});
        assert!(person_at(&hf, &Floor::new(&hf)).is_some());
    }
}

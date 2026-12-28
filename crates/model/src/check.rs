//! Geometry rules for NEC-2 style solvers, applied before any engine sees the model.
//! Engines differ in what they catch (nec2c accepts crossing wires), so we check ourselves.

mod geometry;

use crate::mesh::{wavelength_m, Mesh, MIN_LENGTH_PER_RADIUS};
use crate::{Antenna, Ground, Wire};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// The results would be meaningless; do not run.
    Error,
    /// Runs, but treat the results with suspicion.
    Warning,
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub severity: Severity,
    pub message: String,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let level = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(f, "{level}: {}", self.message)
    }
}

#[derive(Default)]
pub(crate) struct Issues(Vec<Issue>);

impl Issues {
    fn error(&mut self, message: String) {
        self.0.push(Issue {
            severity: Severity::Error,
            message,
        });
    }

    fn warn(&mut self, message: String) {
        self.0.push(Issue {
            severity: Severity::Warning,
            message,
        });
    }
}

fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// Things that make the description itself unusable, whatever the mesh.
fn check_description(a: &Antenna, mesh: &Mesh, out: &mut Issues) {
    if a.wires.is_empty() {
        out.error("no wires".into());
    }
    for (i, w) in a.wires.iter().enumerate() {
        if a.wire_index(&w.name) != Some(i) {
            out.error(format!("two wires are called {:?}", w.name));
        }
        let finite = w.start.iter().chain(&w.end).all(|v| v.is_finite());
        if !finite || !positive(w.diameter_mm) || !positive(w.length_m()) {
            out.error(format!("wire {:?}: needs a length and a diameter", w.name));
        }
        if mesh.segments.get(i).is_none_or(|&n| n == 0) {
            out.error(format!("wire {:?}: has no segments", w.name));
        }
    }
    let points = std::iter::once((&a.feed.wire, a.feed.at, "feed"))
        .chain(a.loads.iter().map(|l| (&l.wire, l.at, "load")));
    for (wire, at, what) in points {
        if a.wire_index(wire).is_none() {
            out.error(format!("{what} is on unknown wire {wire:?}"));
        }
        if !(0.0..=1.0).contains(&at) {
            out.error(format!("{what} position {at} is outside 0..1"));
        }
    }
    if !positive(a.feed.reference_ohm()) {
        out.error("feed impedance and ratio must be positive".into());
    }
    if a.wire_conductivity_s_m.is_some_and(|s| !positive(s)) {
        out.error("wire conductivity must be positive".into());
    }
}

fn check_values(a: &Antenna, out: &mut Issues) {
    let not_negative = |v: f64| v.is_finite() && v >= 0.0;
    for l in &a.loads {
        // to the solver, an empty parallel circuit is a division by zero: every figure is NaN
        if l.parallel && l.l_uh == 0.0 && l.c_pf == 0.0 && l.r_ohm == 0.0 {
            out.error(format!("load on {:?}: a trap needs L, C or R", l.wire));
        }
        if l.q.is_some_and(|q| !positive(q)) {
            out.error(format!("load on {:?}: Q must be positive", l.wire));
        }
        if ![l.r_ohm, l.l_uh, l.c_pf].into_iter().all(not_negative) {
            out.error(format!(
                "load on {:?}: r, l and c cannot be negative",
                l.wire
            ));
        }
    }
    if let Ground::Real {
        permittivity,
        conductivity_s_m,
    } = a.ground
    {
        if !(permittivity.is_finite() && permittivity >= 1.0) || !not_negative(conductivity_s_m) {
            out.error("ground needs permittivity >= 1 and conductivity >= 0".into());
        }
    }
}

fn check_segments(w: &Wire, n: u32, wavelength: f64, out: &mut Issues) {
    let segment = w.length_m() / f64::from(n);
    let name = &w.name;
    let in_wl = segment / wavelength;
    if in_wl > 0.1 {
        out.error(format!(
            "wire {name:?}: segments are {in_wl:.3} wl, limit 0.1"
        ));
    } else if in_wl > 0.05 {
        out.warn(format!(
            "wire {name:?}: segments are {in_wl:.3} wl, prefer under 0.05"
        ));
    } else if in_wl < 0.001 {
        out.warn(format!("wire {name:?}: segments under 0.001 wl"));
    }
    let per_radius = segment / w.radius_m();
    if per_radius < 2.0 {
        out.error(format!("wire {name:?}: segments shorter than its diameter"));
    } else if per_radius < MIN_LENGTH_PER_RADIUS {
        out.warn(format!(
            "wire {name:?}: segments only {per_radius:.1} radii long"
        ));
    }
}

fn check_ground(a: &Antenna, w: &Wire, wavelength: f64, out: &mut Issues) {
    if !a.is_grounded() {
        return;
    }
    let (z1, z2) = (w.start[2], w.end[2]);
    let name = &w.name;
    if z1 < 0.0 || z2 < 0.0 {
        out.error(format!("wire {name:?}: goes below ground"));
    } else if z1 == 0.0 && z2 == 0.0 {
        out.error(format!("wire {name:?}: lies on the ground"));
    } else if matches!(a.ground, Ground::Real { .. }) {
        if z1 == 0.0 || z2 == 0.0 {
            out.warn(format!(
                "wire {name:?}: NEC-2 cannot model a connection to real ground accurately"
            ));
        } else if z1.min(z2) < 0.02 * wavelength {
            out.warn(format!(
                "wire {name:?}: under 0.02 wl above real ground, results unreliable"
            ));
        }
    }
}

/// Check `antenna` cut as `mesh` for use at `freq_mhz`.
pub fn check(antenna: &Antenna, mesh: &Mesh, freq_mhz: f64) -> Vec<Issue> {
    let mut out = Issues::default();
    if !positive(freq_mhz) {
        out.error(format!("frequency {freq_mhz} MHz is not usable"));
        return out.0;
    }
    check_description(antenna, mesh, &mut out);
    check_values(antenna, &mut out);
    if !out.0.is_empty() {
        // the geometry rules assume a well formed description
        return out.0;
    }
    let wavelength = wavelength_m(freq_mhz);
    let total: u64 = mesh.segments.iter().map(|&n| u64::from(n)).sum();
    if total > crate::MAX_SEGMENTS {
        out.error(format!(
            "{total} segments, limit {}: too large to solve. Check the lengths and frequency",
            crate::MAX_SEGMENTS
        ));
    }
    for (w, &n) in antenna.wires.iter().zip(&mesh.segments) {
        check_segments(w, n, wavelength, &mut out);
        check_ground(antenna, w, wavelength, &mut out);
    }
    geometry::check_pairs(antenna, mesh, &mut out);
    out.0
}

#[cfg(test)]
mod size_tests {
    use crate::{check, Ground, Kind, Mesh, Severity, Template};

    #[test]
    fn a_mistyped_length_is_an_error_not_an_engine_run() {
        let mut t = Template::sized(Kind::Dipole, 7.1);
        for length in [2.0e4, 1.0e9, 1.0e12] {
            *t.lengths_mut()[0].1 = length;
            let a = t.build(Ground::default(), None);
            let issues = check(&a, &Mesh::new(&a, 7.1), 7.1);
            assert!(issues
                .iter()
                .any(|i| i.severity == Severity::Error && i.to_string().contains("too large")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::DIPOLE;

    fn dipole() -> Antenna {
        Antenna::from_toml(DIPOLE).unwrap()
    }

    fn issues(a: &Antenna, freq_mhz: f64) -> Vec<Issue> {
        check(a, &Mesh::new(a, freq_mhz), freq_mhz)
    }

    fn has(found: &[Issue], severity: Severity, text: &str) -> bool {
        found
            .iter()
            .any(|i| i.severity == severity && i.message.contains(text))
    }

    fn add_wire(a: &mut Antenna, start: [f64; 3], end: [f64; 3]) {
        let mut w = a.wires[0].clone();
        w.name = format!("w{}", a.wires.len());
        (w.start, w.end) = (start, end);
        a.wires.push(w);
    }

    #[test]
    fn a_plain_dipole_is_clean() {
        assert!(issues(&dipole(), 14.2).is_empty());
    }

    #[test]
    fn description_mistakes_are_errors() {
        let mut a = dipole();
        a.feed.wire = "nope".into();
        assert!(has(&issues(&a, 14.2), Severity::Error, "unknown wire"));
        let mut a = dipole();
        a.wires[0].diameter_mm = 0.0;
        assert!(has(&issues(&a, 14.2), Severity::Error, "diameter"));
        assert!(has(&issues(&dipole(), 0.0), Severity::Error, "frequency"));
    }

    #[test]
    fn impossible_loads_and_ground_are_errors() {
        let mut a = dipole();
        a.loads.push(crate::Load {
            wire: "flat".into(),
            at: 0.5,
            r_ohm: -50.0,
            l_uh: 0.0,
            c_pf: 0.0,
            parallel: false,
            q: None,
        });
        assert!(has(&issues(&a, 14.2), Severity::Error, "negative"));
        let mut a = dipole();
        a.ground = Ground::Real {
            permittivity: 13.0,
            conductivity_s_m: -0.005,
        };
        assert!(has(&issues(&a, 14.2), Severity::Error, "conductivity"));
    }

    #[test]
    fn an_empty_trap_is_an_error() {
        let mut a = dipole();
        a.loads.push(crate::Load {
            wire: "flat".into(),
            at: 0.25,
            r_ohm: 0.0,
            l_uh: 0.0,
            c_pf: 0.0,
            parallel: true,
            q: Some(200.0),
        });
        assert!(has(&issues(&a, 14.2), Severity::Error, "trap needs"));
    }

    #[test]
    fn coarse_and_underground_wires_are_errors() {
        let mut a = dipole();
        a.wires[0].segments = Some(3);
        assert!(has(&issues(&a, 14.2), Severity::Error, "limit 0.1"));
        let mut a = dipole();
        a.ground = Ground::Perfect {};
        a.wires[0].start[2] = -1.0;
        assert!(has(&issues(&a, 14.2), Severity::Error, "below ground"));
    }

    #[test]
    fn crossing_and_mid_wire_joins_are_errors() {
        let mut a = dipole();
        add_wire(&mut a, [-3.0, 0.0, 10.0], [3.0, 0.0, 10.0]);
        assert!(has(&issues(&a, 14.2), Severity::Error, "cross"));
        let mut a = dipole();
        add_wire(&mut a, [0.0, 1.0, 10.0], [3.0, 1.0, 10.0]);
        assert!(has(&issues(&a, 14.2), Severity::Error, "cross"));
    }

    #[test]
    fn end_to_end_joins_are_fine_unless_they_fold_back() {
        let mut a = dipole();
        add_wire(&mut a, [0.0, 5.0, 10.0], [0.0, 5.0, 7.0]);
        assert!(issues(&a, 14.2).is_empty(), "{:?}", issues(&a, 14.2));
        let mut a = dipole();
        add_wire(&mut a, [0.0, 5.0, 10.0], [0.0, 2.0, 10.0]);
        assert!(has(&issues(&a, 14.2), Severity::Error, "on top of"));
    }

    #[test]
    fn near_misses_are_warnings() {
        let mut a = dipole();
        add_wire(&mut a, [0.0, 5.005, 10.0], [0.0, 9.0, 10.0]);
        assert!(has(&issues(&a, 14.2), Severity::Warning, "nearly meet"));
    }
}

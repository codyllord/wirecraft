//! The NEC-2 input deck writer.

use crate::Error;
use model::{check, Antenna, Ground, Mesh, Severity};
use std::fmt::Write;

#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    pub start_mhz: f64,
    pub step_mhz: f64,
    pub count: u32,
}

impl Sweep {
    pub fn single(freq_mhz: f64) -> Self {
        Sweep {
            start_mhz: freq_mhz,
            step_mhz: 0.0,
            count: 1,
        }
    }

    pub fn stop_mhz(self) -> f64 {
        self.start_mhz + self.step_mhz * f64::from(self.count.saturating_sub(1))
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Request {
    /// Feed impedance and power budget only.
    Impedance,
    /// Also the far field: whole sphere in free space, upper hemisphere over ground.
    /// `step_deg` must divide 90.
    Pattern { step_deg: u32 },
}

/// Refuse anything the geometry rules call an error at either end of the sweep.
fn validate(a: &Antenna, mesh: &Mesh, sweep: Sweep, request: Request) -> Result<(), Error> {
    if sweep.count == 0 {
        return Err(Error::Model("sweep has no frequencies".into()));
    }
    if let Request::Pattern { step_deg } = request {
        if step_deg == 0 || 90 % step_deg != 0 {
            return Err(Error::Model(format!(
                "pattern step {step_deg} does not divide 90"
            )));
        }
    }
    for freq in [sweep.start_mhz, sweep.stop_mhz()] {
        let bad = check(a, mesh, freq)
            .into_iter()
            .find(|i| i.severity == Severity::Error);
        if let Some(issue) = bad {
            return Err(Error::Model(issue.message));
        }
    }
    Ok(())
}

// writeln! into a String cannot fail, hence the ignored results below

fn geometry_cards(d: &mut String, a: &Antenna, mesh: &Mesh) {
    for (i, (w, segments)) in a.wires.iter().zip(&mesh.segments).enumerate() {
        let [x1, y1, z1] = w.start;
        let [x2, y2, z2] = w.end;
        let _ = writeln!(
            d,
            "GW {} {segments} {x1:.6} {y1:.6} {z1:.6} {x2:.6} {y2:.6} {z2:.6} {:.6}",
            i + 1,
            w.radius_m()
        );
    }
    let _ = writeln!(d, "GE {}", u8::from(a.is_grounded()));
}

fn load_cards(d: &mut String, a: &Antenna, mesh: &Mesh, freq_mhz: f64) {
    if let Some(sigma) = a.wire_conductivity_s_m {
        let _ = writeln!(d, "LD 5 0 0 0 {sigma:e}");
    }
    for load in &a.loads {
        // validated: the wire exists
        if let Some(i) = a.wire_index(&load.wire) {
            let segment = mesh.segment_at(i, load.at);
            let _ = writeln!(
                d,
                "LD {} {} {segment} {segment} {:.6e} {:.6e} {:.6e}",
                u8::from(load.parallel),
                i + 1,
                load.resistance_ohm(freq_mhz),
                load.l_uh * 1e-6,
                load.c_pf * 1e-12
            );
        }
    }
}

/// Render an antenna, cut as `mesh`, as a NEC-2 deck. Wire tags are wire order from 1.
pub fn deck(a: &Antenna, mesh: &Mesh, sweep: Sweep, request: Request) -> Result<String, Error> {
    validate(a, mesh, sweep, request)?;
    // one comment line: a newline in the name must not become a card of its own
    let name = a.name.replace(['\r', '\n'], " ");
    let mut d = format!("CM {name}\nCE\n");
    geometry_cards(&mut d, a, mesh);
    // solve() gives a sweep with coil Q one deck per frequency; a hand-made deck gets the middle
    load_cards(&mut d, a, mesh, (sweep.start_mhz + sweep.stop_mhz()) / 2.0);
    match a.ground {
        Ground::Free {} => {}
        Ground::Perfect {} => d.push_str("GN 1\n"),
        Ground::Real {
            permittivity,
            conductivity_s_m,
        } => {
            let _ = writeln!(d, "GN 2 0 0 0 {permittivity} {conductivity_s_m}");
        }
    }
    let fed = a
        .wire_index(&a.feed.wire)
        .ok_or_else(|| Error::Model("feed is on an unknown wire".into()))?;
    let segment = mesh.segment_at(fed, a.feed.at);
    let _ = writeln!(d, "EX 0 {} {segment} 0 1 0", fed + 1);
    let _ = writeln!(
        d,
        "FR 0 {} 0 0 {:.6} {:.6}",
        sweep.count, sweep.start_mhz, sweep.step_mhz
    );
    match request {
        Request::Impedance => d.push_str("XQ\n"),
        Request::Pattern { step_deg } => {
            let theta_max = if a.is_grounded() { 90 } else { 180 };
            // both ends of each range are listed, or the engine's average gain comes out wrong
            let _ = writeln!(
                d,
                "RP 0 {} {} 1001 0 0 {step_deg} {step_deg}",
                theta_max / step_deg + 1,
                360 / step_deg + 1
            );
        }
    }
    d.push_str("EN\n");
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOADED: &str = r#"
        name = "loaded"
        wire_conductivity_s_m = 5.8e7
        [ground]
        type = "perfect"
        [[wire]]
        name = "flat"
        start = [0.0, -5.0, 10.0]
        end = [0.0, 5.0, 10.0]
        diameter_mm = 2.0
        [feed]
        wire = "flat"
        at = 0.5
        [[load]]
        wire = "flat"
        at = 0.25
        r_ohm = 3.0
        l_uh = 2.5
    "#;

    #[test]
    fn golden_deck() {
        let a = Antenna::from_toml(LOADED).unwrap();
        let mesh = Mesh { segments: vec![21] };
        let got = deck(
            &a,
            &mesh,
            Sweep::single(14.2),
            Request::Pattern { step_deg: 5 },
        )
        .unwrap();
        let want = "CM loaded\nCE\n\
            GW 1 21 0.000000 -5.000000 10.000000 0.000000 5.000000 10.000000 0.001000\n\
            GE 1\n\
            LD 5 0 0 0 5.8e7\n\
            LD 0 1 6 6 3.000000e0 2.500000e-6 0.000000e0\n\
            GN 1\n\
            EX 0 1 11 0 1 0\n\
            FR 0 1 0 0 14.200000 0.000000\n\
            RP 0 19 73 1001 0 0 5 5\n\
            EN\n";
        assert_eq!(got, want);
    }

    #[test]
    fn rejects_errors_and_bad_requests() {
        let a = Antenna::from_toml(LOADED).unwrap();
        let mesh = Mesh::new(&a, 14.2);
        let step = Request::Pattern { step_deg: 7 };
        assert!(deck(&a, &mesh, Sweep::single(14.2), step).is_err());
        // a mesh good at 14 MHz is far too coarse at the top of a sweep to 140 MHz
        let wide = Sweep {
            start_mhz: 14.0,
            step_mhz: 126.0,
            count: 2,
        };
        assert!(deck(&a, &mesh, wide, Request::Impedance).is_err());
    }
}

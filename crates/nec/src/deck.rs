//! Model types and the NEC-2 input deck writer.

use crate::Error;
use std::fmt::Write;

/// A straight wire. `tag` must be unique and non-zero.
#[derive(Clone, Debug)]
pub struct Wire {
    pub tag: u32,
    pub segments: u32,
    pub start_m: [f64; 3],
    pub end_m: [f64; 3],
    pub radius_m: f64,
}

#[derive(Clone, Copy, Debug)]
pub enum Ground {
    Free,
    Perfect,
    /// Sommerfeld-Norton. NEC-2 is unreliable for wires within a few hundredths of a wavelength.
    Real {
        permittivity: f64,
        conductivity_s_m: f64,
    },
}

/// Voltage source on one segment (1-based) of a tagged wire.
#[derive(Clone, Copy, Debug)]
pub struct Feed {
    pub tag: u32,
    pub segment: u32,
}

#[derive(Clone, Debug)]
pub struct Model {
    pub wires: Vec<Wire>,
    pub feed: Feed,
    pub ground: Ground,
    /// Conductivity of every wire; `None` means lossless.
    pub wire_conductivity_s_m: Option<f64>,
}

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
}

#[derive(Clone, Copy, Debug)]
pub enum Request {
    /// Feed impedance and power budget only.
    Impedance,
    /// Also the far field: whole sphere in free space, upper hemisphere over ground.
    /// `step_deg` must divide 90.
    Pattern { step_deg: u32 },
}

fn validate(model: &Model, sweep: Sweep, request: Request) -> Result<(), Error> {
    let fail = |m: String| Err(Error::Model(m));
    let grounded = !matches!(model.ground, Ground::Free);
    if model.wires.is_empty() {
        return fail("no wires".into());
    }
    for (i, w) in model.wires.iter().enumerate() {
        if w.tag == 0 || model.wires[..i].iter().any(|o| o.tag == w.tag) {
            return fail(format!("wire tag {} is zero or repeated", w.tag));
        }
        if w.segments == 0 || w.radius_m <= 0.0 || w.start_m == w.end_m {
            return fail(format!(
                "wire {}: needs segments, radius and a length",
                w.tag
            ));
        }
        let (z1, z2) = (w.start_m[2], w.end_m[2]);
        if grounded && (z1 < 0.0 || z2 < 0.0 || (z1 == 0.0 && z2 == 0.0)) {
            return fail(format!("wire {}: below or lying on the ground", w.tag));
        }
    }
    let fed = model.wires.iter().find(|w| w.tag == model.feed.tag);
    if !fed.is_some_and(|w| (1..=w.segments).contains(&model.feed.segment)) {
        return fail("feed is not on a wire segment".into());
    }
    if sweep.count == 0 || sweep.start_mhz <= 0.0 {
        return fail("sweep needs a positive frequency and count".into());
    }
    if let Request::Pattern { step_deg } = request {
        if step_deg == 0 || 90 % step_deg != 0 {
            return fail(format!("pattern step {step_deg} does not divide 90"));
        }
    }
    Ok(())
}

/// Render a model as a NEC-2 deck.
pub fn deck(model: &Model, sweep: Sweep, request: Request) -> Result<String, Error> {
    validate(model, sweep, request)?;
    let mut d = String::from("CM antenna-studio\nCE\n");
    // writeln! into a String cannot fail
    for w in &model.wires {
        let [x1, y1, z1] = w.start_m;
        let [x2, y2, z2] = w.end_m;
        let _ = writeln!(
            d,
            "GW {} {} {x1:.6} {y1:.6} {z1:.6} {x2:.6} {y2:.6} {z2:.6} {:.6}",
            w.tag, w.segments, w.radius_m
        );
    }
    let grounded = !matches!(model.ground, Ground::Free);
    let _ = writeln!(d, "GE {}", u8::from(grounded));
    if let Some(sigma) = model.wire_conductivity_s_m {
        let _ = writeln!(d, "LD 5 0 0 0 {sigma:e}");
    }
    match model.ground {
        Ground::Free => {}
        Ground::Perfect => d.push_str("GN 1\n"),
        Ground::Real {
            permittivity,
            conductivity_s_m,
        } => {
            let _ = writeln!(d, "GN 2 0 0 0 {permittivity} {conductivity_s_m}");
        }
    }
    let _ = writeln!(d, "EX 0 {} {} 0 1 0", model.feed.tag, model.feed.segment);
    let _ = writeln!(
        d,
        "FR 0 {} 0 0 {:.6} {:.6}",
        sweep.count, sweep.start_mhz, sweep.step_mhz
    );
    match request {
        Request::Impedance => d.push_str("XQ\n"),
        Request::Pattern { step_deg } => {
            let theta_max = if grounded { 90 } else { 180 };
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

    fn dipole(ground: Ground) -> Model {
        Model {
            wires: vec![Wire {
                tag: 1,
                segments: 21,
                start_m: [0.0, -5.0, 10.0],
                end_m: [0.0, 5.0, 10.0],
                radius_m: 0.001,
            }],
            feed: Feed {
                tag: 1,
                segment: 11,
            },
            ground,
            wire_conductivity_s_m: None,
        }
    }

    #[test]
    fn pattern_covers_hemisphere_over_ground_and_sphere_without() {
        let req = Request::Pattern { step_deg: 5 };
        let free = deck(&dipole(Ground::Free), Sweep::single(14.2), req).unwrap();
        let over = deck(&dipole(Ground::Perfect), Sweep::single(14.2), req).unwrap();
        assert!(free.contains("GE 0\n") && free.contains("RP 0 37 73 1001"));
        assert!(over.contains("GE 1\n") && over.contains("GN 1\n"));
        assert!(over.contains("RP 0 19 73 1001"));
    }

    #[test]
    fn rejects_bad_models() {
        let sweep = Sweep::single(14.2);
        let mut bad_feed = dipole(Ground::Free);
        bad_feed.feed.segment = 22;
        assert!(deck(&bad_feed, sweep, Request::Impedance).is_err());
        let mut buried = dipole(Ground::Perfect);
        buried.wires[0].start_m[2] = -1.0;
        assert!(deck(&buried, sweep, Request::Impedance).is_err());
        let step = Request::Pattern { step_deg: 7 };
        assert!(deck(&dipole(Ground::Free), sweep, step).is_err());
    }
}

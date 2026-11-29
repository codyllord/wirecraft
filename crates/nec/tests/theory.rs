//! Engine results against textbook values. Needs the engine: scripts/build-necpp.sh

use nec::{deck, default_engine, run, Feed, FreqResult, Ground, Model, Request, Sweep, Wire};

const FREQ_MHZ: f64 = 14.2;

fn wavelength_m() -> f64 {
    299.792458 / FREQ_MHZ
}

fn dipole(length_wl: f64, height_wl: f64, ground: Ground) -> Model {
    let half = length_wl * wavelength_m() / 2.0;
    let z = height_wl * wavelength_m();
    Model {
        wires: vec![Wire {
            tag: 1,
            segments: 21,
            start_m: [0.0, -half, z],
            end_m: [0.0, half, z],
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

fn solve(model: &Model) -> FreqResult {
    let d = deck(
        model,
        Sweep::single(FREQ_MHZ),
        Request::Pattern { step_deg: 5 },
    )
    .unwrap();
    run(&default_engine(), &d).unwrap().remove(0)
}

#[test]
fn half_wave_dipole_in_free_space() {
    let r = solve(&dipole(0.4853, 0.0, Ground::Free));
    assert!((65.0..80.0).contains(&r.feed.r_ohm), "{:?}", r.feed);
    assert!(r.feed.x_ohm.abs() < 8.0, "near resonance: {:?}", r.feed);
    let gain = r.peak().unwrap().gain_dbi;
    assert!((gain - 2.13).abs() < 0.1, "{gain}");
    // lossless antenna: all the input power must show up in the far field
    let fraction = r.far_field_fraction().unwrap();
    assert!((fraction - 1.0).abs() < 0.02, "{fraction}");
}

#[test]
fn perfect_ground_loses_nothing() {
    let r = solve(&dipole(0.4853, 0.5, Ground::Perfect));
    let fraction = r.far_field_fraction().unwrap();
    assert!((fraction - 1.0).abs() < 0.02, "{fraction}");
}

#[test]
fn real_ground_absorbs_power() {
    let ground = Ground::Real {
        permittivity: 13.0,
        conductivity_s_m: 0.005,
    };
    let r = solve(&dipole(0.4853, 0.25, ground));
    let fraction = r.far_field_fraction().unwrap();
    assert!((0.3..0.9).contains(&fraction), "{fraction}");
}

#[test]
fn crossing_wires_are_reported() {
    let mut m = dipole(0.4853, 0.0, Ground::Free);
    let mut across = m.wires[0].clone();
    across.tag = 2;
    across.start_m = [-3.0, 0.0, 0.0];
    across.end_m = [3.0, 0.0, 0.0];
    m.wires.push(across);
    let d = deck(&m, Sweep::single(FREQ_MHZ), Request::Impedance).unwrap();
    let err = run(&default_engine(), &d).unwrap_err().to_string();
    assert!(err.contains("GEOMETRY"), "{err}");
}

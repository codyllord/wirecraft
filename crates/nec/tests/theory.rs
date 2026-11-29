//! Engine results against textbook values. Needs the engine: scripts/build-necpp.sh

use model::{Antenna, Ground, Load, Mesh};
use nec::{average_gain_test, converge, default_engine, run, solve, FreqResult, Request, Sweep};

const FREQ_MHZ: f64 = 14.2;

fn dipole(length_wl: f64, height_wl: f64, ground: Ground) -> Antenna {
    let half = length_wl * model::wavelength_m(FREQ_MHZ) / 2.0;
    let z = height_wl * model::wavelength_m(FREQ_MHZ);
    let mut a = Antenna::from_toml(
        r#"
        name = "dipole"
        [[wire]]
        name = "flat"
        start = [0.0, -1.0, 0.0]
        end = [0.0, 1.0, 0.0]
        diameter_mm = 2.0
        [feed]
        wire = "flat"
        at = 0.5
        "#,
    )
    .unwrap();
    a.wires[0].start = [0.0, -half, z];
    a.wires[0].end = [0.0, half, z];
    a.ground = ground;
    a
}

fn pattern(a: &Antenna) -> FreqResult {
    let mesh = Mesh::new(a, FREQ_MHZ);
    let request = Request::Pattern { step_deg: 5 };
    solve(
        &default_engine(),
        a,
        &mesh,
        Sweep::single(FREQ_MHZ),
        request,
    )
    .unwrap()
    .remove(0)
}

#[test]
fn half_wave_dipole_in_free_space() {
    let r = pattern(&dipole(0.4853, 0.0, Ground::Free {}));
    assert!((65.0..80.0).contains(&r.feed.r_ohm), "{:?}", r.feed);
    assert!(r.feed.x_ohm.abs() < 8.0, "near resonance: {:?}", r.feed);
    let gain = r.peak().unwrap().gain_dbi;
    assert!((gain - 2.13).abs() < 0.1, "{gain}");
}

#[test]
fn average_gain_is_unity_without_losses() {
    for ground in [Ground::Free {}, Ground::Perfect {}] {
        let a = dipole(0.4853, 0.5, ground);
        let fraction = average_gain_test(&default_engine(), &a, FREQ_MHZ).unwrap();
        assert!((fraction - 1.0).abs() < 0.02, "{ground:?}: {fraction}");
    }
}

#[test]
fn a_centre_fed_dipole_converges() {
    let a = dipole(0.4853, 0.0, Ground::Free {});
    let c = converge(&default_engine(), &a, FREQ_MHZ).unwrap();
    assert!(c.impedance_ok(), "{}", c.impedance_change());
    assert!(c.pattern_ok());
}

#[test]
fn real_ground_absorbs_power() {
    let ground = Ground::Real {
        permittivity: 13.0,
        conductivity_s_m: 0.005,
    };
    let r = pattern(&dipole(0.4853, 0.25, ground));
    let fraction = r.far_field_fraction().unwrap();
    assert!((0.3..0.9).contains(&fraction), "{fraction}");
}

#[test]
fn a_lossy_coil_shows_up_in_the_power_budget() {
    let mut a = dipole(0.3, 0.0, Ground::Free {});
    let without = pattern(&a);
    a.loads.push(Load {
        wire: "flat".into(),
        at: 0.25,
        r_ohm: 10.0,
        l_uh: 4.0,
        c_pf: 0.0,
        parallel: false,
        q: None,
    });
    let with = pattern(&a);
    assert!(with.power.structure_loss_w > 0.0 && without.power.structure_loss_w == 0.0);
    assert!(
        with.feed.x_ohm > without.feed.x_ohm,
        "inductance adds reactance"
    );
}

#[test]
fn a_trap_at_resonance_all_but_cuts_off_the_wire_beyond_it() {
    // a three-quarter-wave dipole, trapped back to the length of a half wave
    let mut a = dipole(0.75, 0.0, Ground::Free {});
    let untrapped = pattern(&a).feed;
    let inner = 0.4853 / 0.75;
    for at in [0.5 - inner / 2.0, 0.5 + inner / 2.0] {
        // 4.7 uH and 26.73 pF resonate at 14.2 MHz
        a.loads.push(Load {
            wire: "flat".into(),
            at,
            r_ohm: 0.0,
            l_uh: 4.7,
            c_pf: 26.73,
            parallel: true,
            q: Some(200.0),
        });
    }
    let trapped = pattern(&a);
    assert!(
        trapped.feed.x_ohm.abs() < untrapped.x_ohm.abs() / 4.0,
        "{:?} from {untrapped:?}",
        trapped.feed
    );
    assert!(trapped.power.structure_loss_w > 0.0);
}

#[test]
fn a_sweep_with_coil_q_matches_single_frequencies() {
    let mut a = dipole(0.3, 0.0, Ground::Free {});
    a.loads.push(Load {
        wire: "flat".into(),
        at: 0.25,
        r_ohm: 0.0,
        l_uh: 4.0,
        c_pf: 0.0,
        parallel: false,
        q: Some(20.0),
    });
    let mesh = Mesh::new(&a, 28.4);
    let at = |sweep| solve(&default_engine(), &a, &mesh, sweep, Request::Impedance).unwrap();
    let swept = at(Sweep {
        start_mhz: 7.1,
        step_mhz: 21.3,
        count: 2,
    });
    for r in swept {
        let alone = at(Sweep::single(r.freq_mhz)).remove(0);
        assert!(
            (r.feed.r_ohm - alone.feed.r_ohm).abs() < 1e-6,
            "{}",
            r.freq_mhz
        );
    }
}

#[test]
fn engine_errors_are_reported() {
    // crossing wires, written by hand to get past our own validation
    let deck = "CE\nGW 1 11 -1 0 5 1 0 5 0.001\nGW 2 11 0 -1 5 0 1 5 0.001\nGE 0\n\
                EX 0 1 6 0 1 0\nFR 0 1 0 0 14 0\nXQ\nEN\n";
    let err = run(&default_engine(), deck).unwrap_err().to_string();
    assert!(err.contains("GEOMETRY"), "{err}");
}

//! Phase 0 spike: a 20 m dipole against theory, then a 40 m EFHW on several bands.
//! Run by hand: `cargo run --release --example phase0`. Prints to stdout.
//!
//! The EFHW geometry is ASSUMED, not measured. Edit the EFHW_* constants.

use nec::{
    deck, default_engine, run, Error, Feed, FreqResult, Ground, Model, Request, Sweep, Wire,
};
use std::path::Path;

const EFHW_WIRE_M: f64 = 20.3;
const EFHW_FEED_HEIGHT_M: f64 = 3.8;
const EFHW_FAR_HEIGHT_M: f64 = 2.5;
/// Stand-in for the feedline between the transformer and the choke.
const EFHW_COUNTERPOISE_M: f64 = 2.0;
const EFHW_RADIUS_M: f64 = 0.0005;
/// 50 ohm behind an ideal 49:1 transformer.
const EFHW_Z0_OHM: f64 = 2450.0;
const SEGMENT_M: f64 = 0.25;
const COPPER_S_M: f64 = 5.8e7;
const AVERAGE_GROUND: Ground = Ground::Real {
    permittivity: 13.0,
    conductivity_s_m: 0.005,
};
const BANDS_MHZ: [f64; 4] = [7.074, 14.074, 21.074, 28.074];

fn dipole(length_m: f64) -> Model {
    Model {
        wires: vec![Wire {
            tag: 1,
            segments: 21,
            start_m: [0.0, -length_m / 2.0, 0.0],
            end_m: [0.0, length_m / 2.0, 0.0],
            radius_m: 0.001,
        }],
        feed: Feed {
            tag: 1,
            segment: 11,
        },
        ground: Ground::Free,
        wire_conductivity_s_m: None,
    }
}

#[derive(Clone, Copy)]
struct Efhw {
    feed_m: f64,
    far_m: f64,
    counterpoise_m: f64,
    segment_m: f64,
}

const BASE: Efhw = Efhw {
    feed_m: EFHW_FEED_HEIGHT_M,
    far_m: EFHW_FAR_HEIGHT_M,
    counterpoise_m: EFHW_COUNTERPOISE_M,
    segment_m: SEGMENT_M,
};

/// Wire runs along +x from the feed; the counterpoise drops straight down from it.
fn efhw(e: Efhw) -> Model {
    let run_m = (EFHW_WIRE_M.powi(2) - (e.feed_m - e.far_m).powi(2)).sqrt();
    let segments = |length: f64| (length / e.segment_m).round().max(1.0) as u32;
    let feed_point = [0.0, 0.0, e.feed_m];
    Model {
        wires: vec![
            Wire {
                tag: 1,
                segments: segments(EFHW_WIRE_M),
                start_m: feed_point,
                end_m: [run_m, 0.0, e.far_m],
                radius_m: EFHW_RADIUS_M,
            },
            Wire {
                tag: 2,
                segments: segments(e.counterpoise_m),
                start_m: feed_point,
                end_m: [0.0, 0.0, e.feed_m - e.counterpoise_m],
                radius_m: EFHW_RADIUS_M,
            },
        ],
        feed: Feed { tag: 1, segment: 1 },
        ground: AVERAGE_GROUND,
        wire_conductivity_s_m: Some(COPPER_S_M),
    }
}

fn solve(engine: &Path, model: &Model, freq_mhz: f64) -> Result<FreqResult, Error> {
    let request = Request::Pattern { step_deg: 5 };
    let d = deck(model, Sweep::single(freq_mhz), request)?;
    Ok(run(engine, &d)?.remove(0))
}

/// Bisect the dipole length that has zero reactance.
fn resonant_length(engine: &Path, freq_mhz: f64) -> Result<f64, Error> {
    let wavelength = 299.792458 / freq_mhz;
    let (mut short, mut long) = (0.44 * wavelength, 0.52 * wavelength);
    for _ in 0..20 {
        let mid = (short + long) / 2.0;
        if solve(engine, &dipole(mid), freq_mhz)?.feed.x_ohm < 0.0 {
            short = mid;
        } else {
            long = mid;
        }
    }
    Ok((short + long) / 2.0)
}

fn row(label: &str, r: &FreqResult) {
    let peak = r.peak().map_or((0.0, 0.0, 0.0), |p| {
        (p.gain_dbi, 90.0 - p.theta_deg, p.phi_deg)
    });
    let wire = 100.0 * r.power.radiated_w / r.power.input_w;
    let far = 100.0 * r.far_field_fraction().unwrap_or(f64::NAN);
    println!(
        "{label:<22} {:7.3} {:7.0} {:+7.0}j {:6.2} {wire:7.1}% {far:7.1}% {:+6.1} {:4.0} {:4.0}",
        r.freq_mhz,
        r.feed.r_ohm,
        r.feed.x_ohm,
        r.feed.swr(EFHW_Z0_OHM),
        peak.0,
        peak.1,
        peak.2
    );
}

fn header() {
    println!(
        "{:<22} {:>7} {:>7} {:>8} {:>6} {:>8} {:>8} {:>6} {:>4} {:>4}",
        "case", "MHz", "R", "X", "SWR49", "wire", "farfld", "dBi", "el", "az"
    );
}

fn report(engine: &Path) -> Result<(), Error> {
    println!("engine: {}\n", engine.display());
    let freq = 14.2;
    let length = resonant_length(engine, freq)?;
    let r = solve(engine, &dipole(length), freq)?;
    println!("20 m dipole, free space, lossless, 1 mm radius");
    println!(
        "  resonant length {:.4} wl (theory ~0.48-0.49 for wire this thin)",
        length / (299.792458 / freq)
    );
    println!("  feed R {:.1} ohm (theory ~70-73)", r.feed.r_ohm);
    println!(
        "  peak gain {:.2} dBi (theory ~2.13)",
        r.peak().map_or(f64::NAN, |p| p.gain_dbi)
    );
    println!(
        "  power in far field {:.1}% (must be ~100)\n",
        100.0 * r.far_field_fraction().unwrap_or(f64::NAN)
    );

    println!("40 m EFHW, assumed geometry, average ground, copper, ideal 49:1");
    header();
    for f in BANDS_MHZ {
        row("baseline", &solve(engine, &efhw(BASE), f)?);
    }

    println!("\nsensitivity");
    header();
    let fine = Efhw {
        segment_m: SEGMENT_M / 2.0,
        ..BASE
    };
    let finest = Efhw {
        segment_m: SEGMENT_M / 4.0,
        ..BASE
    };
    let variants = [
        ("half segment length", fine),
        ("quarter segment length", finest),
        (
            "counterpoise 1 m",
            Efhw {
                counterpoise_m: 1.0,
                ..BASE
            },
        ),
        (
            "counterpoise 3 m",
            Efhw {
                counterpoise_m: 3.0,
                ..BASE
            },
        ),
        (
            "1.5 m higher",
            Efhw {
                feed_m: 5.3,
                far_m: 4.0,
                ..BASE
            },
        ),
    ];
    for f in [BANDS_MHZ[0], BANDS_MHZ[1]] {
        row("baseline", &solve(engine, &efhw(BASE), f)?);
        for (label, v) in variants {
            row(label, &solve(engine, &efhw(v), f)?);
        }
    }
    Ok(())
}

fn main() {
    let engine = std::env::args_os()
        .nth(1)
        .map_or_else(default_engine, Into::into);
    if let Err(e) = report(&engine) {
        eprintln!("phase0: {e}");
        std::process::exit(1);
    }
}

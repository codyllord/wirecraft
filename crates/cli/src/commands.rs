//! One function per subcommand.

use model::{Antenna, Mesh, Severity};
use nec::{Convergence, Request, Sweep};
use std::error::Error;
use std::io::Write;
use std::path::Path;

type Done = Result<(), Box<dyn Error>>;

/// More points than this is almost certainly a typo in the step.
const MAX_SWEEP_POINTS: f64 = 2000.0;
/// Average gain test results further than this from 1.0 are flagged.
const MAX_GAIN_TEST_ERROR: f64 = 0.05;

fn load(file: &Path) -> Result<Antenna, Box<dyn Error>> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    Antenna::from_toml(&text).map_err(|e| format!("{}: {e}", file.display()).into())
}

/// Print geometry issues to stderr; fail if any is an error.
fn report_issues(a: &Antenna, mesh: &Mesh, freq_mhz: f64) -> Done {
    let issues = model::check(a, mesh, freq_mhz);
    for issue in &issues {
        eprintln!("{freq_mhz} MHz: {issue}");
    }
    if issues.iter().any(|i| i.severity == Severity::Error) {
        return Err("model has errors".into());
    }
    Ok(())
}

pub fn check(out: &mut impl Write, engine: &Path, file: &Path, freqs: &[f64]) -> Done {
    let a = load(file)?;
    writeln!(out, "{}", a.name)?;
    let mut suspect = false;
    for &freq in freqs {
        let mesh = Mesh::new(&a, freq);
        report_issues(&a, &mesh, freq)?;
        let fraction = nec::average_gain_test(engine, &a, freq)?;
        let ok = (fraction - 1.0).abs() <= MAX_GAIN_TEST_ERROR;
        suspect |= !ok;
        writeln!(
            out,
            "{freq:8.3} MHz  segments {:?}  average gain test {fraction:.3} {}",
            mesh.segments,
            if ok { "ok" } else { "SUSPECT" }
        )?;
    }
    if suspect {
        return Err("average gain test failed".into());
    }
    Ok(())
}

fn print_result(out: &mut impl Write, a: &Antenna, c: &Convergence) -> Done {
    let r = &c.fine;
    let flag = |ok: bool| {
        if ok {
            ""
        } else {
            "  ** NOT CONVERGED, do not rely on this **"
        }
    };
    writeln!(out, "\n{:.3} MHz", r.freq_mhz)?;
    writeln!(
        out,
        "  feed impedance  {:.1} {:+.1}j ohm{}",
        r.feed.r_ohm,
        r.feed.x_ohm,
        flag(c.impedance_ok())
    )?;
    writeln!(
        out,
        "  SWR             {:.2} at {:.0} ohm{}",
        r.feed.swr(a.feed.reference_ohm()),
        a.feed.reference_ohm(),
        flag(c.impedance_ok())
    )?;
    let input = r.power.input_w;
    let far = r
        .far_field_fraction()
        .ok_or("no average gain in the engine listing")?;
    let conductors = r.power.structure_loss_w / input;
    writeln!(
        out,
        "  wire and loads  {:5.1}% lost{}",
        100.0 * conductors,
        flag(c.pattern_ok())
    )?;
    if a.is_grounded() {
        // whatever was radiated but did not reach the sky went into the ground
        let ground = (r.power.radiated_w / input - far).max(0.0);
        writeln!(
            out,
            "  ground          {:5.1}% lost{}",
            100.0 * ground,
            flag(c.pattern_ok())
        )?;
    }
    writeln!(
        out,
        "  far field       {:5.1}% of input{}",
        100.0 * far,
        flag(c.pattern_ok())
    )?;
    if let Some(p) = r.peak() {
        writeln!(
            out,
            "  peak gain       {:+.2} dBi at elevation {:.0}, azimuth {:.0} deg{}",
            p.gain_dbi,
            90.0 - p.theta_deg,
            p.phi_deg % 360.0,
            flag(c.pattern_ok())
        )?;
    }
    writeln!(
        out,
        "  mesh change     impedance {:.1}%, gain {:.2} dB, efficiency {:.1} points",
        100.0 * c.impedance_change(),
        c.gain_change_db(),
        100.0 * c.efficiency_change()
    )?;
    Ok(())
}

pub fn run(out: &mut impl Write, engine: &Path, file: &Path, freqs: &[f64]) -> Done {
    let a = load(file)?;
    writeln!(out, "{}", a.name)?;
    for &freq in freqs {
        report_issues(&a, &Mesh::new(&a, freq), freq)?;
        print_result(out, &a, &nec::converge(engine, &a, freq)?)?;
    }
    Ok(())
}

pub fn sweep_of((start, stop, step): (f64, f64, f64)) -> Result<Sweep, String> {
    if !(start > 0.0 && stop >= start && step > 0.0) {
        return Err("need 0 < start <= stop and step > 0".into());
    }
    // the small nudge keeps the stop frequency despite rounding
    let points = ((stop - start) / step + 1e-6).floor() + 1.0;
    if points > MAX_SWEEP_POINTS {
        return Err(format!("{points} points is more than {MAX_SWEEP_POINTS}"));
    }
    Ok(Sweep {
        start_mhz: start,
        step_mhz: step,
        count: points as u32,
    })
}

pub fn sweep(out: &mut impl Write, engine: &Path, file: &Path, sweep: Sweep, csv: bool) -> Done {
    let a = load(file)?;
    // one mesh for the whole range, fine enough for the top of it
    let mesh = Mesh::new(&a, sweep.stop_mhz());
    for freq in [sweep.start_mhz, sweep.stop_mhz()] {
        report_issues(&a, &mesh, freq)?;
    }
    let results = nec::solve(engine, &a, &mesh, sweep, Request::Impedance)?;
    if csv {
        writeln!(out, "freq_mhz,r_ohm,x_ohm,swr")?;
    } else {
        writeln!(out, "{:>9} {:>9} {:>9} {:>7}", "MHz", "R", "X", "SWR")?;
    }
    for r in results {
        let (z, swr) = (r.feed, r.feed.swr(a.feed.reference_ohm()));
        if csv {
            writeln!(
                out,
                "{:.4},{:.2},{:.2},{swr:.3}",
                r.freq_mhz, z.r_ohm, z.x_ohm
            )?;
        } else {
            writeln!(
                out,
                "{:9.4} {:9.1} {:+9.1} {swr:7.2}",
                r.freq_mhz, z.r_ohm, z.x_ohm
            )?;
        }
    }
    eprintln!("note: sweeps are not convergence checked; use `run` at the frequencies that matter");
    Ok(())
}

pub fn deck(out: &mut impl Write, file: &Path, freq_mhz: f64) -> Done {
    let a = load(file)?;
    let mesh = Mesh::new(&a, freq_mhz);
    report_issues(&a, &mesh, freq_mhz)?;
    let request = Request::Pattern { step_deg: 5 };
    write!(
        out,
        "{}",
        nec::deck(&a, &mesh, Sweep::single(freq_mhz), request)?
    )?;
    Ok(())
}

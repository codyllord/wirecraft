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
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let is_deck = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nec"));
    // decks from old tools may carry Latin-1 comments; project files must be UTF-8
    let text = if is_deck {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        String::from_utf8(bytes).map_err(|e| format!("{}: {e}", file.display()))?
    };
    let antenna = if is_deck {
        let got = nec::import(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        for warning in &got.warnings {
            eprintln!("{}: {warning}", file.display());
        }
        got.antenna
    } else {
        Antenna::from_toml(&text).map_err(|e| format!("{}: {e}", file.display()))?
    };
    rf::check_station(&antenna).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(antenna)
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
    let losses = r.losses().ok_or("no average gain in the engine listing")?;
    writeln!(
        out,
        "  wire and loads  {:5.1}% lost{}",
        100.0 * losses.conductors,
        flag(c.pattern_ok())
    )?;
    if a.is_grounded() {
        writeln!(
            out,
            "  ground          {:5.1}% lost{}",
            100.0 * losses.ground,
            flag(c.pattern_ok())
        )?;
    }
    writeln!(
        out,
        "  far field       {:5.1}% of input{}",
        100.0 * losses.far_field,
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

fn print_budget(out: &mut impl Write, a: &Antenna, c: &Convergence, power_w: f64) -> Done {
    let r = &c.fine;
    let losses = r.losses().ok_or("no average gain in the engine listing")?;
    let simulated = rf::Complex64::new(r.feed.r_ohm, r.feed.x_ohm);
    let shares = rf::Shares {
        conductors: losses.conductors,
        ground: losses.ground,
        far_field: losses.far_field,
    };
    let p = rf::predict(a, r.freq_mhz, simulated, shares, power_w)?;
    let b = &p.budget;
    // coax loss depends on the impedance at its far end
    let shaky = a.feedline.is_some() && !p.used_measurement && !c.impedance_ok();
    let flag = match (c.pattern_ok(), shaky) {
        (false, _) => "  ** pattern NOT CONVERGED **",
        (true, true) => "  ** rests on an unconverged impedance **",
        (true, false) => "",
    };
    writeln!(out, "  power budget for {power_w} W{flag}")?;
    for stage in &b.losses {
        writeln!(out, "    {:<15} {:7.2} W lost", stage.name, stage.watts)?;
    }
    writeln!(out, "    {:<15} {:7.2} W", "far field", b.far_field_w)?;
    if a.feedline.is_some() {
        writeln!(
            out,
            "  at the radio    {:.1} {:+.1}j ohm, SWR {:.2}{flag}",
            b.at_radio.re, b.at_radio.im, b.swr_at_radio
        )?;
    }
    if let Some(network) = &b.network {
        let parts: Vec<String> = network.elements.iter().map(describe_element).collect();
        let settings = if parts.is_empty() {
            "no components needed".into()
        } else {
            format!("{} (load side first)", parts.join(", "))
        };
        let left = rf::swr(network.input, 50.0);
        writeln!(out, "  tuner           {settings}; SWR after it {left:.2}")?;
    }
    for note in &p.notes {
        writeln!(out, "  note: {note}")?;
    }
    Ok(())
}

fn describe_element(e: &rf::Element) -> String {
    let place = if e.series { "series" } else { "shunt" };
    match e.part {
        rf::Part::InductorUh(v) => format!("{place} {v:.2} uH"),
        rf::Part::CapacitorPf(v) => format!("{place} {v:.0} pF"),
    }
}

pub fn run(out: &mut impl Write, engine: &Path, file: &Path, freqs: &[f64], power_w: f64) -> Done {
    let a = load(file)?;
    writeln!(out, "{}", a.name)?;
    let mut budget_failed = false;
    for &freq in freqs {
        report_issues(&a, &Mesh::new(&a, freq), freq)?;
        let convergence = nec::converge(engine, &a, freq)?;
        print_result(out, &a, &convergence)?;
        // one frequency without a budget should not cost the others their results
        if let Err(e) = print_budget(out, &a, &convergence, power_w) {
            if e.is::<std::io::Error>() {
                return Err(e);
            }
            eprintln!("{freq} MHz: no power budget: {e}");
            budget_failed = true;
        }
    }
    if budget_failed {
        return Err("some power budgets could not be worked out".into());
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

pub fn vna(
    out: &mut impl Write,
    engine: &Path,
    sweep_file: &Path,
    project: Option<&Path>,
    at: model::MeasuredAt,
) -> Done {
    use rf::vna::{self, REFERENCE_OHM};
    let text = std::fs::read_to_string(sweep_file)
        .map_err(|e| format!("{}: {e}", sweep_file.display()))?;
    let m =
        vna::Sweep::from_touchstone(&text).map_err(|e| format!("{}: {e}", sweep_file.display()))?;
    let (lo, hi) = m.range_mhz();
    let (f, s) = m.lowest_swr(REFERENCE_OHM);
    let z = m.at(f).unwrap_or_default();
    writeln!(
        out,
        "measured: {} points, {lo:.4}-{hi:.4} MHz; lowest SWR {s:.2} at {f:.4} MHz \
         ({:.1} {:+.1}j ohm)",
        m.points.len(),
        z.re,
        z.im
    )?;
    let Some(file) = project else {
        return Ok(());
    };
    let a = load(file)?;
    let points = vna::simulation_points(&m, vna::MAX_SIMULATED);
    let (start_mhz, step_mhz, count) = points;
    let sweep = Sweep {
        start_mhz,
        step_mhz,
        count,
    };
    let mesh = Mesh::new(&a, sweep.stop_mhz());
    for freq in [sweep.start_mhz, sweep.stop_mhz()] {
        report_issues(&a, &mesh, freq)?;
    }
    let (coarse, fine) = nec::impedance_two_meshes(engine, &a, sweep)?;
    let z = |r: &[nec::FreqResult]| -> Vec<rf::Complex64> {
        r.iter()
            .map(|r| rf::Complex64::new(r.feed.r_ohm, r.feed.x_ohm))
            .collect()
    };
    let freqs = vna::frequencies(points);
    let c = vna::compare(&a, &m, at, &freqs, &z(&coarse), &z(&fine))?;
    let plane = match at {
        model::MeasuredAt::Antenna => "at the antenna (50 ohm side of any transformer)",
        model::MeasuredAt::Radio => "at the radio end of the coax",
    };
    writeln!(out, "compared {plane}, SWR against {REFERENCE_OHM} ohm")?;
    writeln!(
        out,
        "{:>9} {:>17} {:>6} {:>17} {:>6} {:>5}",
        "MHz", "measured ohm", "SWR", "simulated ohm", "SWR", "mesh"
    )?;
    for r in &c.rows {
        writeln!(
            out,
            "{:9.4} {:8.1} {:+7.1}j {:6.2} {:8.1} {:+7.1}j {:6.2} {:>5}",
            r.freq_mhz,
            r.measured.re,
            r.measured.im,
            rf::swr(r.measured, REFERENCE_OHM),
            r.simulated.re,
            r.simulated.im,
            rf::swr(r.simulated, REFERENCE_OHM),
            if r.converged(nec::MAX_IMPEDANCE_CHANGE) {
                "ok"
            } else {
                "MOVES"
            }
        )?;
    }
    writeln!(
        out,
        "lowest SWR: measured {:.2} at {:.4} MHz, simulated {:.2} at {:.4} MHz \
         (coarser mesh {:.4} MHz); shift {:+.2}% (simulated points {:.4} MHz apart)",
        c.measured_lowest.1,
        c.measured_lowest.0,
        c.simulated_lowest.1,
        c.simulated_lowest.0,
        c.coarse_lowest.0,
        c.shift_pct(),
        c.step_mhz
    )?;
    let share = c.converged_share(nec::MAX_IMPEDANCE_CHANGE);
    if share < 1.0 {
        writeln!(
            out,
            "note: at {:.0}% of these frequencies the simulated impedance moved more than 5% \
             between meshes (MOVES): end-fed wires are the known case",
            100.0 * (1.0 - share)
        )?;
    }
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

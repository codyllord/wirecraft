//! Runs that answer "what does it do" and "can that answer be trusted".

use crate::run::run_points;
use crate::{deck, Error, FreqResult, Request, Sweep};
use model::{Antenna, Ground, Mesh};
use std::path::Path;

/// Far-field sampling used for pattern runs.
const STEP_DEG: u32 = 5;
/// Changes beyond these, when the mesh is made twice as fine, mean "not converged".
pub const MAX_IMPEDANCE_CHANGE: f64 = 0.05;
pub const MAX_GAIN_CHANGE_DB: f64 = 0.2;
const MAX_EFFICIENCY_CHANGE: f64 = 0.02;

/// Deck, run and parse in one step.
pub fn solve(
    engine: &Path,
    a: &Antenna,
    mesh: &Mesh,
    sweep: Sweep,
    request: Request,
) -> Result<Vec<FreqResult>, Error> {
    // a coil's Q gives a resistance that changes with frequency, but a deck holds one value:
    // such antennas are solved a frequency at a time
    if sweep.count > 1 && a.loads.iter().any(|l| l.q.is_some()) {
        let mut results = Vec::new();
        for i in 0..sweep.count {
            let at = sweep.start_mhz + sweep.step_mhz * f64::from(i);
            results.extend(solve(engine, a, mesh, Sweep::single(at), request)?);
        }
        return Ok(results);
    }
    let results = run_points(engine, &deck(a, mesh, sweep, request)?, sweep.count)?;
    // an engine that dies part way leaves a listing that parses, just shorter
    if results.len() != sweep.count as usize {
        return Err(Error::Engine(format!(
            "{} of {} frequencies came back",
            results.len(),
            sweep.count
        )));
    }
    Ok(results)
}

fn pattern_at(engine: &Path, a: &Antenna, mesh: &Mesh, freq_mhz: f64) -> Result<FreqResult, Error> {
    let request = Request::Pattern { step_deg: STEP_DEG };
    let mut results = solve(engine, a, mesh, Sweep::single(freq_mhz), request)?;
    // parse() never returns an empty list
    Ok(results.remove(0))
}

/// The same antenna solved on the normal mesh and on a finer one.
#[derive(Debug)]
pub struct Convergence {
    pub coarse: FreqResult,
    /// The better estimate of the two.
    pub fine: FreqResult,
}

impl Convergence {
    /// |change in feed impedance| relative to its size.
    pub fn impedance_change(&self) -> f64 {
        let (a, b) = (self.coarse.feed, self.fine.feed);
        (b.r_ohm - a.r_ohm).hypot(b.x_ohm - a.x_ohm) / b.r_ohm.hypot(b.x_ohm)
    }

    pub fn gain_change_db(&self) -> f64 {
        let gain = |r: &FreqResult| r.peak().map_or(f64::NAN, |p| p.gain_dbi);
        (gain(&self.fine) - gain(&self.coarse)).abs()
    }

    pub fn efficiency_change(&self) -> f64 {
        let eff = |r: &FreqResult| r.far_field_fraction().unwrap_or(f64::NAN);
        (eff(&self.fine) - eff(&self.coarse)).abs()
    }

    // a NaN change compares false, so a missing pattern counts as not converged
    pub fn impedance_ok(&self) -> bool {
        self.impedance_change() <= MAX_IMPEDANCE_CHANGE
    }

    pub fn pattern_ok(&self) -> bool {
        self.gain_change_db() <= MAX_GAIN_CHANGE_DB
            && self.efficiency_change() <= MAX_EFFICIENCY_CHANGE
    }
}

pub fn converge(engine: &Path, a: &Antenna, freq_mhz: f64) -> Result<Convergence, Error> {
    let mesh = Mesh::new(a, freq_mhz);
    Ok(Convergence {
        coarse: pattern_at(engine, a, &mesh, freq_mhz)?,
        fine: pattern_at(engine, a, &mesh.refined(), freq_mhz).map_err(|e| match e {
            Error::Model(m) => Error::Model(format!("cannot check convergence, finer mesh: {m}")),
            other => other,
        })?,
    })
}

/// Feed impedance across a sweep on the usual mesh and on one twice as fine, as (coarse,
/// fine): the same check `converge` makes, for impedance only. One mesh serves the whole
/// range, sized for its top.
pub fn impedance_two_meshes(
    engine: &Path,
    a: &Antenna,
    sweep: Sweep,
) -> Result<(Vec<FreqResult>, Vec<FreqResult>), Error> {
    let mesh = Mesh::new(a, sweep.stop_mhz());
    let coarse = solve(engine, a, &mesh, sweep, Request::Impedance)?;
    let fine = solve(engine, a, &mesh.refined(), sweep, Request::Impedance)?;
    Ok((coarse, fine))
}

/// NEC's average gain test: with every loss removed, all input power must reach the far field.
/// Returns that fraction; far from 1.0 means the geometry or mesh is upsetting the solver.
pub fn average_gain_test(engine: &Path, a: &Antenna, freq_mhz: f64) -> Result<f64, Error> {
    let mut lossless = a.clone();
    lossless.wire_conductivity_s_m = None;
    // zero is "absent" to the solver, which in a trap means no loss path at all
    lossless
        .loads
        .iter_mut()
        .for_each(|l| (l.r_ohm, l.q) = (0.0, None));
    if lossless.is_grounded() {
        lossless.ground = Ground::Perfect {};
    }
    let mesh = Mesh::new(&lossless, freq_mhz);
    pattern_at(engine, &lossless, &mesh, freq_mhz)?
        .far_field_fraction()
        .ok_or_else(|| Error::Parse("no average gain in listing".into()))
}

//! Planned jobs: work too slow to run on a whim. `plan` measures one solve on the design,
//! estimates the job from it and decides whether the user must agree first; `sweep` and
//! `optimise` do the work. No MCP in here; the job store and tokens are in `server`.

use crate::design::{self, check_freq, round, Design};
use crate::explore::{self, SiteSpec};
use model::{Mesh, Severity, Template};
use nec::{Request, Sweep};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Jobs estimated to take longer than this need the user's yes (decided 2026-12-02).
pub const CONFIRM_SECONDS: f64 = 5.0;
pub const MAX_SWEEP_POINTS: u32 = 201;
/// SWR at or under this counts as usable bandwidth.
const USABLE_SWR: f64 = 2.0;

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Feed impedance and SWR across a frequency range, on two meshes.
    Sweep,
    /// Search template dimensions for the goals at one frequency.
    Optimise,
    /// Solve every combination of given dimension values (and both feed ends between two
    /// supports) and rank them.
    Explore,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    /// Feed reactance to zero.
    Resonance,
    /// SWR at the feed's reference impedance (through any transformer) to 1.
    Swr,
    /// Gain towards azimuth 0 at the main lobe's takeoff angle.
    Gain,
    /// Gain towards azimuth 0 over azimuth 180 (beams).
    FrontToBack,
    /// Mean gain across the elevations in takeoff_deg (e.g. 10-20 for DX, 60-90 for NVIS),
    /// towards the starting design's strongest direction. Mostly a matter of height: put
    /// the height key in vary.
    Takeoff,
}

impl Goal {
    fn needs_impedance(self) -> bool {
        matches!(self, Goal::Resonance | Goal::Swr)
    }
}

/// A job exactly as the user agreed to it. Nothing here can change between plan and run.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct JobSpec {
    pub kind: JobKind,
    pub design_id: String,
    /// Sweep: first frequency, MHz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_mhz: Option<f64>,
    /// Sweep: last frequency, MHz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_mhz: Option<f64>,
    /// Sweep: step, MHz; must divide the range into at most 200 steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_mhz: Option<f64>,
    /// Optimise: the frequency to optimise at, MHz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freq_mhz: Option<f64>,
    /// Optimise: dimension keys (lengths, from describe_template) that may change, each by
    /// up to 25%. Default: the ones that tune (not mounting heights).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vary: Vec<String>,
    /// Optimise: one or more goals; they are added with fixed weights. SWR may never rise
    /// past 3 (or past its start, if worse).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub goals: Vec<Goal>,
    /// Optimise with the takeoff goal, or explore to rank by it: [low, high] degrees above
    /// the horizon, holding at least one multiple of 5. Explore without it ranks by the
    /// share of power reaching the far field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeoff_deg: Option<[f64; 2]>,
    /// Explore: frequencies to judge each variant at, MHz, at most 8.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub freqs_mhz: Vec<f64>,
    /// Explore: values to try per dimension key, e.g. {"counterpoise_m": [1, 2, 4]}. Every
    /// combination is solved, at most 64. Other dimensions stay as in the design.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub grid: BTreeMap<String, Vec<f64>>,
    /// Explore: hang each variant between these supports, which sets its heights.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<SiteSpec>,
}

impl JobSpec {
    /// The takeoff band, checked, when the takeoff goal is chosen.
    fn takeoff(&self) -> Result<Option<opt::Takeoff>, String> {
        let wanted = self.goals.contains(&Goal::Takeoff);
        match (wanted, self.takeoff_deg) {
            (true, Some([low, high])) => opt::Takeoff::new(low, high).map(Some),
            (true, None) => Err("the takeoff goal needs takeoff_deg: [low, high]".into()),
            (false, Some(_)) => Err("takeoff_deg is only for the takeoff goal".into()),
            (false, None) => Ok(None),
        }
    }
}

#[derive(Serialize, JsonSchema, Clone, Debug)]
pub struct Plan {
    pub kind: JobKind,
    /// What the job does, in a sentence to show the user.
    pub summary: String,
    /// What changes between engine runs.
    pub varies: String,
    #[schemars(schema_with = "design::count_schema")]
    pub engine_runs_max: u32,
    /// From a solve timed on this design just now, so it follows the mesh and the machine.
    pub est_seconds_max: f64,
    pub needs_confirm: bool,
    /// What the plan found that the user should know first.
    pub notes: Vec<String>,
}

fn sweep_points(spec: &JobSpec) -> Result<(Sweep, u32), String> {
    let (Some(start), Some(stop), Some(step)) = (spec.start_mhz, spec.stop_mhz, spec.step_mhz)
    else {
        return Err("a sweep needs start_mhz, stop_mhz and step_mhz".into());
    };
    check_freq(start)?;
    check_freq(stop)?;
    if !(step.is_finite() && step > 0.0 && stop > start) {
        return Err("a sweep needs stop_mhz above start_mhz and a positive step_mhz".into());
    }
    let span = (stop - start) / step;
    let count = span.round() + 1.0;
    if count > f64::from(MAX_SWEEP_POINTS) {
        return Err(format!(
            "{count} points; at most {MAX_SWEEP_POINTS}: widen the step or narrow the range"
        ));
    }
    if (span - span.round()).abs() > 1e-6 {
        return Err("the step must divide the range into whole steps".into());
    }
    let count = count as u32;
    Ok((
        Sweep {
            start_mhz: start,
            step_mhz: step,
            count,
        },
        count,
    ))
}

/// Indices into the template's lengths for these dimension keys; the template's own
/// tuning lengths when none are given.
fn variables(t: &Template, vary: &[String]) -> Result<Vec<usize>, String> {
    let mut t = t.clone();
    let keys: Vec<String> = t
        .lengths_mut()
        .into_iter()
        .map(|(label, _)| design::key(label, "m"))
        .collect();
    if vary.is_empty() {
        return Ok(t.tuning_lengths().to_vec());
    }
    let mut out = Vec::new();
    for v in vary {
        let i = keys.iter().position(|k| k == v).ok_or_else(|| {
            format!(
                "{v:?} cannot be varied; lengths of this template: {}",
                keys.join(", ")
            )
        })?;
        if !out.contains(&i) {
            out.push(i);
        }
    }
    Ok(out)
}

pub fn template_of(d: &Design) -> Result<&Template, String> {
    d.template.as_ref().ok_or_else(|| {
        "only designs from build_design can be optimised or explored (a loaded file has wires, not \
         template dimensions)"
            .into()
    })
}

/// Check a job and estimate it. Costs one or two solves, to time the engine on this design.
pub fn plan(engine: &Path, d: &Design, spec: &JobSpec) -> Result<Plan, String> {
    let a = &d.antenna;
    match spec.kind {
        JobKind::Explore => explore::plan(engine, d, spec),
        JobKind::Sweep => {
            let (sweep, count) = sweep_points(spec)?;
            let stop = sweep.stop_mhz();
            let mesh = sweep_mesh(a, sweep)?;
            let started = Instant::now();
            nec::solve(
                engine,
                a,
                &mesh.refined(),
                Sweep::single(stop),
                Request::Impedance,
            )
            .map_err(|e| e.to_string())?;
            // coarse and fine mesh each solve every point; the coarse is cheaper, so this is
            // an upper bound
            let per_point = started.elapsed().as_secs_f64();
            let est = 2.0 * per_point * f64::from(count);
            Ok(Plan {
                kind: spec.kind,
                summary: format!(
                    "SWR sweep of {} from {} to {} MHz in {} MHz steps ({count} points), \
                     each solved on two meshes to flag points that do not converge",
                    spec.design_id, sweep.start_mhz, stop, sweep.step_mhz
                ),
                varies: "frequency".into(),
                engine_runs_max: 2 * count,
                est_seconds_max: round(est, 1),
                needs_confirm: est > CONFIRM_SECONDS,
                notes: Vec::new(),
            })
        }
        JobKind::Optimise => {
            let freq = spec.freq_mhz.ok_or("optimise needs freq_mhz")?;
            check_freq(freq)?;
            let t = template_of(d)?;
            let vars = variables(t, &spec.vary)?;
            if spec.goals.is_empty() {
                return Err("choose at least one goal".into());
            }
            let takeoff = spec.takeoff()?;
            design::geometry(a, freq)?;
            let started = Instant::now();
            let c = nec::converge(engine, a, freq).map_err(|e| e.to_string())?;
            // a trial solves the finer mesh, which costs most of a two-mesh check (MoM goes
            // as N^3): the whole check is the safe figure for an upper bound
            let per_trial = started.elapsed().as_secs_f64();
            let mut notes = Vec::new();
            if !c.impedance_ok() {
                if let Some(g) = spec.goals.iter().find(|g| g.needs_impedance()) {
                    return Err(format!(
                        "refused: goal {g:?} needs the feed impedance, which does not \
                         converge on this design ({:.0}% change between meshes; end-fed \
                         wires are the known case). Gain and front-to-back goals still work.",
                        100.0 * c.impedance_change()
                    ));
                }
                notes.push(format!(
                    "feed impedance does not converge here ({:.0}%), so the SWR guard \
                     (SWR may not rise past 3 or its starting value) rests on unreliable SWR",
                    100.0 * c.impedance_change()
                ));
            }
            if !c.pattern_ok() {
                notes.push("the pattern does not converge at the start either".into());
            }
            let mut tt = t.clone();
            let labels: Vec<String> = vars
                .iter()
                .map(|&i| design::key(tt.lengths_mut()[i].0, "m"))
                .collect();
            // the search's starting and final solves, then the result's two-mesh check
            if takeoff.is_some() && !labels.iter().any(|l| l.contains("height")) {
                notes.push(
                    "no height is being varied: the takeoff angle depends mostly on height \
                     above ground, so this goal can do little (add the height key to vary)"
                        .into(),
                );
            }
            let runs = opt::MAX_TRIALS as u32 + 4;
            let est = per_trial * f64::from(runs);
            Ok(Plan {
                kind: spec.kind,
                summary: format!(
                    "optimise {} at {freq} MHz for {}, changing {} by up to 25% each \
                     (Nelder-Mead search, one engine run per trial)",
                    spec.design_id,
                    goal_list(&spec.goals, takeoff),
                    labels.join(", ")
                ),
                varies: labels.join(", "),
                engine_runs_max: runs,
                est_seconds_max: round(est, 1),
                needs_confirm: est > CONFIRM_SECONDS,
                notes,
            })
        }
    }
}

fn goal_list(goals: &[Goal], takeoff: Option<opt::Takeoff>) -> String {
    let names: Vec<String> = goals
        .iter()
        .map(|g| match g {
            Goal::Resonance => "resonance".into(),
            Goal::Swr => "lowest SWR".into(),
            Goal::Gain => "gain towards azimuth 0".into(),
            Goal::FrontToBack => "front-to-back".into(),
            Goal::Takeoff => takeoff.map_or("takeoff".into(), |t| {
                format!("gain at {}-{} degrees elevation", t.low_deg, t.high_deg)
            }),
        })
        .collect();
    names.join(" + ")
}

/// One mesh for the whole sweep, fine enough for its top frequency.
pub(crate) fn sweep_mesh(a: &model::Antenna, sweep: Sweep) -> Result<Mesh, String> {
    let mesh = Mesh::new(a, sweep.stop_mhz());
    for f in [sweep.start_mhz, sweep.stop_mhz()] {
        let errors: Vec<String> = model::check(a, &mesh, f)
            .into_iter()
            .filter(|i| i.severity == Severity::Error)
            .map(|i| i.to_string())
            .collect();
        if !errors.is_empty() {
            return Err(format!("{f} MHz: {}", errors.join("; ")));
        }
    }
    Ok(mesh)
}

// ---------------------------------------------------------------- sweep

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct SweepPoint {
    pub freq_mhz: f64,
    pub r_ohm: f64,
    pub x_ohm: f64,
    /// At the feed's reference impedance (50 ohm times any transformer ratio).
    pub swr_at_feed: f64,
    /// At the radio end of the coax, before any tuner. Absent without a feedline.
    pub swr_at_radio: Option<f64>,
    /// Impedance moved under 5% when the mesh was made twice as fine.
    pub reliable: bool,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Band {
    pub from_mhz: f64,
    pub to_mhz: f64,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct SweepOut {
    pub design_id: String,
    pub points: Vec<SweepPoint>,
    /// Lowest SWR among reliable points, at the radio if there is a feedline, else at the
    /// feed. None if no point is reliable.
    pub lowest_swr: Option<SweepPoint>,
    /// Runs of reliable points with SWR at most 2 (where judged as for lowest_swr).
    /// An unreliable point ends a run.
    pub swr_under_2: Vec<Band>,
    #[schemars(schema_with = "design::count_schema")]
    pub unreliable_points: u32,
    pub reference_ohm: f64,
    pub source: String,
}

pub fn sweep(engine: &Path, id: &str, d: &Design, spec: &JobSpec) -> Result<SweepOut, String> {
    let a = &d.antenna;
    let (sweep, _) = sweep_points(spec)?;
    let mesh = sweep_mesh(a, sweep)?;
    let solve =
        |m: &Mesh| nec::solve(engine, a, m, sweep, Request::Impedance).map_err(|e| e.to_string());
    let coarse = solve(&mesh)?;
    let fine = solve(&mesh.refined())?;
    let reference = a.feed.reference_ohm();
    let points: Vec<SweepPoint> = coarse
        .iter()
        .zip(&fine)
        .map(|(c, f)| {
            let (zc, zf) = (c.feed, f.feed);
            let change =
                (zf.r_ohm - zc.r_ohm).hypot(zf.x_ohm - zc.x_ohm) / zf.r_ohm.hypot(zf.x_ohm);
            let z = rf::Complex64::new(zf.r_ohm, zf.x_ohm);
            SweepPoint {
                freq_mhz: round(f.freq_mhz, 6),
                r_ohm: round(zf.r_ohm, 1),
                x_ohm: round(zf.x_ohm, 1),
                swr_at_feed: round(zf.swr(reference), 2),
                swr_at_radio: rf::impedance_at_radio(a, f.freq_mhz, z)
                    .map(|zr| round(rf::swr(zr, 50.0), 2)),
                // NaN (no impedance) compares false: unreliable
                reliable: change <= nec::MAX_IMPEDANCE_CHANGE,
            }
        })
        .collect();
    let judged = |p: &SweepPoint| p.swr_at_radio.unwrap_or(p.swr_at_feed);
    let lowest_swr = points
        .iter()
        .filter(|p| p.reliable)
        .min_by(|p, q| judged(p).total_cmp(&judged(q)))
        .cloned();
    let mut bands: Vec<Band> = Vec::new();
    let mut open: Option<Band> = None;
    for p in &points {
        if p.reliable && judged(p) <= USABLE_SWR {
            match &mut open {
                Some(b) => b.to_mhz = p.freq_mhz,
                None => {
                    open = Some(Band {
                        from_mhz: p.freq_mhz,
                        to_mhz: p.freq_mhz,
                    })
                }
            }
        } else if let Some(b) = open.take() {
            bands.push(b);
        }
    }
    bands.extend(open);
    Ok(SweepOut {
        design_id: id.into(),
        unreliable_points: points.iter().filter(|p| !p.reliable).count() as u32,
        points,
        lowest_swr,
        swr_under_2: bands,
        reference_ohm: reference,
        source: design::engine_name(engine),
    })
}

// ---------------------------------------------------------------- optimise

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Metrics {
    pub r_ohm: f64,
    pub x_ohm: f64,
    pub swr: f64,
    pub gain_dbi: f64,
    pub front_to_back_db: f64,
    /// Mean gain across the takeoff band, with the takeoff goal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeoff_dbi: Option<f64>,
}

fn metrics(m: &opt::Metrics) -> Metrics {
    Metrics {
        r_ohm: round(m.r_ohm, 1),
        x_ohm: round(m.x_ohm, 1),
        swr: round(m.swr, 2),
        gain_dbi: round(m.gain_dbi, 2),
        front_to_back_db: round(m.front_to_back_db, 2),
        takeoff_dbi: m.takeoff_dbi.map(|g| round(g, 2)),
    }
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Change {
    pub key: String,
    pub from_m: f64,
    pub to_m: f64,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct OptimiseOut {
    pub design_id: String,
    /// The improved design, stored beside the original. None if nothing improved.
    pub new_design_id: Option<String>,
    pub freq_mhz: f64,
    pub goals: Vec<Goal>,
    pub changes: Vec<Change>,
    /// On the finer mesh, as during the search.
    pub before: Metrics,
    pub after: Metrics,
    /// Where gain and front-to-back were judged, degrees above the horizon.
    pub judged_at_elevation_deg: f64,
    /// Where the takeoff band was judged: the starting design's strongest azimuth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeoff_azimuth_deg: Option<f64>,
    #[schemars(schema_with = "design::count_schema")]
    pub trials: u32,
    /// False if stopped or out of trials before the search settled.
    pub settled: bool,
    /// The improved design's two-mesh check: false means do not quote that figure.
    pub impedance_reliable: bool,
    pub pattern_reliable: bool,
    /// What to tell the user about the result, e.g. a dimension stopped at its limit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advice: Vec<String>,
    pub source: String,
}

/// What the search produced: the report and, when it moved, the design to keep.
pub struct Optimised {
    pub out: OptimiseOut,
    pub design: Design,
}

/// Run the search. `progress(trials, best_cost)`; `cancel` stops it after the current trial.
pub fn optimise(
    engine: &Path,
    id: &str,
    d: &Design,
    spec: &JobSpec,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, f64),
) -> Result<Optimised, String> {
    let freq = spec.freq_mhz.ok_or("optimise needs freq_mhz")?;
    let start = template_of(d)?.clone();
    let vars = variables(&start, &spec.vary)?;
    let mut goals = opt::Goals::default();
    for g in &spec.goals {
        match g {
            Goal::Resonance => goals.resonance = true,
            Goal::Swr => goals.swr = true,
            Goal::Gain => goals.gain = true,
            Goal::FrontToBack => goals.front_to_back = true,
            Goal::Takeoff => {}
        }
    }
    goals.takeoff = spec.takeoff()?;
    let problem = opt::Problem {
        engine,
        start: start.clone(),
        variables: vars.clone(),
        goals,
        freq_mhz: freq,
    };
    let outcome = opt::optimise(
        &problem,
        |t| d.rebuild(t),
        |trial, best| {
            progress(trial, best);
            !cancel.load(Ordering::Relaxed)
        },
    )?;
    let (mut was, mut now) = (start.clone(), outcome.template.clone());
    let changes: Vec<Change> = was
        .lengths_mut()
        .into_iter()
        .zip(now.lengths_mut())
        .enumerate()
        .filter(|(i, _)| vars.contains(i))
        .map(|(_, ((label, from), (_, to)))| Change {
            key: design::key(label, "m"),
            from_m: round(*from, 3),
            to_m: round(*to, 3),
        })
        .collect();
    // a dimension at the edge of its range means the goal wanted more than was allowed
    let advice: Vec<String> = changes
        .iter()
        .filter(|c| {
            let edge = |k: f64| (c.to_m - c.from_m * k).abs() <= 1e-3 * c.from_m.abs().max(1e-3);
            edge(1.0 - opt::REACH) || edge(1.0 + opt::REACH)
        })
        .map(|c| {
            format!(
                "{} stopped at its {:.0}% limit ({} m): the goals would take it further; \
                 optimise again from the new design to go on, if the site allows",
                c.key,
                100.0 * opt::REACH,
                c.to_m
            )
        })
        .collect();
    let antenna = d.rebuild(&outcome.template);
    let check = nec::converge(engine, &antenna, freq).map_err(|e| e.to_string())?;
    let varied: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
    let mut assumptions: Vec<String> = d
        .assumptions
        .iter()
        .filter(|a| !varied.iter().any(|k| a.starts_with(&format!("{k} ="))))
        .cloned()
        .collect();
    assumptions.push(format!(
        "optimised from {id} at {freq} MHz for {}: {}",
        goal_list(&spec.goals, goals.takeoff),
        changes
            .iter()
            .map(|c| format!("{} {} -> {} m", c.key, c.from_m, c.to_m))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let design = Design {
        antenna,
        assumptions,
        sized_for_mhz: d.sized_for_mhz,
        template: Some(outcome.template),
    };
    Ok(Optimised {
        out: OptimiseOut {
            design_id: id.into(),
            new_design_id: None,
            freq_mhz: freq,
            goals: spec.goals.clone(),
            changes,
            before: metrics(&outcome.before),
            after: metrics(&outcome.after),
            judged_at_elevation_deg: round(outcome.elevation_deg, 1),
            takeoff_azimuth_deg: goals.takeoff.map(|_| outcome.azimuth_deg),
            trials: outcome.trials as u32,
            settled: outcome.settled,
            impedance_reliable: check.impedance_ok(),
            pattern_reliable: check.pattern_ok(),
            advice,
            source: format!(
                "{}; Nelder-Mead search over template dimensions (wirecraft opt)",
                design::engine_name(engine)
            ),
        },
        design,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{build_design, BuildDesign};

    fn dipole(scale: f64) -> Design {
        let mut d = build_design(&BuildDesign {
            kind: "dipole".into(),
            freq_mhz: 14.1,
            dimensions: Default::default(),
            ground: None,
            wire: None,
            feedline: None,
            transformer_loss_db: None,
            transformer: None,
            tuner: None,
            name: None,
        })
        .unwrap();
        let mut t = d.template.clone().unwrap();
        *t.lengths_mut()[0].1 *= scale;
        d.antenna = d.rebuild(&t);
        d.template = Some(t);
        d
    }

    fn spec(kind: JobKind) -> JobSpec {
        JobSpec {
            kind,
            design_id: "d1".into(),
            start_mhz: None,
            stop_mhz: None,
            step_mhz: None,
            freq_mhz: None,
            vary: Vec::new(),
            goals: Vec::new(),
            takeoff_deg: None,
            freqs_mhz: Vec::new(),
            grid: BTreeMap::new(),
            site: None,
        }
    }

    #[test]
    fn sweep_ranges_are_checked() {
        let mut s = spec(JobKind::Sweep);
        assert!(sweep_points(&s).is_err());
        (s.start_mhz, s.stop_mhz, s.step_mhz) = (Some(14.0), Some(14.35), Some(0.05));
        assert_eq!(sweep_points(&s).unwrap().1, 8);
        s.step_mhz = Some(0.001);
        assert!(sweep_points(&s).unwrap_err().contains("at most"));
        s.step_mhz = Some(0.04);
        assert!(sweep_points(&s).unwrap_err().contains("whole steps"));
    }

    #[test]
    fn a_dipole_sweep_finds_its_dip() {
        let engine = nec::default_engine();
        let d = dipole(1.0);
        let mut s = spec(JobKind::Sweep);
        (s.start_mhz, s.stop_mhz, s.step_mhz) = (Some(13.5), Some(14.7), Some(0.1));
        let p = plan(&engine, &d, &s).unwrap();
        assert_eq!(p.engine_runs_max, 26);
        let out = sweep(&engine, "d1", &d, &s).unwrap();
        assert_eq!(out.points.len(), 13);
        assert_eq!(out.unreliable_points, 0);
        let low = out.lowest_swr.unwrap();
        assert!((13.6..14.6).contains(&low.freq_mhz), "{low:?}");
        assert!(!out.swr_under_2.is_empty());
    }

    #[test]
    fn end_fed_impedance_goals_are_refused_at_plan() {
        let engine = nec::default_engine();
        let d = build_design(&BuildDesign {
            kind: "efhw".into(),
            freq_mhz: 7.1,
            dimensions: Default::default(),
            ground: None,
            wire: None,
            feedline: None,
            transformer_loss_db: None,
            transformer: None,
            tuner: None,
            name: None,
        })
        .unwrap();
        let mut s = spec(JobKind::Optimise);
        s.freq_mhz = Some(7.1);
        s.goals = vec![Goal::Swr];
        assert!(plan(&engine, &d, &s).unwrap_err().contains("refused"));
        s.goals = vec![Goal::Gain];
        let p = plan(&engine, &d, &s).unwrap();
        assert!(p.needs_confirm || p.est_seconds_max > 0.0);
        assert!(p.notes.iter().any(|n| n.contains("does not converge")));
    }

    #[test]
    fn optimise_trims_a_short_dipole_and_keeps_the_station() {
        let engine = nec::default_engine();
        let mut d = dipole(0.92);
        d.antenna.feedline = Some(model::Feedline {
            cable: "RG-8X".into(),
            length_m: 10.0,
        });
        let mut s = spec(JobKind::Optimise);
        s.freq_mhz = Some(14.1);
        s.goals = vec![Goal::Resonance];
        s.vary = vec!["length_m".into()];
        let never = AtomicBool::new(false);
        let got = optimise(&engine, "d1", &d, &s, &never, |_, _| {}).unwrap();
        let o = &got.out;
        assert!(
            o.before.x_ohm.abs() > 50.0 && o.after.x_ohm.abs() < 1.0,
            "{o:?}"
        );
        assert!(o.changes[0].to_m > o.changes[0].from_m);
        assert!(o.impedance_reliable && o.settled);
        assert_eq!(got.design.antenna.feedline, d.antenna.feedline);
        assert!(got
            .design
            .assumptions
            .last()
            .unwrap()
            .contains("optimised from d1"));
        s.vary = vec!["height_m_wrong".into()];
        assert!(optimise(&engine, "d1", &d, &s, &never, |_, _| {}).is_err());
    }

    #[test]
    fn cancel_stops_the_search() {
        let engine = nec::default_engine();
        let d = dipole(0.92);
        let mut s = spec(JobKind::Optimise);
        s.freq_mhz = Some(14.1);
        s.goals = vec![Goal::Resonance];
        let stop = AtomicBool::new(true);
        let got = optimise(&engine, "d1", &d, &s, &stop, |_, _| {}).unwrap();
        assert!(
            !got.out.settled && got.out.trials <= 2,
            "{}",
            got.out.trials
        );
    }
}

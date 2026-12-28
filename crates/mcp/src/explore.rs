//! `explore` jobs: solve every combination of a few dimension values, and both feed ends
//! between two supports, and rank them. A comparison of listed choices, not a search.

use crate::design::{self, check_freq, kind_id, pct, round, Design};
use crate::jobs::{template_of, JobSpec, Plan, CONFIRM_SECONDS};
use crate::site::{fit_to_site, FitToSite};
use model::{Kind, Severity, Template};
use nec::Convergence;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

pub const MAX_VARIANTS: usize = 64;
/// Far-field shares closer than this are not told apart.
const TIE_PCT: f64 = 2.0;

/// Two supports to hang an efhw or dipole between, as fit_to_site takes them.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct SiteSpec {
    /// Attachment height at the fed end, m. If the heights differ, an efhw is tried fed
    /// from either support, and with the spare rope at either end of the wire: up to four
    /// variants per combination.
    pub feed_support_height_m: f64,
    pub far_support_height_m: f64,
    /// Ground distance between the supports, m.
    pub spacing_m: f64,
    /// Least rope at each end, m; default 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_rope_m: Option<f64>,
    /// Only feed at the first support, e.g. because the shack is there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_feed_end: bool,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct VariantFreq {
    pub freq_mhz: f64,
    pub peak_dbi: f64,
    /// Takeoff angle of the main lobe.
    pub peak_elevation_deg: f64,
    pub far_field_pct: f64,
    /// Mean gain over takeoff_deg in the best direction, if a band was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeoff_dbi: Option<f64>,
    /// That direction. Of equal ones, the smallest azimuth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeoff_azimuth_deg: Option<f64>,
    /// At the feed's reference impedance. Null: did not converge, so not known.
    pub swr_at_feed: Option<f64>,
    /// Gain and losses hold on a mesh twice as fine.
    pub reliable: bool,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct VariantOut {
    /// What build_design takes as `dimensions` to get this variant.
    pub dimensions: BTreeMap<String, f64>,
    /// With a site: true if fed from the far support instead of the feed support.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fed_from_far_support: Option<bool>,
    /// With a site: true if the spare rope is at the fed end, so the wire is pulled up to
    /// the other support (fit_to_site's spare_rope_at_feed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spare_rope_at_feed: Option<bool>,
    /// Mean over the frequencies of what the job ranks by.
    pub score: f64,
    /// Too close to the best to call (within 0.2 dB, or 2 points of far-field share).
    pub ties_with_best: bool,
    /// False if any frequency did not converge: ranked after the reliable ones.
    pub reliable: bool,
    pub results: Vec<VariantFreq>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Skipped {
    pub variant: String,
    pub why: String,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct ExploreOut {
    pub design_id: String,
    /// The best variant as a design. None if no variant was reliable.
    pub new_design_id: Option<String>,
    pub ranked_by: String,
    pub azimuths: &'static str,
    /// Best first.
    pub variants: Vec<VariantOut>,
    /// Combinations that cannot be built.
    pub skipped: Vec<Skipped>,
    /// False if stopped early: only the variants finished by then are listed.
    pub complete: bool,
    pub notes: Vec<String>,
    pub source: String,
}

pub struct Explored {
    pub out: ExploreOut,
    pub best: Option<Design>,
}

/// How a variant hangs between the supports.
#[derive(Clone, Copy, PartialEq)]
struct Hung {
    /// Fed from the far support.
    swapped: bool,
    spare_at_feed: bool,
}

struct Variant {
    dimensions: BTreeMap<String, f64>,
    hung: Option<Hung>,
    template: Template,
}

impl Variant {
    fn wire_m(&self, d: &Design) -> f64 {
        let a = d.rebuild(&self.template);
        a.wires.iter().map(|w| w.length_m()).sum()
    }
}

struct Grid {
    variants: Vec<Variant>,
    skipped: Vec<Skipped>,
    takeoff: Option<opt::Takeoff>,
}

fn describe(dims: &BTreeMap<String, f64>, hung: Option<Hung>) -> String {
    let mut parts: Vec<String> = dims.iter().map(|(k, v)| format!("{k} {v}")).collect();
    if hung.is_some_and(|h| h.swapped) {
        parts.push("fed from the far support".into());
    }
    if hung.is_some_and(|h| h.spare_at_feed) {
        parts.push("spare rope at the feed".into());
    }
    parts.join(", ")
}

/// Every choice of one value per key.
fn combinations(grid: &BTreeMap<String, Vec<f64>>) -> Vec<BTreeMap<String, f64>> {
    let mut all = vec![BTreeMap::new()];
    for (key, values) in grid {
        all = all
            .iter()
            .flat_map(|c| {
                values.iter().map(|&v| {
                    let mut c = c.clone();
                    c.insert(key.clone(), v);
                    c
                })
            })
            .collect();
    }
    all
}

fn check(d: &Design, spec: &JobSpec) -> Result<Option<opt::Takeoff>, String> {
    if spec.freqs_mhz.is_empty() || spec.freqs_mhz.len() > design::MAX_ANALYZE_FREQS {
        return Err(format!(
            "explore needs freqs_mhz, 1 to {} of them",
            design::MAX_ANALYZE_FREQS
        ));
    }
    spec.freqs_mhz.iter().try_for_each(|&f| check_freq(f))?;
    if spec.freq_mhz.is_some() || !spec.vary.is_empty() || !spec.goals.is_empty() {
        return Err(
            "explore takes freqs_mhz, grid, site and takeoff_deg; freq_mhz, vary and goals \
             are for optimise"
                .into(),
        );
    }
    let takeoff = spec
        .takeoff_deg
        .map(|[low, high]| opt::Takeoff::new(low, high))
        .transpose()?;
    if d.antenna.is_grounded() && takeoff.is_some_and(|t| t.low_deg < 2.5) {
        return Err("takeoff_deg: over ground 0 degrees is a null; start the band at 5".into());
    }
    if let Some((k, _)) = spec.grid.iter().find(|(_, v)| v.is_empty()) {
        return Err(format!("grid {k}: no values"));
    }
    let twice = |v: &[f64]| (1..v.len()).any(|i| v[..i].contains(&v[i]));
    if let Some((k, _)) = spec.grid.iter().find(|(_, v)| twice(v)) {
        return Err(format!("grid {k}: a value is given twice"));
    }
    if twice(&spec.freqs_mhz) {
        return Err("freqs_mhz: a frequency is given twice".into());
    }
    // counted before anything is built, so a huge grid costs nothing
    let size = spec
        .grid
        .values()
        .fold(1usize, |n, v| n.saturating_mul(v.len()));
    if size > MAX_VARIANTS {
        return Err(format!(
            "{size} combinations; at most {MAX_VARIANTS}: give fewer values"
        ));
    }
    Ok(takeoff)
}

fn grid(d: &Design, spec: &JobSpec) -> Result<Grid, String> {
    let takeoff = check(d, spec)?;
    let base = template_of(d)?;
    let base_dims: BTreeMap<String, f64> = design::dimensions(base)
        .into_iter()
        .map(|x| (x.key, x.value))
        .collect();
    if let Some(bad) = spec.grid.keys().find(|k| !base_dims.contains_key(*k)) {
        let known: Vec<&str> = base_dims.keys().map(String::as_str).collect();
        return Err(format!(
            "unknown dimension {bad:?}; this template has {}",
            known.join(", ")
        ));
    }
    if spec.site.is_some() {
        if let Some(k) = spec.grid.keys().find(|k| k.contains("height")) {
            return Err(format!("{k} comes from the site: leave it out of the grid"));
        }
    }
    let as_given = Hung {
        swapped: false,
        spare_at_feed: false,
    };
    let ways: Vec<Option<Hung>> = match &spec.site {
        None => vec![None],
        // at equal heights every way is the same antenna, moved or turned round
        Some(s)
            if base.kind() != Kind::Efhw || s.feed_support_height_m == s.far_support_height_m =>
        {
            vec![Some(as_given)]
        }
        Some(s) => [(false, false), (false, true), (true, false), (true, true)]
            .into_iter()
            .filter(|&(swapped, _)| !(swapped && s.keep_feed_end))
            .map(|(swapped, spare_at_feed)| {
                Some(Hung {
                    swapped,
                    spare_at_feed,
                })
            })
            .collect(),
    };
    let (mut variants, mut skipped): (Vec<Variant>, Vec<Skipped>) = (Vec::new(), Vec::new());
    for choice in combinations(&spec.grid) {
        for &hung in &ways {
            let mut dims = base_dims.clone();
            dims.extend(choice.clone());
            let why = match place(base, &mut dims, spec.site.as_ref(), hung)? {
                Some(problem) => Err(problem),
                None => build(d, base, &dims, &spec.freqs_mhz),
            };
            match why {
                // with no spare rope, both places for it are the same
                Ok(template) => {
                    let end = |h: Option<Hung>| h.map(|h| h.swapped);
                    let same = |v: &Variant| v.dimensions == dims && end(v.hung) == end(hung);
                    if !variants.iter().any(same) {
                        variants.push(Variant {
                            dimensions: dims,
                            hung,
                            template,
                        });
                    }
                }
                Err(why) => skipped.push(Skipped {
                    variant: describe(&choice, hung),
                    why,
                }),
            }
        }
    }
    if variants.is_empty() {
        let why = skipped.first().map_or("", |s| s.why.as_str());
        return Err(format!("no combination can be built: {why}"));
    }
    if variants.len() > MAX_VARIANTS {
        return Err(format!(
            "{} variants, counting feed ends and rope positions; at most {MAX_VARIANTS}: \
             give fewer values, or keep_feed_end",
            variants.len()
        ));
    }
    Ok(Grid {
        variants,
        skipped,
        takeoff,
    })
}

/// Take the end heights from the site. Some(reason) if the wire does not fit it.
fn place(
    base: &Template,
    dims: &mut BTreeMap<String, f64>,
    site: Option<&SiteSpec>,
    hung: Option<Hung>,
) -> Result<Option<String>, String> {
    let (Some(s), Some(hung)) = (site, hung) else {
        return Ok(None);
    };
    let (mut feed, mut far) = (s.feed_support_height_m, s.far_support_height_m);
    if hung.swapped {
        (feed, far) = (far, feed);
    }
    let wire = dims.get("wire_length_m").or_else(|| dims.get("length_m"));
    let fit = fit_to_site(&FitToSite {
        kind: kind_id(base.kind()).into(),
        // only sizes the default wire, and the wire is given
        freq_mhz: 7.0,
        feed_support_height_m: feed,
        far_support_height_m: far,
        spacing_m: s.spacing_m,
        wire_m: wire.copied(),
        end_rope_m: s.end_rope_m,
        counterpoise_m: dims.get("counterpoise_m").copied(),
        spare_rope_at_feed: hung.spare_at_feed,
    })?;
    Ok(match fit.placement {
        Some(p) => {
            dims.extend(p.dimensions);
            None
        }
        None => Some(fit.problems.join("; ")),
    })
}

fn build(
    d: &Design,
    base: &Template,
    dims: &BTreeMap<String, f64>,
    freqs: &[f64],
) -> Result<Template, String> {
    let mut t = base.clone();
    design::set_dimensions(&mut t, dims)?;
    let asked = t.clone();
    t.constrain();
    if t != asked {
        return Err("the wire cannot reach its far end".into());
    }
    let a = d.rebuild(&t);
    for &f in freqs {
        let (mesh, _) = design::geometry(&a, f)?;
        // refuse now what the finer mesh would refuse half way through the job
        let fine = model::check(&a, &mesh.refined(), f);
        if let Some(e) = fine.iter().find(|i| i.severity == Severity::Error) {
            return Err(format!("{f} MHz, finer mesh: {e}"));
        }
    }
    Ok(t)
}

fn ranked_by(takeoff: Option<opt::Takeoff>, freqs: usize) -> String {
    let what = match takeoff {
        Some(t) => format!(
            "mean gain at {}-{} degrees elevation in the best direction, dBi",
            t.low_deg, t.high_deg
        ),
        None => "share of the antenna's input power reaching the far field, %".into(),
    };
    if freqs > 1 {
        format!("{what}, averaged over the {freqs} frequencies")
    } else {
        what
    }
}

/// Check an explore job and estimate it by solving its largest variant once at its highest
/// frequency.
pub fn plan(engine: &Path, d: &Design, spec: &JobSpec) -> Result<Plan, String> {
    let g = grid(d, spec)?;
    let top = spec.freqs_mhz.iter().copied().fold(0.0, f64::max);
    let largest = g
        .variants
        .iter()
        .max_by(|p, q| p.wire_m(d).total_cmp(&q.wire_m(d)))
        .ok_or("nothing to explore")?;
    let started = Instant::now();
    let c = nec::converge(engine, &d.rebuild(&largest.template), top).map_err(|e| e.to_string())?;
    let solves = g.variants.len() * spec.freqs_mhz.len();
    let est = started.elapsed().as_secs_f64() * solves as f64;
    let mut varies: Vec<String> = spec
        .grid
        .iter()
        .map(|(k, v)| {
            let values: Vec<String> = v.iter().map(f64::to_string).collect();
            format!("{k} ({})", values.join(", "))
        })
        .collect();
    let hung_so = |f: fn(Hung) -> bool| g.variants.iter().any(|v| v.hung.is_some_and(f));
    if hung_so(|h| h.swapped) {
        varies.push("which support the feed is at".into());
    }
    if hung_so(|h| h.spare_at_feed) {
        varies.push("which end the spare rope is at".into());
    }
    if varies.is_empty() {
        varies.push("nothing: one variant".into());
    }
    let varies = varies.join("; ");
    let freqs: Vec<String> = spec.freqs_mhz.iter().map(f64::to_string).collect();
    let mut notes: Vec<String> = g
        .skipped
        .iter()
        .map(|s| format!("left out, {}: {}", s.variant, s.why))
        .collect();
    if !c.impedance_ok() {
        notes.push(NO_MATCH.into());
    }
    Ok(Plan {
        kind: spec.kind,
        summary: format!(
            "compare {} variants of {} at {} MHz, varying {varies}; ranked by {}",
            g.variants.len(),
            spec.design_id,
            freqs.join(", "),
            ranked_by(g.takeoff, spec.freqs_mhz.len())
        ),
        varies,
        engine_runs_max: 2 * solves as u32,
        est_seconds_max: round(est, 1),
        needs_confirm: est > CONFIRM_SECONDS,
        notes,
    })
}

const NO_MATCH: &str = "the feed impedance does not converge on this kind of antenna, so the \
    ranking says nothing about SWR or trim: the real wire still has to be trimmed";

/// One frequency's row, and its unrounded score.
fn judge(
    d: &Design,
    c: &Convergence,
    freq_mhz: f64,
    swapped: bool,
    takeoff: Option<opt::Takeoff>,
) -> Result<(VariantFreq, f64), String> {
    let r = &c.fine;
    let peak = r.peak().ok_or("no pattern in the engine listing")?;
    let far = r
        .losses()
        .ok_or("no average gain in the listing")?
        .far_field;
    // azimuths are told from the feed support towards the far one, whichever is fed; the
    // model's run from the fed end
    let turn = if swapped { 180.0 } else { 0.0 };
    let mut best: Option<(f64, f64)> = None;
    if let Some(t) = takeoff {
        for i in 0..360 / opt::STEP_DEG {
            let az = f64::from(i * opt::STEP_DEG);
            let gain = t.gain(r, az + turn);
            if best.is_none_or(|(_, g)| gain > g + 1e-6) {
                best = Some((az, gain));
            }
        }
    }
    let band_ok = match (takeoff, best) {
        (Some(t), Some((az, g))) => {
            (t.gain(&c.coarse, az + turn) - g).abs() <= nec::MAX_GAIN_CHANGE_DB
        }
        _ => true,
    };
    let row = VariantFreq {
        freq_mhz,
        peak_dbi: round(peak.gain_dbi, 2),
        peak_elevation_deg: 90.0 - peak.theta_deg,
        far_field_pct: pct(far),
        takeoff_dbi: best.map(|b| round(b.1, 2)),
        takeoff_azimuth_deg: best.map(|b| b.0),
        swr_at_feed: c
            .impedance_ok()
            .then(|| round(r.feed.swr(d.antenna.feed.reference_ohm()), 2)),
        reliable: c.pattern_ok() && band_ok,
    };
    Ok((row, best.map_or(100.0 * far, |b| b.1)))
}

/// Solve the grid. `progress(engine runs so far)`; `cancel` stops it between solves,
/// keeping the variants already finished.
pub fn explore(
    engine: &Path,
    id: &str,
    d: &Design,
    spec: &JobSpec,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Result<Explored, String> {
    let g = grid(d, spec)?;
    let mut done: Vec<(VariantOut, &Variant)> = Vec::new();
    let mut runs = 0;
    let mut complete = true;
    'grid: for v in &g.variants {
        let a = d.rebuild(&v.template);
        let (mut results, mut total) = (Vec::new(), 0.0);
        for &f in &spec.freqs_mhz {
            if cancel.load(Ordering::Relaxed) {
                complete = false;
                break 'grid;
            }
            let c = nec::converge(engine, &a, f)
                .map_err(|e| format!("{}, {f} MHz: {e}", describe(&v.dimensions, v.hung)))?;
            runs += 2;
            progress(runs);
            let (row, score) = judge(d, &c, f, v.hung.is_some_and(|h| h.swapped), g.takeoff)?;
            results.push(row);
            total += score;
        }
        let score = round(total / spec.freqs_mhz.len() as f64, 2);
        done.push((
            VariantOut {
                dimensions: v.dimensions.clone(),
                fed_from_far_support: v.hung.map(|h| h.swapped),
                spare_rope_at_feed: v.hung.map(|h| h.spare_at_feed),
                score,
                ties_with_best: false,
                reliable: results.iter().all(|r| r.reliable),
                results,
            },
            v,
        ));
    }
    if done.is_empty() {
        return Err("stopped before the first variant was finished".into());
    }
    // stable: equal scores stay in grid order
    done.sort_by(|(p, _), (q, _)| {
        q.reliable
            .cmp(&p.reliable)
            .then(q.score.total_cmp(&p.score))
    });
    let tie = if g.takeoff.is_some() {
        nec::MAX_GAIN_CHANGE_DB
    } else {
        TIE_PCT
    };
    let mut notes = Vec::new();
    let best = done[0].0.reliable.then_some(done[0].1);
    if best.is_some() {
        let top = done[0].0.score;
        for (v, _) in &mut done[1..] {
            v.ties_with_best = v.reliable && top - v.score <= tie + 1e-9;
        }
        let ties = done.iter().filter(|(v, _)| v.ties_with_best).count();
        if ties > 0 {
            notes.push(format!(
                "{ties} of the other variants cannot be told apart from the best: choose among \
                 them by what is easiest to put up"
            ));
        }
    } else {
        notes.push("no variant converged at every frequency: none can be called best".into());
    }
    if let Some(b) = best.filter(|_| complete) {
        for (k, values) in spec.grid.iter().filter(|(_, v)| v.len() > 1) {
            let low = values.iter().copied().fold(f64::INFINITY, f64::min);
            let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let at = b.dimensions[k];
            // if another value does as well, going further is not worth suggesting
            let matters = !done
                .iter()
                .any(|(v, _)| v.ties_with_best && v.dimensions[k] != at);
            if matters && low < high && (at == low || at == high) {
                notes.push(format!(
                    "the best {k} ({at}) is at the edge of the values tried: values beyond \
                     it may do better"
                ));
            }
        }
    }
    if done
        .iter()
        .any(|(v, _)| v.results.iter().any(|r| r.swr_at_feed.is_none()))
    {
        notes.push(NO_MATCH.into());
    }
    let best = best.map(|v| kept(id, d, v));
    Ok(Explored {
        out: ExploreOut {
            design_id: id.into(),
            new_design_id: None,
            ranked_by: ranked_by(g.takeoff, spec.freqs_mhz.len()),
            azimuths: if spec.site.is_some() {
                "degrees from the direction feed support -> far support, counterclockwise \
                 seen from above, the same for every variant. A variant fed from the far \
                 support is built the other way round: turn its design's azimuths by 180"
            } else {
                "degrees from +x towards +y, as in analyze"
            },
            variants: done.into_iter().map(|(v, _)| v).collect(),
            skipped: g.skipped,
            complete,
            notes,
            source: design::engine_name(engine),
        },
        best,
    })
}

/// The winning variant as a design of its own.
fn kept(id: &str, d: &Design, v: &Variant) -> Design {
    let mut assumptions: Vec<String> =
        d.assumptions
            .iter()
            .filter(|a| {
                // a dimension the grid or the site set is no longer the default it was
                let before = d.template.as_ref().map(design::dimensions);
                !before.into_iter().flatten().any(|b| {
                    a.starts_with(&format!("{} =", b.key)) && v.dimensions[&b.key] != b.value
                })
            })
            .cloned()
            .collect();
    assumptions.push(format!(
        "best of the variants explored from {id}: {}",
        describe(&v.dimensions, v.hung)
    ));
    Design {
        antenna: d.rebuild(&v.template),
        assumptions,
        sized_for_mhz: d.sized_for_mhz,
        template: Some(v.template.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{build_design, BuildDesign};
    use crate::jobs::JobKind;
    use serde_json::json;

    fn base(kind: &str) -> Design {
        let b: BuildDesign =
            serde_json::from_value(json!({"kind": kind, "freq_mhz": 7.1})).unwrap();
        build_design(&b).unwrap()
    }

    fn spec(extra: serde_json::Value) -> JobSpec {
        let mut v = json!({"kind": "explore", "design_id": "d1", "freqs_mhz": [7.1]});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        let s: JobSpec = serde_json::from_value(v).unwrap();
        assert_eq!(s.kind, JobKind::Explore);
        s
    }

    fn run(d: &Design, s: &JobSpec) -> Explored {
        explore(
            &nec::default_engine(),
            "d1",
            d,
            s,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap()
    }

    #[test]
    fn a_higher_dipole_wins_at_dx_angles_and_says_it_is_at_the_edge() {
        let d = base("dipole");
        let s = spec(json!({"grid": {"height_m": [6, 20, 12]}, "takeoff_deg": [10, 20]}));
        let got = run(&d, &s);
        let heights: Vec<f64> = got
            .out
            .variants
            .iter()
            .map(|v| v.dimensions["height_m"])
            .collect();
        assert_eq!(heights, [20.0, 12.0, 6.0]);
        assert!(got.out.complete && got.out.notes.iter().any(|n| n.contains("edge")));
        let best = got.best.unwrap();
        assert_eq!(best.antenna.wires[0].start[2], 20.0);
        assert!(!best.assumptions.iter().any(|a| a.starts_with("height_m =")));
        // the same score as opt's takeoff goal on the same antenna and direction
        let r = &got.out.variants[0].results[0];
        let c = nec::converge(&nec::default_engine(), &best.antenna, 7.1).unwrap();
        let t = opt::Takeoff::new(10.0, 20.0).unwrap();
        let want = t.gain(&c.fine, r.takeoff_azimuth_deg.unwrap());
        assert!((r.takeoff_dbi.unwrap() - want).abs() < 0.006);
    }

    #[test]
    fn a_site_tries_both_ends_and_tells_directions_in_one_frame() {
        let d = base("efhw");
        let site = json!({
            "feed_support_height_m": 9, "far_support_height_m": 15, "spacing_m": 25
        });
        let s = spec(json!({"site": site, "takeoff_deg": [15, 30]}));
        let got = run(&d, &s);
        assert_eq!(got.out.variants.len(), 4);
        assert!(got.out.notes.iter().any(|n| n.contains("trim")));
        // a counterpoise that makes no difference is not worth taking further
        let s2 = spec(json!({
            "site": site, "takeoff_deg": [15, 30], "grid": {"counterpoise_m": [1, 1.5]}
        }));
        let same = run(&d, &s2).out;
        assert!(same.variants.iter().any(|v| v.ties_with_best));
        assert!(!same.notes.iter().any(|n| n.contains("edge")));
        for v in &got.out.variants {
            let swapped = v.fed_from_far_support.unwrap();
            assert_eq!(
                v.dimensions["feed_height_m"] > v.dimensions["far_end_height_m"],
                swapped
            );
            // the wire is pulled up when the spare rope is at its lower end
            let highest = v.dimensions["feed_height_m"].max(v.dimensions["far_end_height_m"]);
            assert_eq!(highest > 14.5, v.spare_rope_at_feed.unwrap() != swapped);
            assert!(v.results[0].swr_at_feed.is_none());
            // the direction claimed has the gain claimed, in the variant's own frame
            let mut t = d.template.clone().unwrap();
            design::set_dimensions(&mut t, &v.dimensions).unwrap();
            let c = nec::converge(&nec::default_engine(), &d.rebuild(&t), 7.1).unwrap();
            let r = &v.results[0];
            let own = r.takeoff_azimuth_deg.unwrap() + if swapped { 180.0 } else { 0.0 };
            let band = opt::Takeoff::new(15.0, 30.0).unwrap();
            assert!((band.gain(&c.fine, own) - r.takeoff_dbi.unwrap()).abs() < 0.006);
        }
    }

    #[test]
    fn what_does_not_fit_is_skipped_with_the_reason() {
        let d = base("efhw");
        let site = json!({
            "feed_support_height_m": 9, "far_support_height_m": 9, "spacing_m": 22
        });
        let s = spec(json!({"site": site, "grid": {"wire_length_m": [20, 40]}}));
        let g = grid(&d, &s).unwrap();
        // equal heights: the other end is the same antenna
        assert_eq!((g.variants.len(), g.skipped.len()), (1, 1));
        assert!(g.skipped[0].why.contains("straight line"));
    }

    #[test]
    fn bad_grids_are_refused_before_any_solve() {
        let d = base("efhw");
        let err = |x| grid(&d, &spec(x)).err().unwrap();
        assert!(err(json!({"freqs_mhz": []})).contains("freqs_mhz"));
        assert!(err(json!({"grid": {"height": [3]}})).contains("unknown dimension"));
        assert!(err(json!({"grid": {"wire_length_m": []}})).contains("no values"));
        assert!(err(json!({"grid": {"counterpoise_m": [2, 2]}})).contains("twice"));
        assert!(err(json!({"freqs_mhz": [7.1, 7.1]})).contains("twice"));
        // fine on the first mesh, too large on the second
        let long = json!({"grid": {"length_m": [4000]}});
        let e = grid(&base("dipole"), &spec(long)).err().unwrap();
        assert!(e.contains("finer mesh") && e.contains("too large"), "{e}");
        assert!(err(json!({"goals": ["gain"]})).contains("optimise"));
        assert!(err(json!({"takeoff_deg": [0, 20]})).contains("null"));
        let many: Vec<f64> = (0..65).map(|i| 15.0 + 0.1 * f64::from(i)).collect();
        assert!(err(json!({"grid": {"wire_length_m": many}})).contains("at most"));
        let site = json!({
            "feed_support_height_m": 9, "far_support_height_m": 12, "spacing_m": 25
        });
        let e = err(json!({"site": site, "grid": {"feed_height_m": [9]}}));
        assert!(e.contains("from the site"));
        assert!(grid(&base("yagi"), &spec(json!({"site": site}))).is_err());
    }

    #[test]
    fn a_stopped_explore_keeps_finished_variants() {
        let d = base("dipole");
        let s = spec(json!({"grid": {"height_m": [6, 12, 20]}}));
        let stop = AtomicBool::new(false);
        let got = explore(&nec::default_engine(), "d1", &d, &s, &stop, |_| {
            stop.store(true, Ordering::Relaxed)
        })
        .unwrap();
        assert!(!got.out.complete);
        assert_eq!(got.out.variants.len(), 1);
    }
}

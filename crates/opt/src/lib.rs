//! Search template dimensions for a better antenna. Each trial is one engine run.

mod search;

use model::{Antenna, Mesh, Template};
use nec::{FreqResult, Request, Sweep};
use std::path::Path;

pub use search::minimise;

/// Dimensions may move this far either side of where they started.
pub const REACH: f64 = 0.25;
/// Engine runs one search may use, at most.
pub const MAX_TRIALS: usize = 400;
/// Whatever the goals, SWR may not rise past this (or past where it started, if worse):
/// unguarded, a search happily buys front-to-back with an antenna nothing can feed.
const SWR_LIMIT: f64 = 3.0;
const INFEASIBLE: f64 = 1e6;
/// Front-to-back beyond this earns nothing more: very deep nulls are fragile.
const ENOUGH_FRONT_TO_BACK_DB: f64 = 30.0;

/// What to aim for. Several may be chosen; they are added with fixed weights.
#[derive(Clone, Copy, Debug, Default)]
pub struct Goals {
    /// Feed reactance to zero.
    pub resonance: bool,
    /// SWR at the feed's reference impedance to 1.
    pub swr: bool,
    /// Gain towards azimuth 0.
    pub gain: bool,
    /// Gain towards azimuth 0 over azimuth 180.
    pub front_to_back: bool,
    /// Mean gain across a band of elevations, towards the starting design's strongest
    /// direction: low angles for DX, high for NVIS.
    pub takeoff: Option<Takeoff>,
}

/// Elevations above the horizon, degrees, both ends included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Takeoff {
    pub low_deg: f64,
    pub high_deg: f64,
}

/// The optimiser's pattern grid, degrees.
pub const STEP_DEG: u32 = 5;

impl Takeoff {
    /// The band must hold at least one sampled elevation, 0 to 90 degrees.
    pub fn new(low_deg: f64, high_deg: f64) -> Result<Self, String> {
        let t = Takeoff { low_deg, high_deg };
        if !(0.0..=90.0).contains(&low_deg) || !(low_deg..=90.0).contains(&high_deg) {
            return Err(format!(
                "takeoff band {low_deg}-{high_deg} degrees: give low then high, within 0-90"
            ));
        }
        if t.elevations().is_empty() {
            return Err(format!(
                "takeoff band {low_deg}-{high_deg} degrees holds none of the {STEP_DEG} degree \
                 pattern samples: widen it"
            ));
        }
        Ok(t)
    }

    /// The sampled elevations in the band.
    pub fn elevations(self) -> Vec<f64> {
        (0..=90 / STEP_DEG)
            .map(|i| f64::from(i * STEP_DEG))
            .filter(|e| (self.low_deg - 1e-9..=self.high_deg + 1e-9).contains(e))
            .collect()
    }

    /// Mean gain over the band towards `azimuth_deg`, dB averaged so a strong edge cannot
    /// carry a weak middle.
    pub fn gain(self, r: &FreqResult, azimuth_deg: f64) -> f64 {
        let gains: Vec<f64> = self
            .elevations()
            .iter()
            .map(|&e| r.gain_at(e, azimuth_deg).unwrap_or(-999.0))
            .collect();
        gains.iter().sum::<f64>() / gains.len().max(1) as f64
    }
}

impl Goals {
    pub fn any(self) -> bool {
        self.resonance || self.swr || self.gain || self.front_to_back || self.takeoff.is_some()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub r_ohm: f64,
    pub x_ohm: f64,
    pub swr: f64,
    /// Towards azimuth 0 at the elevation being optimised.
    pub gain_dbi: f64,
    pub front_to_back_db: f64,
    /// Mean gain over the takeoff band, if that is a goal.
    pub takeoff_dbi: Option<f64>,
}

impl Metrics {
    /// Lower is better. Anything past `swr_limit` costs more than any goal can repay, but is
    /// still ordered by SWR so the search can find its way back.
    pub fn cost(&self, goals: Goals, reference_ohm: f64, swr_limit: f64) -> f64 {
        if self.swr > swr_limit {
            return INFEASIBLE + self.swr;
        }
        let mut cost = 0.0;
        if goals.resonance {
            cost += 10.0 * self.x_ohm.abs() / reference_ohm;
        }
        if goals.swr {
            cost += 10.0 * (self.swr - 1.0);
        }
        if goals.gain {
            cost -= self.gain_dbi;
        }
        if goals.front_to_back {
            cost -= 0.3 * self.front_to_back_db.min(ENOUGH_FRONT_TO_BACK_DB);
        }
        if let Some(g) = self.takeoff_dbi.filter(|_| goals.takeoff.is_some()) {
            cost -= g;
        }
        cost
    }
}

/// Gain at an azimuth and zenith angle, from the nearest pattern sample.
fn gain_towards(r: &FreqResult, theta_deg: f64, phi_deg: f64) -> f64 {
    let away = |p: &&nec::PatternPoint| {
        let phi = (p.phi_deg - phi_deg).rem_euclid(360.0);
        (p.theta_deg - theta_deg).abs() + phi.min(360.0 - phi)
    };
    r.pattern
        .iter()
        .min_by(|a, b| away(a).total_cmp(&away(b)))
        .map_or(-999.0, |p| p.gain_dbi)
}

pub struct Problem<'a> {
    pub engine: &'a Path,
    pub start: Template,
    /// Indices into the template's lengths that may change.
    pub variables: Vec<usize>,
    pub goals: Goals,
    pub freq_mhz: f64,
}

pub struct Outcome {
    pub template: Template,
    pub before: Metrics,
    pub after: Metrics,
    /// Where gain and front-to-back were judged, degrees above the horizon.
    pub elevation_deg: f64,
    /// Where the takeoff band was judged: the starting design's strongest azimuth.
    pub azimuth_deg: f64,
    pub trials: usize,
    /// False if stopped or out of trials before settling.
    pub settled: bool,
}

fn solve(p: &Problem<'_>, a: &Antenna, mesh: &Mesh) -> Result<FreqResult, nec::Error> {
    let request = Request::Pattern { step_deg: STEP_DEG };
    nec::solve(p.engine, a, mesh, Sweep::single(p.freq_mhz), request).map(|mut r| r.remove(0))
}

/// A trial the checks or the engine reject for its shape, as opposed to the engine failing.
fn bad_geometry(e: &nec::Error) -> bool {
    match e {
        nec::Error::Model(_) => true,
        nec::Error::Engine(why) => why.contains("GEOMETRY"),
        nec::Error::Parse(_) | nec::Error::Deck(_) => false,
    }
}

/// Where gain is judged: zenith angle for gain and front-to-back, azimuth for the takeoff band.
#[derive(Clone, Copy)]
struct Aim {
    theta_deg: f64,
    phi_deg: f64,
    takeoff: Option<Takeoff>,
}

fn metrics(r: &FreqResult, reference_ohm: f64, aim: Aim) -> Metrics {
    let gain_dbi = gain_towards(r, aim.theta_deg, 0.0);
    Metrics {
        r_ohm: r.feed.r_ohm,
        x_ohm: r.feed.x_ohm,
        swr: r.feed.swr(reference_ohm),
        gain_dbi,
        front_to_back_db: gain_dbi - gain_towards(r, aim.theta_deg, 180.0),
        takeoff_dbi: aim.takeoff.map(|t| t.gain(r, aim.phi_deg)),
    }
}

fn with_values(start: &Template, variables: &[usize], factors: &[f64]) -> Template {
    let mut t = start.clone();
    {
        let mut lengths = t.lengths_mut();
        for (&index, &factor) in variables.iter().zip(factors) {
            if let Some((_, value)) = lengths.get_mut(index) {
                **value *= factor;
            }
        }
    }
    t.constrain();
    t
}

/// Run the search. `build` turns a template into the full antenna (ground, loads, feed);
/// `progress` is told each trial's number and the best cost so far and returns false to stop.
pub fn optimise(
    p: &Problem<'_>,
    build: impl Fn(&Template) -> Antenna,
    mut progress: impl FnMut(usize, f64) -> bool,
) -> Result<Outcome, String> {
    if !p.goals.any() {
        return Err("choose at least one goal".into());
    }
    if p.variables.is_empty() {
        return Err("choose at least one dimension to change".into());
    }
    let first = build(&p.start);
    // one mesh throughout, since re-meshing as lengths change would put steps in the cost; the
    // finer one, so the figures agree with the results panel
    if let Some(t) = p
        .goals
        .takeoff
        .filter(|t| first.is_grounded() && t.low_deg < 5.0)
    {
        return Err(format!(
            "takeoff band {}-{} degrees: over ground the horizon (0 degrees) is a null the \
             engine gives as -999 dBi; start the band at 5",
            t.low_deg, t.high_deg
        ));
    }
    let mesh = Mesh::new(&first, p.freq_mhz).refined();
    let reference = first.feed.reference_ohm();
    let start_result = solve(p, &first, &mesh).map_err(|e| e.to_string())?;
    // never straight overhead, where azimuth 0 and 180 are the same direction
    let (theta, phi) = start_result
        .cut_angles()
        .ok_or("no pattern from the engine")?;
    let aim = Aim {
        theta_deg: theta,
        phi_deg: phi,
        takeoff: p.goals.takeoff,
    };
    let before = metrics(&start_result, reference, aim);
    let limit = before.swr.max(SWR_LIMIT);
    let mut trials = 0;
    let mut best = before.cost(p.goals, reference, limit);
    let mut stopped = false;
    let mut failure = None;
    let cost = |factors: &[f64]| {
        if stopped || failure.is_some() {
            return None;
        }
        let antenna = build(&with_values(&p.start, &p.variables, factors));
        let cost = match solve(p, &antenna, &mesh) {
            Ok(r) => metrics(&r, reference, aim).cost(p.goals, reference, limit),
            Err(e) if bad_geometry(&e) => f64::INFINITY,
            Err(e) => {
                failure = Some(e.to_string());
                return None;
            }
        };
        trials += 1;
        best = best.min(cost);
        // stop before the next trial, keeping this one
        stopped = !progress(trials, best);
        Some(cost)
    };
    let start = vec![1.0; p.variables.len()];
    let found = minimise(&start, (1.0 - REACH, 1.0 + REACH), MAX_TRIALS, cost);
    if let Some(why) = failure {
        return Err(why);
    }
    let template = with_values(&p.start, &p.variables, &found.at);
    let improved = solve(p, &build(&template), &mesh).map_err(|e| e.to_string())?;
    let after = metrics(&improved, reference, aim);
    Ok(Outcome {
        template,
        before,
        after,
        elevation_deg: 90.0 - theta,
        azimuth_deg: phi,
        trials: found.trials,
        settled: found.settled && !stopped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Ground, Kind};

    fn ground() -> Ground {
        Ground::Real {
            permittivity: 13.0,
            conductivity_s_m: 0.005,
        }
    }

    fn run(start: Template, variables: Vec<usize>, goals: Goals, freq_mhz: f64) -> Outcome {
        let engine = nec::default_engine();
        let problem = Problem {
            engine: &engine,
            start,
            variables,
            goals,
            freq_mhz,
        };
        optimise(&problem, |t| t.build(ground(), None), |_, _| true).unwrap()
    }

    // needs the engine: scripts/build-necpp.sh
    #[test]
    fn a_short_dipole_is_trimmed_to_resonance() {
        let mut short = Template::sized(Kind::Dipole, 14.1);
        *short.lengths_mut()[0].1 *= 0.92;
        let goals = Goals {
            resonance: true,
            ..Goals::default()
        };
        let out = run(short, vec![0], goals, 14.1);
        assert!(out.before.x_ohm.abs() > 50.0, "{:?}", out.before);
        assert!(out.after.x_ohm.abs() < 1.0, "{:?}", out.after);
        assert!(out.settled);
    }

    #[test]
    fn a_yagi_gains_front_to_back() {
        let start = Template::sized(Kind::Yagi, 14.2);
        let goals = Goals {
            front_to_back: true,
            ..Goals::default()
        };
        let out = run(start, vec![0, 2], goals, 14.2);
        assert!(
            out.after.front_to_back_db > out.before.front_to_back_db + 3.0,
            "{:?} -> {:?}",
            out.before,
            out.after
        );
        // and not by ruining the feed
        assert!(
            out.after.swr <= out.before.swr.max(SWR_LIMIT),
            "{:?}",
            out.after
        );
    }

    #[test]
    fn takeoff_bands_are_checked_and_sampled() {
        assert_eq!(
            Takeoff::new(10.0, 20.0).unwrap().elevations(),
            [10.0, 15.0, 20.0]
        );
        assert!(Takeoff::new(12.0, 13.0).unwrap_err().contains("widen"));
        assert!(Takeoff::new(30.0, 10.0).is_err());
        assert!(Takeoff::new(60.0, 95.0).is_err());
        assert_eq!(Takeoff::new(90.0, 90.0).unwrap().elevations(), [90.0]);
    }

    // a low dipole puts its energy straight up; asked for DX angles, the search raises it
    #[test]
    fn a_low_dipole_is_raised_for_low_angles() {
        let mut low = Template::sized(Kind::Dipole, 14.1);
        let height = low
            .lengths_mut()
            .iter()
            .position(|(key, _)| key.to_lowercase().contains("height"))
            .expect("dipole has a height");
        *low.lengths_mut()[height].1 = 6.0;
        let goals = Goals {
            takeoff: Some(Takeoff::new(10.0, 20.0).unwrap()),
            ..Goals::default()
        };
        let out = run(low, vec![height], goals, 14.1);
        let (before, after) = (
            out.before.takeoff_dbi.unwrap(),
            out.after.takeoff_dbi.unwrap(),
        );
        assert!(after > before + 0.5, "{before} -> {after}");
        let mut raised = out.template;
        assert!(*raised.lengths_mut()[height].1 > 6.0);
    }

    #[test]
    fn the_ground_null_is_not_in_a_band() {
        let engine = nec::default_engine();
        let problem = Problem {
            engine: &engine,
            start: Template::sized(Kind::Dipole, 14.1),
            variables: vec![0],
            goals: Goals {
                takeoff: Some(Takeoff::new(0.0, 20.0).unwrap()),
                ..Goals::default()
            },
            freq_mhz: 14.1,
        };
        let e = optimise(&problem, |t| t.build(ground(), None), |_, _| true)
            .err()
            .unwrap();
        assert!(e.contains("start the band at 5"), "{e}");
    }

    #[test]
    fn an_engine_that_fails_is_an_error_not_a_poor_trial() {
        let problem = Problem {
            engine: Path::new("/no/such/engine"),
            start: Template::sized(Kind::Dipole, 14.1),
            variables: vec![0],
            goals: Goals {
                swr: true,
                ..Goals::default()
            },
            freq_mhz: 14.1,
        };
        assert!(optimise(&problem, |t| t.build(ground(), None), |_, _| true).is_err());
    }

    #[test]
    fn stopping_and_empty_choices() {
        let engine = nec::default_engine();
        let mut problem = Problem {
            engine: &engine,
            start: Template::sized(Kind::Dipole, 14.1),
            variables: vec![0],
            goals: Goals {
                swr: true,
                ..Goals::default()
            },
            freq_mhz: 14.1,
        };
        let build = |t: &Template| t.build(ground(), None);
        let out = optimise(&problem, build, |trial, _| trial < 3).unwrap();
        assert!(!out.settled && out.trials == 3, "{}", out.trials);
        problem.variables.clear();
        assert!(optimise(&problem, build, |_, _| true).is_err());
    }
}

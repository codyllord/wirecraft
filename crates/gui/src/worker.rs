//! Runs the solver off the UI thread. Only the newest waiting job is ever computed.

use model::{Antenna, Issue, Mesh, Severity};
use nec::{Convergence, FreqResult, Request, Sweep};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

const SWEEP_POINTS: u32 = 61;

#[derive(Clone)]
pub struct Job {
    /// Echoed back, so the UI can tell whether a result is current.
    pub serial: u64,
    pub antenna: Antenna,
    pub freq_mhz: f64,
    /// The sweep runs this far either side of `freq_mhz`, as a fraction of it.
    pub span: f64,
}

pub struct Analysis {
    pub convergence: Convergence,
    pub gain_test: f64,
    /// Separate, so a sweep that cannot run does not hide the rest.
    pub sweep: Result<Vec<FreqResult>, String>,
}

pub struct Outcome {
    pub serial: u64,
    /// What was solved: results must be labelled with this, not with later edits.
    pub job: Job,
    pub issues: Vec<Issue>,
    pub analysis: Result<Analysis, String>,
}

fn sweep(engine: &std::path::Path, job: &Job) -> Result<Vec<FreqResult>, String> {
    let start = job.freq_mhz * (1.0 - job.span);
    let range = Sweep {
        start_mhz: start,
        step_mhz: 2.0 * job.span * job.freq_mhz / f64::from(SWEEP_POINTS - 1),
        count: SWEEP_POINTS,
    };
    // the same mesh as the figures beside the plot, so the curve agrees with them at freq_mhz
    let mesh = Mesh::new(&job.antenna, job.freq_mhz).refined();
    nec::solve(engine, &job.antenna, &mesh, range, Request::Impedance).map_err(|e| e.to_string())
}

pub fn analyse(engine: &std::path::Path, job: &Job) -> Outcome {
    let mesh = Mesh::new(&job.antenna, job.freq_mhz);
    let issues = model::check(&job.antenna, &mesh, job.freq_mhz);
    let blocked = issues.iter().any(|i| i.severity == Severity::Error);
    let analysis = if blocked {
        Err("fix the errors above".into())
    } else {
        nec::converge(engine, &job.antenna, job.freq_mhz)
            .and_then(|convergence| {
                Ok(Analysis {
                    convergence,
                    gain_test: nec::average_gain_test(engine, &job.antenna, job.freq_mhz)?,
                    sweep: sweep(engine, job),
                })
            })
            .map_err(|e| e.to_string())
    };
    Outcome {
        serial: job.serial,
        job: job.clone(),
        issues,
        analysis,
    }
}

pub struct Worker {
    jobs: Sender<Job>,
    pub outcomes: Receiver<Outcome>,
}

impl Worker {
    /// `wake` is called after each result, to get the UI to repaint.
    pub fn spawn(engine: PathBuf, wake: impl Fn() + Send + 'static) -> Self {
        let (jobs, inbox) = channel::<Job>();
        let (results, outcomes) = channel();
        std::thread::spawn(move || {
            while let Ok(mut job) = inbox.recv() {
                // dragging a value queues many jobs; all but the last are already stale
                while let Ok(newer) = inbox.try_recv() {
                    job = newer;
                }
                // a panic must still produce an answer, or the UI spins for ever
                let outcome =
                    std::panic::catch_unwind(|| analyse(&engine, &job)).unwrap_or_else(|_| {
                        Outcome {
                            serial: job.serial,
                            job: job.clone(),
                            issues: Vec::new(),
                            analysis: Err("the solver crashed on this model".into()),
                        }
                    });
                if results.send(outcome).is_err() {
                    break;
                }
                wake();
            }
        });
        Worker { jobs, outcomes }
    }

    /// False if the worker thread has died.
    pub fn submit(&self, job: Job) -> bool {
        self.jobs.send(job).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Kind, Template};

    fn job(kind: Kind, freq_mhz: f64) -> Job {
        Job {
            serial: 1,
            antenna: Template::sized(kind, freq_mhz).build(crate::form::average_ground(), None),
            freq_mhz,
            span: 0.05,
        }
    }

    // needs the engine: scripts/build-necpp.sh
    #[test]
    fn every_template_gives_a_full_analysis() {
        for kind in Kind::ALL {
            let out = analyse(&nec::default_engine(), &job(kind, 14.2));
            let a = out.analysis.unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert_eq!(a.sweep.unwrap().len(), SWEEP_POINTS as usize, "{kind:?}");
            assert!(
                (a.gain_test - 1.0).abs() < 0.05,
                "{kind:?}: {}",
                a.gain_test
            );
        }
    }

    #[test]
    fn sweep_agrees_with_the_headline_figure() {
        // an end-fed wire is the case where different meshes give visibly different answers
        let out = analyse(&nec::default_engine(), &job(Kind::Efhw, 14.1));
        let a = out.analysis.unwrap();
        let middle = &a.sweep.unwrap()[SWEEP_POINTS as usize / 2];
        let headline = a.convergence.fine.feed;
        assert!((middle.freq_mhz - 14.1).abs() < 1e-3);
        assert!(
            (middle.feed.r_ohm - headline.r_ohm).abs() < 0.005 * headline.r_ohm,
            "{:?} vs {headline:?}",
            middle.feed
        );
    }

    #[test]
    fn yagi_default_beams_forward() {
        for freq in [14.2, 146.0] {
            let out = analyse(&nec::default_engine(), &job(Kind::Yagi, freq));
            let r = out.analysis.unwrap().convergence.fine;
            let peak = r.peak().unwrap();
            let cut = r.azimuth_cut(peak.theta_deg);
            let at = |az: f64| cut.iter().find(|p| p.0 == az).unwrap().1;
            assert!(peak.gain_dbi > 6.5, "{freq}: {}", peak.gain_dbi);
            let front_to_back = at(0.0) - at(180.0);
            assert!(front_to_back > 6.0, "{freq}: front to back {front_to_back}");
        }
    }

    #[test]
    fn default_templates_start_near_resonance() {
        for kind in [Kind::Dipole, Kind::Vertical, Kind::Yagi] {
            for freq in [14.1, 146.0] {
                let out = analyse(&nec::default_engine(), &job(kind, freq));
                let z = out.analysis.unwrap().convergence.fine.feed;
                assert!(z.x_ohm.abs() < 15.0, "{kind:?} {freq}: {z:?}");
            }
        }
    }

    #[test]
    fn errors_stop_before_the_engine() {
        let mut bad = job(Kind::Dipole, 14.2);
        bad.antenna.feed.wire = "nope".into();
        let out = analyse(std::path::Path::new("/no/such/engine"), &bad);
        assert!(!out.issues.is_empty());
        assert_eq!(out.analysis.err().unwrap(), "fix the errors above");
    }
}

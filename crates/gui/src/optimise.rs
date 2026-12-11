//! The optimiser panel. The search runs on its own thread and can be stopped.

use crate::app::{App, Source};
use egui::Ui;
use model::{Antenna, Template};
use opt::{Goals, Metrics, Outcome, Problem, Takeoff};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

enum Message {
    Progress(usize),
    Done(Box<Result<Outcome, String>>),
}

struct Running {
    messages: Receiver<Message>,
    stop: Arc<AtomicBool>,
    trial: usize,
    /// What the run started from; edits made while it runs make the result out of date.
    basis: String,
}

pub struct Optimiser {
    goals: Goals,
    /// The takeoff band, kept while its goal is off; degrees above the horizon.
    band: (f64, f64),
    use_band: bool,
    /// Which lengths may change, by index; refilled when the template kind changes.
    vary: Vec<bool>,
    kind: Option<model::Kind>,
    running: Option<Running>,
    /// The result and what it was worked out from.
    found: Option<(String, Outcome)>,
    error: String,
}

impl Default for Optimiser {
    fn default() -> Self {
        Optimiser {
            goals: Goals::default(),
            // DX
            band: (10.0, 20.0),
            use_band: false,
            vary: Vec::new(),
            kind: None,
            running: None,
            found: None,
            error: String::new(),
        }
    }
}

/// Everything the result depends on, to tell when it is out of date.
fn fingerprint(template: &Template, antenna: &Antenna, freq_mhz: f64) -> String {
    format!("{template:?} {antenna:?} {freq_mhz}")
}

impl Optimiser {
    /// Collect messages from a running search.
    fn poll(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        loop {
            match running.messages.try_recv() {
                Ok(Message::Progress(trial)) => running.trial = trial,
                Ok(Message::Done(result)) => {
                    match *result {
                        Ok(outcome) => self.found = Some((running.basis.clone(), outcome)),
                        Err(e) => self.error = e,
                    }
                    break;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.error = "the optimiser stopped unexpectedly".into();
                    break;
                }
            }
        }
        self.running = None;
    }

    fn start(&mut self, ctx: &egui::Context, template: Template, antenna: Antenna, freq_mhz: f64) {
        let variables: Vec<usize> = (0..self.vary.len()).filter(|&i| self.vary[i]).collect();
        let basis = fingerprint(&template, &antenna, freq_mhz);
        let (goals, stop) = (self.goals, Arc::new(AtomicBool::new(false)));
        let (send, messages) = channel();
        let (flag, ctx) = (stop.clone(), ctx.clone());
        self.error.clear();
        self.found = None;
        std::thread::spawn(move || {
            let engine = nec::default_engine();
            let problem = Problem {
                engine: &engine,
                start: template,
                variables,
                goals,
                freq_mhz,
            };
            // only the wires depend on the template; the rest is the antenna as it stands
            let build = |t: &Template| {
                let mut built = t.build(antenna.ground, antenna.wire_conductivity_s_m);
                built.loads = antenna.loads.clone();
                built.feed.impedance_ratio = antenna.feed.impedance_ratio;
                built
            };
            let result = opt::optimise(&problem, build, |trial, _| {
                // a closed channel means the app has moved on: stop too
                let heard = send.send(Message::Progress(trial)).is_ok();
                ctx.request_repaint();
                heard && !flag.load(Ordering::Relaxed)
            });
            if send.send(Message::Done(Box::new(result))).is_ok() {
                ctx.request_repaint();
            }
        });
        self.running = Some(Running {
            messages,
            stop,
            trial: 0,
            basis,
        });
    }

    fn choices(&mut self, ui: &mut Ui, template: &mut Template) {
        if self.kind != Some(template.kind()) {
            self.kind = Some(template.kind());
            let tuning = template.tuning_lengths();
            let count = template.lengths_mut().len();
            self.vary = (0..count).map(|i| tuning.contains(&i)).collect();
            self.found = None;
        }
        ui.label("Goals");
        ui.checkbox(&mut self.goals.resonance, "Resonance (no reactance)");
        ui.checkbox(&mut self.goals.swr, "Low SWR");
        ui.checkbox(&mut self.goals.gain, "Gain towards azimuth 0°");
        ui.checkbox(&mut self.goals.front_to_back, "Front to back");
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.use_band, "Gain between");
            ui.add(
                egui::DragValue::new(&mut self.band.0)
                    .range(0.0..=90.0)
                    .speed(1.0)
                    .suffix("°"),
            );
            ui.label("and");
            ui.add(
                egui::DragValue::new(&mut self.band.1)
                    .range(0.0..=90.0)
                    .speed(1.0)
                    .suffix("°"),
            );
        })
        .response
        .on_hover_text("Average gain across these elevations: 5-20° for DX, 60-90° for NVIS");
        self.goals.takeoff = None;
        if self.use_band {
            match Takeoff::new(self.band.0, self.band.1) {
                Ok(t) => self.goals.takeoff = Some(t),
                Err(e) => {
                    ui.colored_label(ui.visuals().warn_fg_color, e);
                }
            }
        }
        ui.weak("SWR is never allowed past 3, or where it started.");
        ui.label("May change, up to 25% either way");
        for ((label, _), vary) in template.lengths_mut().into_iter().zip(&mut self.vary) {
            ui.checkbox(vary, label);
        }
    }
}

fn describe(ui: &mut Ui, label: &str, m: &Metrics) {
    let band = m.takeoff_dbi.map_or(String::new(), |g| {
        format!("\n  {g:+.2} dBi across the band")
    });
    ui.monospace(format!(
        "{label}\n  SWR {:.2}, X {:+.0} Ω\n  {:+.2} dBi, F/B {:.1} dB{band}",
        m.swr, m.x_ohm, m.gain_dbi, m.front_to_back_db
    ));
}

/// The result, with buttons to take it or not. Returns the template to adopt.
fn offer(ui: &mut Ui, found: &mut Option<(String, Outcome)>, basis: &str) -> Option<Template> {
    let (from, outcome) = found.as_ref()?;
    let current = from == basis;
    describe(ui, "before", &outcome.before);
    describe(ui, "after", &outcome.after);
    ui.weak(format!(
        "{} trials; gain judged at {:.0}° elevation",
        outcome.trials, outcome.elevation_deg
    ));
    if outcome.after.takeoff_dbi.is_some() {
        ui.weak(format!(
            "Band judged towards azimuth {:.0}°, the starting design's strongest direction",
            outcome.azimuth_deg
        ));
    }
    if !outcome.settled {
        ui.weak("Stopped before settling: this is the best seen.");
    }
    if !current {
        ui.weak("The antenna has changed since; run again to apply.");
    }
    let mut adopt = None;
    let mut discard = false;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(current, egui::Button::new("Apply"))
            .clicked()
        {
            adopt = Some(outcome.template.clone());
        }
        discard = ui.button("Discard").clicked();
    });
    if adopt.is_some() || discard {
        *found = None;
    }
    adopt
}

/// True if a result was applied to the antenna.
pub fn show(app: &mut App, ui: &mut Ui) -> bool {
    let antenna = app.antenna();
    let freq_mhz = app.freq_mhz;
    let Source::Template(template) = &mut app.source else {
        return false;
    };
    let optimiser = &mut app.optimiser;
    let basis = fingerprint(template, &antenna, freq_mhz);
    if optimiser.running.is_none() {
        optimiser.choices(ui, template);
    }
    optimiser.poll();
    if let Some(running) = &optimiser.running {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!("trial {}", running.trial));
        });
        if ui.button("Stop").clicked() {
            running.stop.store(true, Ordering::Relaxed);
        }
    } else {
        let ready = optimiser.goals.any() && optimiser.vary.contains(&true);
        if ui
            .add_enabled(ready, egui::Button::new("Optimise"))
            .clicked()
        {
            optimiser.start(ui.ctx(), template.clone(), antenna, freq_mhz);
        }
    }
    if !optimiser.error.is_empty() {
        ui.colored_label(egui::Color32::from_rgb(230, 80, 70), &optimiser.error);
    }
    if let Some(better) = offer(ui, &mut optimiser.found, &basis) {
        *template = better;
        return true;
    }
    false
}

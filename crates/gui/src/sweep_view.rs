//! SWR against frequency.

use crate::compare::Kept;
use crate::worker::Job;
use egui::Ui;
use egui_plot::{Legend, Line, Plot, PlotPoints, VLine};
use model::{Antenna, MeasuredAt};
use nec::FreqResult;

/// SWR above this is drawn at the top edge.
const SWR_CEILING: f64 = 10.0;

/// A sweep read from an analyser's .s1p file, and where the analyser was connected.
pub struct Analyser {
    pub path: String,
    pub at: MeasuredAt,
    pub sweep: Option<rf::vna::Sweep>,
    pub note: String,
}

impl Default for Analyser {
    fn default() -> Self {
        Analyser {
            path: String::new(),
            at: MeasuredAt::Antenna,
            sweep: None,
            note: String::new(),
        }
    }
}

impl Analyser {
    fn load(&mut self) {
        let read = std::fs::read_to_string(self.path.trim())
            .map_err(|e| e.to_string())
            .and_then(|t| rf::vna::Sweep::from_touchstone(&t));
        match read {
            Ok(s) => {
                let (lo, hi) = s.range_mhz();
                let (f, swr) = s.lowest_swr(rf::vna::REFERENCE_OHM);
                self.note = format!(
                    "{} points, {lo:.3}-{hi:.3} MHz; lowest SWR {swr:.2} at {f:.3} MHz",
                    s.points.len()
                );
                self.sweep = Some(s);
            }
            Err(e) => {
                self.note = format!("cannot read: {e}");
                self.sweep = None;
            }
        }
    }

    /// The path field, connection point and buttons.
    pub fn controls(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Analyser sweep (.s1p)");
            ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(220.0));
            if ui.button("Load").clicked() {
                self.load();
            }
            if self.sweep.is_some() && ui.button("Clear").clicked() {
                self.sweep = None;
                self.note.clear();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Measured at");
            ui.selectable_value(&mut self.at, MeasuredAt::Antenna, "the antenna");
            ui.selectable_value(&mut self.at, MeasuredAt::Radio, "the radio end of the coax");
        });
        if !self.note.is_empty() {
            ui.weak(&self.note);
        }
    }
}

pub fn show(
    ui: &mut Ui,
    sweep: &[FreqResult],
    antenna: &Antenna,
    job: &Job,
    kept: Option<&Kept>,
    analyser: &Analyser,
) {
    let measured: Vec<[f64; 2]> = analyser.sweep.as_ref().map_or_else(Vec::new, |s| {
        s.points
            .iter()
            .map(|p| [p.freq_mhz, p.swr(rf::vna::REFERENCE_OHM).min(SWR_CEILING)])
            .collect()
    });
    let radio_without_coax =
        analyser.sweep.is_some() && analyser.at == MeasuredAt::Radio && antenna.feedline.is_none();
    let kept_points: Vec<[f64; 2]> = kept.map_or_else(Vec::new, |k| {
        let reference = k.antenna.feed.reference_ohm();
        let point = |r: &FreqResult| [r.freq_mhz, r.feed.swr(reference).min(SWR_CEILING)];
        k.sweep.iter().map(point).collect()
    });
    let reference_ohm = antenna.feed.reference_ohm();
    let freq_mhz = job.freq_mhz;
    let points: Vec<[f64; 2]> = sweep
        .iter()
        .map(|r| [r.freq_mhz, r.feed.swr(reference_ohm).min(SWR_CEILING)])
        .collect();
    let at_radio: Vec<[f64; 2]> = sweep
        .iter()
        .filter_map(|r| {
            let z = rf::Complex64::new(r.feed.r_ohm, r.feed.x_ohm);
            let seen = rf::impedance_at_radio(antenna, r.freq_mhz, z)?;
            Some([r.freq_mhz, rf::swr(seen, 50.0).min(SWR_CEILING)])
        })
        .collect();
    let lowest = sweep
        .iter()
        .map(|r| (r.feed.swr(reference_ohm), r.freq_mhz))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((swr, at_mhz)) = lowest {
        ui.label(format!(
            "Lowest SWR at the antenna: {swr:.2} at {at_mhz:.3} MHz"
        ));
    }
    if radio_without_coax {
        ui.weak("Measured at the radio, but the design has no coax: compare with care.");
    }
    // a new range gets a new id, so an old zoom cannot hide the curve
    Plot::new(("swr", freq_mhz.to_bits(), job.span.to_bits()))
        .height((ui.available_height() - 4.0).max(120.0))
        .include_y(1.0)
        .include_y(3.0)
        .x_axis_label("MHz")
        .y_axis_label("SWR")
        .allow_scroll(false)
        .legend(Legend::default())
        .show(ui, |plot| {
            plot.line(Line::new(
                "at the antenna (simulated)",
                PlotPoints::from(points),
            ));
            if !at_radio.is_empty() {
                plot.line(Line::new(
                    "radio end of coax (simulated)",
                    PlotPoints::from(at_radio),
                ));
            }
            if !kept_points.is_empty() {
                plot.line(Line::new(
                    "kept, at its antenna",
                    PlotPoints::from(kept_points),
                ));
            }
            if !measured.is_empty() {
                let label = match analyser.at {
                    MeasuredAt::Antenna => "measured, at the antenna",
                    MeasuredAt::Radio => "measured, at the radio",
                };
                plot.line(Line::new(label, PlotPoints::from(measured)));
            }
            plot.vline(VLine::new("frequency", freq_mhz));
        });
}

//! SWR against frequency.

use crate::compare::Kept;
use crate::worker::Job;
use egui::Ui;
use egui_plot::{Legend, Line, Plot, PlotPoints, VLine};
use model::Antenna;
use nec::FreqResult;

/// SWR above this is drawn at the top edge.
const SWR_CEILING: f64 = 10.0;

pub fn show(ui: &mut Ui, sweep: &[FreqResult], antenna: &Antenna, job: &Job, kept: Option<&Kept>) {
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
            plot.vline(VLine::new("frequency", freq_mhz));
        });
}

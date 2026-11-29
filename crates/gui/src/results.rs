//! Numbers on the right; wire preview, pattern cuts and SWR in the middle.

use crate::app::App;
use crate::budget_view;
use crate::polar::Polar;
use crate::preview;
use crate::worker::{Analysis, Job};
use egui::{Color32, RichText, Ui};
use egui_plot::{Legend, Line, Plot, PlotPoints, VLine};
use model::{Antenna, Severity};
use nec::FreqResult;

const BAD: Color32 = Color32::from_rgb(230, 80, 70);
const CARE: Color32 = Color32::from_rgb(220, 170, 40);
/// Space kept for the SWR plot.
const SWR_HEIGHT: f32 = 250.0;
/// SWR above this is drawn at the top edge.
const SWR_CEILING: f64 = 10.0;

fn row(ui: &mut Ui, label: &str, value: String, trusted: bool) {
    ui.label(label);
    let text = RichText::new(value).monospace();
    ui.label(if trusted { text } else { text.color(CARE) });
    ui.end_row();
}

fn table(ui: &mut Ui, analysis: &Analysis, reference_ohm: f64) {
    let c = &analysis.convergence;
    let (r, z_ok, p_ok) = (&c.fine, c.impedance_ok(), c.pattern_ok());
    egui::Grid::new("numbers").num_columns(2).show(ui, |ui| {
        let z = format!("{:.1} {:+.1}j Ω", r.feed.r_ohm, r.feed.x_ohm);
        row(ui, "Feed impedance", z, z_ok);
        let swr = format!("{:.2} at {reference_ohm:.0} Ω", r.feed.swr(reference_ohm));
        row(ui, "SWR", swr, z_ok);
        if let Some(p) = r.peak() {
            row(ui, "Peak gain", format!("{:+.2} dBi", p.gain_dbi), p_ok);
            row(
                ui,
                "at elevation",
                format!("{:.0}°", 90.0 - p.theta_deg),
                p_ok,
            );
            row(ui, "at azimuth", format!("{:.0}°", p.phi_deg % 360.0), p_ok);
        }
    });
    if !z_ok {
        let moved = 100.0 * c.impedance_change();
        let why =
            format!("Impedance and SWR moved {moved:.0}% on a finer mesh: do not rely on them.");
        ui.colored_label(CARE, why);
    }
    if !p_ok {
        ui.colored_label(CARE, "Pattern figures have not converged either.");
    }
    if (analysis.gain_test - 1.0).abs() > 0.05 {
        let why = format!(
            "Average gain test {:.3}: model is suspect.",
            analysis.gain_test
        );
        ui.colored_label(BAD, why);
    }
}

pub fn numbers(app: &mut App, ui: &mut Ui) {
    ui.heading("Results");
    if app.worker_dead {
        ui.colored_label(BAD, "The solver thread has stopped. Restart the app.");
        return;
    }
    let Some(outcome) = &app.outcome else {
        ui.spinner();
        return;
    };
    if outcome.serial != app.wanted {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("computing, values below are old");
        });
    }
    for issue in &outcome.issues {
        let colour = match issue.severity {
            Severity::Error => BAD,
            Severity::Warning => CARE,
        };
        ui.colored_label(colour, issue.to_string());
    }
    match &outcome.analysis {
        Ok(analysis) => {
            // the station may have been edited since: it is applied afresh
            let mut solved = outcome.job.antenna.clone();
            app.station.apply(&mut solved);
            table(ui, analysis, solved.feed.reference_ohm());
            ui.separator();
            if outcome.serial == app.wanted {
                budget_view::show(ui, &solved, analysis, app.station.power_w);
            } else {
                ui.weak("Power budget follows when the new solve is done.");
            }
        }
        Err(e) => {
            ui.colored_label(BAD, e);
        }
    }
}

fn patterns(ui: &mut Ui, r: &FreqResult, grounded: bool) {
    let (Some(peak), Some((theta, phi))) = (r.peak(), r.cut_angles()) else {
        return;
    };
    // leave room below for the SWR plot
    let tallest = ui.available_height() - SWR_HEIGHT - 40.0;
    let size = (ui.available_width() / 2.0 - 8.0)
        .min(tallest)
        .clamp(180.0, 340.0);
    let azimuth = r.azimuth_cut(theta);
    let mut elevation = r.elevation_cut(phi);
    // in free space the cut is a full circle (-90..270): join its ends
    if let Some(&first) = elevation.first().filter(|_| !grounded) {
        elevation.push(first);
    }
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.label(format!("Azimuth at {:.0}° elevation", 90.0 - theta));
            let plot = Polar {
                points: &azimuth,
                max_dbi: peak.gain_dbi,
                half: false,
                labels: ["x", "y", "-x"],
            };
            plot.show(ui, size);
        });
        ui.vertical(|ui| {
            ui.label(format!("Elevation through azimuth {:.0}°", phi % 360.0));
            let plot = Polar {
                points: &elevation,
                max_dbi: peak.gain_dbi,
                half: grounded,
                labels: ["front", "up", "back"],
            };
            plot.show(ui, size);
        });
    });
}

fn swr_plot(ui: &mut Ui, sweep: &[FreqResult], antenna: &Antenna, job: &Job) {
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
            let swr = rf::swr_at_radio(antenna, r.freq_mhz, z)?;
            Some([r.freq_mhz, swr.min(SWR_CEILING)])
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
                    "at the radio (simulated)",
                    PlotPoints::from(at_radio),
                ));
            }
            plot.vline(VLine::new("frequency", freq_mhz));
        });
}

pub fn plots(app: &mut App, ui: &mut Ui) {
    let antenna = app.antenna();
    // its own resizable panel, so the view can be given as much room as wanted
    let tallest = (ui.available_height() - 200.0).max(200.0);
    egui::Panel::top("preview")
        .resizable(true)
        .default_size(280.0)
        .size_range(160.0..=tallest)
        .show(ui, |ui| preview::show(ui, &antenna, &mut app.view));
    let Some(outcome) = &app.outcome else { return };
    let Ok(analysis) = &outcome.analysis else {
        return;
    };
    let solved = &outcome.job.antenna;
    patterns(ui, &analysis.convergence.fine, solved.is_grounded());
    ui.separator();
    match &analysis.sweep {
        Ok(sweep) => {
            if !analysis.convergence.impedance_ok() {
                ui.colored_label(CARE, "SWR curve: impedance not converged.");
            }
            let mut described = solved.clone();
            // a new station must not be laid over the previous antenna's sweep
            if outcome.serial == app.wanted {
                app.station.apply(&mut described);
            }
            swr_plot(ui, sweep, &described, &outcome.job);
        }
        Err(e) => {
            ui.colored_label(BAD, format!("no sweep: {e}"));
        }
    }
}

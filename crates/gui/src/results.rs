//! Numbers on the right; wire preview, pattern cuts and SWR in the middle.

use crate::app::App;
use crate::budget_view;
use crate::polar::Polar;
use crate::preview;
use crate::worker::Analysis;
use crate::{smith, sweep_view};
use egui::{Color32, RichText, Ui};
use model::Severity;
use nec::FreqResult;

const BAD: Color32 = Color32::from_rgb(230, 80, 70);
const CARE: Color32 = Color32::from_rgb(220, 170, 40);
/// Space kept for the SWR plot or Smith chart.
const SWR_HEIGHT: f32 = 250.0;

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

pub fn plots(app: &mut App, ui: &mut Ui) {
    let antenna = app.antenna();
    // overlays only for the antenna as it is now, never a stale solution
    let solved = app
        .outcome
        .as_ref()
        .filter(|o| o.serial == app.wanted)
        .and_then(|o| Some((&o.job.antenna, &o.analysis.as_ref().ok()?.convergence.fine)));
    let (view, layers) = (&mut app.view, &mut app.layers);
    if layers.large {
        preview::show(ui, &antenna, solved, view, layers);
        return;
    }
    // its own resizable panel, so the view can be given as much room as wanted
    let tallest = (ui.available_height() - 200.0).max(200.0);
    egui::Panel::top("preview")
        .resizable(true)
        .default_size(300.0)
        .size_range(160.0..=tallest)
        .show(ui, |ui| preview::show(ui, &antenna, solved, view, layers));
    let Some(outcome) = &app.outcome else { return };
    let Ok(analysis) = &outcome.analysis else {
        return;
    };
    let solved = &outcome.job.antenna;
    patterns(ui, &analysis.convergence.fine, solved.is_grounded());
    ui.separator();
    let mut described = solved.clone();
    // a new station must not be laid over the previous antenna's sweep
    if outcome.serial == app.wanted {
        app.station.apply(&mut described);
    }
    ui.horizontal(|ui| {
        ui.selectable_value(&mut app.show_smith, false, "SWR");
        ui.selectable_value(&mut app.show_smith, true, "Smith chart");
    });
    match &analysis.sweep {
        Ok(sweep) => {
            if !analysis.convergence.impedance_ok() {
                ui.colored_label(
                    CARE,
                    "Impedance has not converged: treat this curve with care.",
                );
            }
            if app.show_smith {
                smith::show(ui, sweep, &described, outcome.job.freq_mhz);
            } else {
                sweep_view::show(ui, sweep, &described, &outcome.job);
            }
        }
        Err(e) => {
            ui.colored_label(BAD, format!("no sweep: {e}"));
        }
    }
}

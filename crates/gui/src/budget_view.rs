//! The power budget: where the transmitter's watts go.

use crate::worker::Analysis;
use egui::{Color32, ProgressBar, Ui};
use model::Antenna;

const LOST: Color32 = Color32::from_rgb(150, 80, 60);
const RADIATED: Color32 = Color32::from_rgb(60, 130, 80);
const CARE: Color32 = Color32::from_rgb(220, 170, 40);
const BAD: Color32 = Color32::from_rgb(230, 80, 70);

fn bar(ui: &mut Ui, name: &str, watts: f64, total: f64, colour: Color32) {
    let share = watts / total;
    let text = format!("{name}: {watts:.1} W ({:.0}%)", 100.0 * share);
    ui.add(ProgressBar::new(share as f32).fill(colour).text(text));
}

pub fn show(ui: &mut Ui, a: &Antenna, analysis: &Analysis, power_w: f64) {
    ui.heading("Power budget");
    let c = &analysis.convergence;
    let Some(losses) = c.fine.losses() else {
        ui.colored_label(BAD, "the engine gave no pattern to work from");
        return;
    };
    let simulated = rf::Complex64::new(c.fine.feed.r_ohm, c.fine.feed.x_ohm);
    let shares = rf::Shares {
        conductors: losses.conductors,
        ground: losses.ground,
        far_field: losses.far_field,
    };
    let p = match rf::predict(a, c.fine.freq_mhz, simulated, shares, power_w) {
        Ok(p) => p,
        Err(e) => {
            ui.colored_label(BAD, e);
            return;
        }
    };
    let b = &p.budget;
    ui.label(format!("{power_w:.0} W from the transmitter"));
    for stage in b.losses.iter().filter(|s| s.watts > 0.0005 * power_w) {
        bar(ui, stage.name, stage.watts, power_w, LOST);
    }
    bar(ui, "Far field", b.far_field_w, power_w, RADIATED);
    if let Some(network) = &b.network {
        let left = rf::swr(network.input, 50.0);
        ui.label(format!("After the tuner: SWR {left:.2}"));
        if network.elements.is_empty() {
            ui.label("No tuner components needed: already matched.");
        } else {
            ui.label("Tuner settings, load side first:");
        }
        for e in &network.elements {
            let place = if e.series { "series" } else { "shunt" };
            let part = match e.part {
                rf::Part::InductorUh(v) => format!("{v:.2} µH"),
                rf::Part::CapacitorPf(v) => format!("{v:.0} pF"),
            };
            ui.monospace(format!("  {place:<6} {part}"));
        }
    }
    if !c.pattern_ok() {
        ui.colored_label(CARE, "Wire and ground figures have not converged.");
    }
    if a.feedline.is_some() {
        ui.label(format!(
            "Radio end of coax: {:.1} {:+.1}j Ω, SWR {:.2}",
            b.at_radio.re, b.at_radio.im, b.swr_at_radio
        ));
    }
    if p.used_measurement {
        ui.label("Coax and SWR figures use your reading.");
    } else if a.feedline.is_some() && !c.impedance_ok() {
        let why = "Coax loss and SWR rest on an impedance that has not converged. \
                   A measured value would settle them.";
        ui.colored_label(CARE, why);
    }
    for note in &p.notes {
        ui.weak(note);
    }
}

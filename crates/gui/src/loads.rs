//! Editor for coils, traps and other lumped parts in the wires.

use egui::{CollapsingHeader, ComboBox, DragValue, Ui};
use model::{Antenna, Load};

const DEFAULT_COIL_UH: f64 = 5.0;
const DEFAULT_COIL_Q: f64 = 200.0;

/// Capacitance that resonates with `l_uh` at `freq_mhz`, in pF.
fn resonating_pf(l_uh: f64, freq_mhz: f64) -> f64 {
    let omega = std::f64::consts::TAU * freq_mhz * 1e6;
    1e12 / (omega * omega * l_uh * 1e-6)
}

fn resonance_mhz(l_uh: f64, c_pf: f64) -> Option<f64> {
    (l_uh > 0.0 && c_pf > 0.0)
        .then(|| 1e-6 / (std::f64::consts::TAU * (l_uh * 1e-6 * c_pf * 1e-12).sqrt()))
}

fn new_load(a: &Antenna, trap_at_mhz: Option<f64>) -> Load {
    Load {
        wire: a.feed.wire.clone(),
        at: 0.25,
        r_ohm: 0.0,
        l_uh: DEFAULT_COIL_UH,
        c_pf: trap_at_mhz.map_or(0.0, |f| resonating_pf(DEFAULT_COIL_UH, f)),
        parallel: trap_at_mhz.is_some(),
        q: Some(DEFAULT_COIL_Q),
    }
}

fn name_of(load: &Load) -> &'static str {
    match (load.parallel, load.l_uh > 0.0) {
        (true, true) => "Trap",
        (false, true) => "Coil",
        _ => "Load",
    }
}

fn row(ui: &mut Ui, label: &str, drag: DragValue<'_>) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(drag.clamp_existing_to_range(false)).changed()
    })
    .inner
}

fn edit(ui: &mut Ui, a: &Antenna, load: &mut Load) -> bool {
    let mut changed = false;
    ComboBox::from_id_salt("wire")
        .selected_text(load.wire.clone())
        .show_ui(ui, |ui| {
            for w in &a.wires {
                let value = w.name.clone();
                changed |= ui
                    .selectable_value(&mut load.wire, value, &w.name)
                    .changed();
            }
        });
    let mut percent = load.at * 100.0;
    let along = DragValue::new(&mut percent)
        .speed(0.5)
        .range(0.0..=100.0)
        .suffix(" % along");
    if row(ui, "Position", along) {
        load.at = percent / 100.0;
        changed = true;
    }
    let inductance = DragValue::new(&mut load.l_uh)
        .speed(0.05)
        .range(0.0..=10_000.0)
        .suffix(" µH");
    changed |= row(ui, "L", inductance);
    // always there, or a capacitor dragged to zero could not be brought back
    {
        let capacitance = DragValue::new(&mut load.c_pf)
            .speed(0.2)
            .range(0.0..=100_000.0)
            .suffix(" pF");
        changed |= row(ui, "C", capacitance);
    }
    if let Some(q) = &mut load.q {
        changed |= row(ui, "Coil Q", DragValue::new(q).range(5.0..=2000.0));
    }
    // Q only sets the resistance when there is a coil for it to belong to
    if load.q.is_none() || load.l_uh == 0.0 {
        let resistance = DragValue::new(&mut load.r_ohm)
            .speed(0.5)
            .range(0.0..=100_000.0)
            .suffix(" Ω");
        changed |= row(ui, "R", resistance);
    }
    if let Some(f) = resonance_mhz(load.l_uh, load.c_pf).filter(|_| load.parallel) {
        ui.weak(format!("resonant at {f:.3} MHz"));
    }
    changed
}

/// True if anything changed.
pub fn show(ui: &mut Ui, a: &Antenna, loads: &mut Vec<Load>, freq_mhz: f64) -> bool {
    let mut changed = false;
    ui.heading("Coils and traps");
    let mut remove = None;
    for (i, load) in loads.iter_mut().enumerate() {
        let title = format!("{} {}", name_of(load), i + 1);
        CollapsingHeader::new(title)
            .id_salt(("load", i))
            .default_open(true)
            .show(ui, |ui| {
                changed |= edit(ui, a, load);
                if ui.button("Remove").clicked() {
                    remove = Some(i);
                }
            });
    }
    if let Some(i) = remove {
        loads.remove(i);
        changed = true;
    }
    ui.horizontal(|ui| {
        if ui.button("+ Coil").clicked() {
            loads.push(new_load(a, None));
            changed = true;
        }
        if ui.button("+ Trap for this frequency").clicked() {
            loads.push(new_load(a, Some(freq_mhz)));
            changed = true;
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_trap_is_resonant_where_asked() {
        let c = resonating_pf(5.0, 14.2);
        assert!((resonance_mhz(5.0, c).unwrap() - 14.2).abs() < 1e-9);
        assert!(resonance_mhz(5.0, 0.0).is_none());
    }
}

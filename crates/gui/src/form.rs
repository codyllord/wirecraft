//! The left panel: what antenna, at what frequency, over what.

use crate::app::{App, Source};
use crate::{loads, optimise};
use egui::{ComboBox, DragValue, Ui};
use model::{Field, Ground, Kind, Template};

/// A half wave at the lowest frequency is about 1.5 km.
const MAX_LENGTH_M: f64 = 100_000.0;
pub const COPPER_S_M: f64 = 5.8e7;

/// Name, permittivity and conductivity (S/m) of common soils.
const SOILS: [(&str, f64, f64); 3] = [
    ("Poor ground", 5.0, 0.001),
    ("Average ground", 13.0, 0.005),
    ("Good ground", 20.0, 0.03),
];

pub fn ground_label(ground: Ground) -> &'static str {
    match ground {
        Ground::Free {} => "Free space",
        Ground::Perfect {} => "Perfect ground",
        Ground::Real {
            permittivity,
            conductivity_s_m,
        } => SOILS
            .iter()
            .find(|s| (s.1, s.2) == (permittivity, conductivity_s_m))
            .map_or("Custom ground", |s| s.0),
    }
}

pub fn average_ground() -> Ground {
    Ground::Real {
        permittivity: SOILS[1].1,
        conductivity_s_m: SOILS[1].2,
    }
}

fn ground_picker(ui: &mut Ui, ground: &mut Ground) -> bool {
    let before = ground_label(*ground);
    let soils = SOILS
        .iter()
        .map(|&(_, permittivity, conductivity_s_m)| Ground::Real {
            permittivity,
            conductivity_s_m,
        });
    let mut changed = false;
    ComboBox::from_id_salt("ground")
        .selected_text(before)
        .show_ui(ui, |ui| {
            for choice in [Ground::Free {}, Ground::Perfect {}]
                .into_iter()
                .chain(soils)
            {
                let label = ground_label(choice);
                if ui.selectable_label(label == before, label).clicked() {
                    *ground = choice;
                    changed = true;
                }
            }
        });
    changed
}

fn dimensions(ui: &mut Ui, template: &mut Template) -> bool {
    let mut changed = false;
    egui::Grid::new("dimensions").num_columns(2).show(ui, |ui| {
        for field in template.fields() {
            changed |= match field {
                Field::Metres(label, v) => {
                    ui.label(label);
                    let speed = (*v * 0.002).max(0.001);
                    let drag = DragValue::new(v).speed(speed).range(0.0..=MAX_LENGTH_M);
                    ui.add(drag.suffix(" m").max_decimals(3)).changed()
                }
                Field::Millimetres(label, v) => {
                    ui.label(label);
                    let drag = DragValue::new(v).speed(0.05).range(0.05..=200.0);
                    ui.add(drag.suffix(" mm")).changed()
                }
                Field::Count(label, n) => {
                    ui.label(label);
                    ui.add(DragValue::new(n).range(1..=32)).changed()
                }
            };
            ui.end_row();
        }
    });
    changed
}

/// Dimensions for a template, or the wire editor for anything else.
fn antenna_section(app: &mut App, ui: &mut Ui) -> bool {
    let mut changed = false;
    let mut edit_wires = None;
    match &mut app.source {
        Source::Template(t) => {
            if ui.button("Resize for this frequency").clicked() {
                *t = Template::sized(t.kind(), app.freq_mhz);
                changed = true;
            }
            ui.separator();
            changed |= dimensions(ui, t);
            t.constrain();
            if ui.button("Edit wires").clicked() {
                edit_wires = Some(());
            }
            ui.separator();
            changed |= ground_picker(ui, &mut app.ground);
            changed |= ui
                .checkbox(&mut app.copper, "Copper wire (else lossless)")
                .changed();
        }
        Source::Custom(a) => {
            changed |= ground_picker(ui, &mut a.ground);
            let mut copper = a.wire_conductivity_s_m.is_some();
            if ui
                .checkbox(&mut copper, "Copper wire (else lossless)")
                .changed()
            {
                a.wire_conductivity_s_m = copper.then_some(COPPER_S_M);
                changed = true;
            }
        }
    }
    if edit_wires.is_some() {
        app.use_custom(app.antenna());
        app.file_note.clear();
        changed = true;
    }
    changed |= wire_editor(app, ui);
    changed
}

fn wire_editor(app: &mut App, ui: &mut Ui) -> bool {
    if !matches!(app.source, Source::Custom(_)) {
        return false;
    }
    ui.separator();
    let mut step = None;
    ui.horizontal(|ui| {
        let undo = egui::Button::new("Undo");
        if ui.add_enabled(app.history.can_undo(), undo).clicked() {
            step = Some(false);
        }
        let redo = egui::Button::new("Redo");
        if ui.add_enabled(app.history.can_redo(), redo).clicked() {
            step = Some(true);
        }
    });
    if let Some(redo) = step {
        app.step_history(redo);
    }
    match &mut app.source {
        Source::Custom(a) => app.editor.show(ui, a, &mut app.loads),
        Source::Template(_) => false,
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let mut changed = false;
    ui.heading("Antenna");
    let current = match &app.source {
        Source::Template(t) => t.kind().label().to_string(),
        Source::Custom(a) => a.name.clone(),
    };
    ComboBox::from_id_salt("template")
        .selected_text(current)
        .width(200.0)
        .show_ui(ui, |ui| {
            for kind in Kind::ALL {
                if ui.button(kind.label()).clicked() {
                    app.use_template(kind);
                    changed = true;
                }
            }
        });
    ui.horizontal(|ui| {
        ui.label("Frequency");
        let speed = app.freq_mhz * 0.0005;
        let drag = DragValue::new(&mut app.freq_mhz)
            .speed(speed)
            .range(0.1..=3000.0)
            .max_decimals(4);
        changed |= ui.add(drag.suffix(" MHz")).changed();
    });
    if app.aside.is_some() && ui.button("Back to my edited antenna").clicked() {
        app.restore_aside();
        changed = true;
    }
    changed |= antenna_section(app, ui);
    ui.separator();
    let mut percent = app.span * 100.0;
    ui.horizontal(|ui| {
        ui.label("SWR sweep ±");
        let drag = DragValue::new(&mut percent).speed(0.1).range(0.5..=50.0);
        changed |= ui.add(drag.suffix(" %")).changed();
    });
    app.span = percent / 100.0;
    if matches!(app.source, Source::Template(_)) {
        ui.separator();
        egui::CollapsingHeader::new("Optimise").show(ui, |ui| changed |= optimise::show(app, ui));
    }
    ui.separator();
    changed |= loads::show(ui, &app.antenna(), &mut app.loads, app.freq_mhz);
    ui.separator();
    // affects only the budget, so nothing needs solving again
    app.station.show(ui, app.freq_mhz);
    ui.separator();
    ui.label("Project file (.toml) or NEC deck (.nec)");
    ui.text_edit_singleline(&mut app.path);
    ui.horizontal(|ui| {
        if ui.button("Open").clicked() {
            changed |= app.open();
        }
        if ui.button("Save").clicked() {
            app.save();
        }
        if ui.button("Export .nec").clicked() {
            app.export();
        }
    });
    if !app.file_note.is_empty() {
        ui.label(&app.file_note);
    }
    if changed {
        app.recompute();
    }
}

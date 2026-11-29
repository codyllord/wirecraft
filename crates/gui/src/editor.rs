//! The wire editor panel, for antennas that are not (or no longer) templates.

use crate::edit;
use egui::{ComboBox, DragValue, Ui};
use model::{Antenna, Load};

/// The editor's own state, apart from the antenna.
#[derive(Default)]
pub struct Editor {
    pub selected: usize,
    /// Name being typed for the selected wire.
    name: String,
    naming: Option<usize>,
}

fn coordinates(ui: &mut Ui, label: &str, p: &mut [f64; 3]) -> bool {
    ui.label(label);
    ui.horizontal(|ui| {
        let mut changed = false;
        for (axis, value) in ["x ", "y ", "z "].into_iter().zip(p) {
            let drag = DragValue::new(value)
                .speed(0.02)
                .max_decimals(6) // enough that clicking in and out cannot move a junction
                .prefix(axis);
            changed |= ui.add(drag).changed();
        }
        changed
    })
    .inner
}

/// "Move this end to ..." for joining wires exactly.
fn snap(ui: &mut Ui, id: &str, ends: &[(String, [f64; 3])], p: &mut [f64; 3]) -> bool {
    let mut changed = false;
    ComboBox::from_id_salt(id)
        .selected_text("join to…")
        .show_ui(ui, |ui| {
            for (label, at) in ends {
                if ui.selectable_label(p == at, label).clicked() {
                    *p = *at;
                    changed = true;
                }
            }
        });
    changed
}

impl Editor {
    fn list(&mut self, ui: &mut Ui, a: &Antenna) {
        for (i, w) in a.wires.iter().enumerate() {
            let fed = if w.name == a.feed.wire {
                "  (feed)"
            } else {
                ""
            };
            let label = format!("{}  {:.3} m{fed}", w.name, w.length_m());
            ui.selectable_value(&mut self.selected, i, label);
        }
    }

    /// Drop the typed name without applying it (after undo or redo).
    pub fn forget_name(&mut self) {
        self.naming = None;
    }

    /// Apply a name still being typed, before the box is pointed at something else.
    fn commit_name(&mut self, a: &mut Antenna, loads: &mut [Load]) -> bool {
        match self.naming {
            Some(i) if i < a.wires.len() && a.wires[i].name != self.name => {
                edit::rename(a, loads, i, &self.name)
            }
            _ => false,
        }
    }

    fn segments(ui: &mut Ui, w: &mut model::Wire) -> bool {
        let mut automatic = w.segments.is_none();
        let mut changed = ui
            .checkbox(&mut automatic, "Segments follow frequency")
            .changed();
        if changed {
            w.segments = (!automatic).then_some(21);
        }
        if let Some(n) = &mut w.segments {
            ui.horizontal(|ui| {
                ui.label("Segments");
                changed |= ui.add(DragValue::new(n).range(1..=2000)).changed();
            });
        }
        changed
    }

    fn selected_wire(&mut self, ui: &mut Ui, a: &mut Antenna, loads: &mut [Load]) -> bool {
        let i = self.selected;
        let mut changed = false;
        if self.naming != Some(i) {
            changed |= self.commit_name(a, loads);
            self.naming = Some(i);
            self.name = a.wires[i].name.clone();
        }
        ui.horizontal(|ui| {
            ui.label("Name");
            let typed = ui.text_edit_singleline(&mut self.name);
            if typed.lost_focus() {
                changed |= edit::rename(a, loads, i, &self.name);
                self.name = a.wires[i].name.clone();
            }
        });
        let ends = edit::other_ends(a, i);
        let w = &mut a.wires[i];
        changed |= coordinates(ui, "Start", &mut w.start);
        changed |= snap(ui, "snap start", &ends, &mut w.start);
        changed |= coordinates(ui, "End", &mut w.end);
        changed |= snap(ui, "snap end", &ends, &mut w.end);
        ui.horizontal(|ui| {
            ui.label("Diameter");
            let drag = DragValue::new(&mut w.diameter_mm)
                .speed(0.05)
                .range(0.05..=500.0)
                .max_decimals(6)
                .clamp_existing_to_range(false)
                .suffix(" mm");
            changed |= ui.add(drag).changed();
        });
        changed |= Self::segments(ui, &mut a.wires[i]);
        changed
    }

    fn feed(ui: &mut Ui, a: &mut Antenna) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("Feed on");
            ComboBox::from_id_salt("feed wire")
                .selected_text(a.feed.wire.clone())
                .show_ui(ui, |ui| {
                    for w in &a.wires {
                        let value = w.name.clone();
                        changed |= ui
                            .selectable_value(&mut a.feed.wire, value, &w.name)
                            .changed();
                    }
                });
        });
        let mut percent = a.feed.at * 100.0;
        let drag = DragValue::new(&mut percent).speed(0.5).range(0.0..=100.0);
        if ui.add(drag.suffix(" % along it")).changed() {
            a.feed.at = percent / 100.0;
            changed = true;
        }
        changed
    }

    /// True if the antenna changed.
    pub fn show(&mut self, ui: &mut Ui, a: &mut Antenna, loads: &mut Vec<Load>) -> bool {
        if a.wires.is_empty() {
            return false;
        }
        self.selected = self.selected.min(a.wires.len() - 1);
        ui.heading("Wires");
        let before = self.selected;
        self.list(ui, a);
        let mut changed = false;
        if self.selected != before {
            changed |= self.commit_name(a, loads);
            self.naming = None;
        }
        ui.horizontal(|ui| {
            if ui.button("+ Wire").clicked() {
                self.commit_name(a, loads);
                self.selected = edit::add_wire(a, self.selected);
                changed = true;
            }
            if ui.button("Split").clicked() {
                self.commit_name(a, loads);
                edit::split(a, loads, self.selected);
                changed = true;
            }
            let more = a.wires.len() > 1;
            if ui.add_enabled(more, egui::Button::new("Delete")).clicked() {
                self.commit_name(a, loads);
                edit::remove(a, loads, self.selected);
                self.selected = self.selected.saturating_sub(1);
                changed = true;
            }
        });
        if changed {
            // indices moved: re-read the name box
            self.naming = None;
        }
        ui.separator();
        changed |= self.selected_wire(ui, a, loads);
        ui.separator();
        changed |= Self::feed(ui, a);
        ui.weak("z is height. Wires connect only where ends coincide.");
        changed
    }
}

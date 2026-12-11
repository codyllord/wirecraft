//! Application state, and the link between edits and the solver.

use crate::compare::Kept;
use crate::editor::Editor;
use crate::history::History;
use crate::station::Station;
use crate::worker::{Job, Outcome, Worker};
use crate::{form, optimise, preview, results};
use model::{Antenna, Ground, Kind, Load, Template};

const START_FREQ_MHZ: f64 = 14.1;

pub enum Source {
    Template(Template),
    /// Wires edited by hand, or opened from a file.
    Custom(Box<Antenna>),
}

pub struct App {
    pub source: Source,
    pub freq_mhz: f64,
    pub ground: Ground,
    pub copper: bool,
    pub span: f64,
    pub station: Station,
    /// Coils and traps, for a template or a file alike.
    pub loads: Vec<Load>,
    pub show_smith: bool,
    /// An analyser sweep laid over the SWR plot.
    pub analyser: crate::sweep_view::Analyser,
    pub optimiser: optimise::Optimiser,
    pub kept: Option<Kept>,
    pub editor: Editor,
    /// The last hand-edited antenna that was replaced, so it can be brought back.
    pub aside: Option<(Antenna, Vec<Load>)>,
    /// Undo steps for a custom antenna and its loads.
    pub history: History<Snapshot>,
    pub path: String,
    pub file_note: String,
    pub view: preview::View,
    pub layers: preview::Layers,
    pub outcome: Option<Outcome>,
    /// Serial of the newest job submitted.
    pub wanted: u64,
    pub worker_dead: bool,
    worker: Worker,
}

impl App {
    pub fn new(ctx: &egui::Context, file: Option<String>) -> Self {
        let wake = ctx.clone();
        let mut app = App {
            source: Source::Template(Template::sized(Kind::Dipole, START_FREQ_MHZ)),
            freq_mhz: START_FREQ_MHZ,
            ground: form::average_ground(),
            copper: true,
            span: 0.05,
            station: Station::default(),
            loads: Vec::new(),
            show_smith: false,
            analyser: Default::default(),
            optimiser: optimise::Optimiser::default(),
            kept: None,
            editor: Editor::default(),
            aside: None,
            history: History::new(Snapshot::default()),
            path: "antenna.toml".into(),
            file_note: String::new(),
            view: preview::View::default(),
            layers: preview::Layers::default(),
            outcome: None,
            wanted: 0,
            worker_dead: false,
            worker: Worker::spawn(nec::default_engine(), move || wake.request_repaint()),
        };
        if let Some(path) = file {
            app.path = path;
            app.open();
        }
        app.recompute();
        app
    }

    /// The antenna as currently described, with the station as set in the form.
    pub fn antenna(&self) -> Antenna {
        let mut antenna = match &self.source {
            Source::Template(t) => {
                let copper = self.copper.then_some(form::COPPER_S_M);
                t.build(self.ground, copper)
            }
            Source::Custom(a) => (**a).clone(),
        };
        antenna.loads = self.loads.clone();
        self.station.apply(&mut antenna);
        antenna
    }

    /// Keep a hand-edited antenna before something else takes its place.
    pub fn set_aside(&mut self) {
        if let Source::Custom(a) = &self.source {
            self.aside = Some(((**a).clone(), self.loads.clone()));
        }
    }

    pub fn restore_aside(&mut self) {
        if let Some((mut antenna, loads)) = self.aside.take() {
            antenna.loads = loads;
            self.set_aside();
            self.use_custom(antenna);
        }
    }

    pub fn use_template(&mut self, kind: Kind) {
        self.set_aside();
        let template = Template::sized(kind, self.freq_mhz);
        // the coax stays; the transformer belongs to the antenna
        let built = template.build(self.ground, None);
        self.station.use_transformer(&built);
        // they sat on the previous antenna's wires
        self.loads.clear();
        self.source = Source::Template(template);
        self.file_note.clear();
    }

    pub fn recompute(&mut self) {
        self.wanted += 1;
        self.worker_dead = !self.worker.submit(Job {
            serial: self.wanted,
            antenna: self.antenna(),
            freq_mhz: self.freq_mhz,
            span: self.span,
        });
    }

    /// Make `antenna` the thing being edited, with a fresh undo history.
    pub fn use_custom(&mut self, antenna: Antenna) {
        self.loads = antenna.loads.clone();
        self.history = History::new(Snapshot::of(&antenna, &self.loads));
        self.editor = Editor::default();
        self.source = Source::Custom(Box::new(antenna));
    }

    /// Note an edit once it is finished, not on every frame of a drag.
    fn remember(&mut self, ctx: &egui::Context) {
        if let Source::Custom(a) = &self.source {
            // nor half way through typing a number or a name
            if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() {
                self.history.record(&Snapshot::of(a, &self.loads));
            }
        }
    }

    pub fn step_history(&mut self, redo: bool) {
        let state = if redo {
            self.history.redo()
        } else {
            self.history.undo()
        };
        let Some(state) = state else { return };
        if let (Source::Custom(a), Some(antenna)) = (&mut self.source, state.antenna) {
            **a = antenna;
            self.loads = state.loads;
            // keep the selection; only the name being shown is out of date
            self.editor.forget_name();
            self.recompute();
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        // a text box keeps its own undo
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let pressed = |modifiers, key| {
            ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, key)))
        };
        let redo = pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || pressed(Modifiers::COMMAND, Key::Y);
        if redo {
            self.step_history(true);
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.step_history(false);
        }
    }
}

pub fn write_new(path: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    std::fs::File::create_new(path)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| e.to_string())
}

/// One undo step. The ground and wire material travel inside the antenna.
#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    antenna: Option<Antenna>,
    loads: Vec<Load>,
}

impl Snapshot {
    fn of(antenna: &Antenna, loads: &[Load]) -> Self {
        Snapshot {
            antenna: Some(antenna.clone()),
            loads: loads.to_vec(),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.shortcuts(ui.ctx());
        while let Ok(outcome) = self.worker.outcomes.try_recv() {
            self.outcome = Some(outcome);
        }
        egui::Panel::left("form")
            .default_size(260.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| form::show(self, ui));
            });
        egui::Panel::right("results")
            .default_size(300.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| results::numbers(self, ui));
            });
        egui::CentralPanel::default().show(ui, |ui| results::plots(self, ui));
        self.remember(ui.ctx());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_never_overwrites() {
        let path = std::env::temp_dir().join(format!("antenna-save-{}", std::process::id()));
        let path = path.to_str().unwrap();
        assert!(write_new(path, "first").is_ok());
        assert!(write_new(path, "second").is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "first");
        std::fs::remove_file(path).unwrap();
    }
}

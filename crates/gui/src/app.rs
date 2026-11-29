//! Application state, and the link between edits and the solver.

use crate::compare::Kept;
use crate::station::Station;
use crate::worker::{Job, Outcome, Worker};
use crate::{form, optimise, preview, results};
use model::{Antenna, Ground, Kind, Load, Template};

const START_FREQ_MHZ: f64 = 14.1;

pub enum Source {
    Template(Template),
    /// Opened from a project file: wires and ground are fixed, loads and station editable.
    File(Box<Antenna>),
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
    pub optimiser: optimise::Optimiser,
    pub kept: Option<Kept>,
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
            optimiser: optimise::Optimiser::default(),
            kept: None,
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
            Source::File(a) => (**a).clone(),
        };
        antenna.loads = self.loads.clone();
        self.station.apply(&mut antenna);
        antenna
    }

    pub fn use_template(&mut self, kind: Kind) {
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

    /// Load `self.path`. True if the antenna changed.
    pub fn open(&mut self) -> bool {
        let read = std::fs::read_to_string(&self.path)
            .map_err(|e| e.to_string())
            .and_then(|text| Antenna::from_toml(&text).map_err(|e| e.to_string()));
        match read {
            Ok(antenna) => {
                self.file_note = format!("opened {}", antenna.name);
                self.station.load(&antenna);
                self.loads = antenna.loads.clone();
                self.source = Source::File(Box::new(antenna));
                true
            }
            Err(e) => {
                self.file_note = format!("cannot open: {e}");
                false
            }
        }
    }

    /// Write `self.path`, never over an existing file.
    pub fn save(&mut self) {
        let written = self
            .antenna()
            .to_toml()
            .map_err(|e| e.to_string())
            .and_then(|text| write_new(&self.path, &text));
        self.file_note = match written {
            Ok(()) => format!("saved {}", self.path),
            Err(e) => format!("cannot save: {e}"),
        };
    }
}

fn write_new(path: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    std::fs::File::create_new(path)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| e.to_string())
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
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

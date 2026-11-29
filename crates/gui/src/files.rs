//! Opening project files and NEC decks; saving and exporting. Nothing is ever overwritten.

use crate::app::{write_new, App};
use model::{Antenna, Mesh};
use nec::{Request, Sweep};

fn is_deck(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".nec")
}

impl App {
    fn read(&self) -> Result<(Antenna, Option<f64>, String), String> {
        // old tools write comments in Latin-1: a stray byte must not refuse the whole deck
        let bytes = std::fs::read(&self.path).map_err(|e| e.to_string())?;
        let text = if is_deck(&self.path) {
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            String::from_utf8(bytes).map_err(|e| e.to_string())?
        };
        if !is_deck(&self.path) {
            let antenna = Antenna::from_toml(&text).map_err(|e| e.to_string())?;
            let note = format!("opened {}", antenna.name);
            return Ok((antenna, None, note));
        }
        let got = nec::import(&text).map_err(|e| e.to_string())?;
        let mut note = format!("imported {}", got.antenna.name);
        for warning in &got.warnings {
            note.push_str("\n• ");
            note.push_str(warning);
        }
        Ok((got.antenna, got.freq_mhz, note))
    }

    /// Load `self.path`. True if the antenna changed.
    pub fn open(&mut self) -> bool {
        match self.read() {
            Ok((antenna, freq_mhz, note)) => {
                self.set_aside();
                self.station.load(&antenna);
                self.freq_mhz = freq_mhz.unwrap_or(self.freq_mhz);
                self.use_custom(antenna);
                self.file_note = note;
                true
            }
            Err(e) => {
                self.file_note = format!("cannot open: {e}");
                false
            }
        }
    }

    fn report(&mut self, written: Result<(), String>, verb: &str, path: &str) {
        self.file_note = match written {
            Ok(()) => format!("{verb} {path}"),
            Err(e) => format!("not {verb}: {e}"),
        };
    }

    /// Write the project file at `self.path`.
    pub fn save(&mut self) {
        let path = self.path.clone();
        let written = if is_deck(&path) {
            Err("use Export for a .nec deck, or give a .toml name".into())
        } else {
            self.antenna()
                .to_toml()
                .map_err(|e| e.to_string())
                .and_then(|text| write_new(&path, &text))
        };
        self.report(written, "saved", &path);
    }

    /// Write a NEC deck beside `self.path`, for other tools. The station is not part of it.
    pub fn export(&mut self) {
        let path = std::path::Path::new(&self.path)
            .with_extension("nec")
            .to_string_lossy()
            .into_owned();
        let antenna = self.antenna();
        let mesh = Mesh::new(&antenna, self.freq_mhz);
        let request = Request::Pattern { step_deg: 5 };
        let written = nec::deck(&antenna, &mesh, Sweep::single(self.freq_mhz), request)
            .map_err(|e| e.to_string())
            .and_then(|text| write_new(&path, &text));
        self.report(written, "exported", &path);
    }
}

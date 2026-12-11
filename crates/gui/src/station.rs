//! Transmitter, coax, transformer and analyser reading: everything between radio and antenna.

use egui::{ComboBox, DragValue, Ui};
use model::{Antenna, Components, Feedline, Measured, MeasuredAt, TunerKind, TunerSettings};

const NO_COAX: &str = "No coax";

pub struct Station {
    pub power_w: f64,
    cable: Option<String>,
    length_m: f64,
    ratio: f64,
    /// `None` uses the guess.
    transformer_loss_db: Option<f64>,
    /// A transformer from the file's components (a manufacturer sheet), by name.
    transformer: Option<String>,
    /// Parts from manufacturer sheets that came with the project file.
    components: Components,
    tuner: Option<TunerSettings>,
    use_measured: bool,
    measured: Measured,
    /// A reading has been entered or loaded, so its frequency is a fact to keep.
    has_reading: bool,
}

impl Default for Station {
    fn default() -> Self {
        Station {
            power_w: 100.0,
            cable: None,
            length_m: 15.0,
            ratio: 1.0,
            transformer_loss_db: None,
            transformer: None,
            components: Components::default(),
            tuner: None,
            use_measured: false,
            measured: Measured {
                r_ohm: 50.0,
                x_ohm: 0.0,
                freq_mhz: 14.1,
                at: MeasuredAt::Radio,
            },
            has_reading: false,
        }
    }
}

impl Station {
    pub fn use_transformer(&mut self, a: &Antenna) {
        self.ratio = a.feed.impedance_ratio;
        self.transformer_loss_db = a.feed.transformer_loss_db;
        self.transformer = a.feed.transformer.clone();
        // only the transformer belongs to the antenna; sheet coax stays with the station
        self.components.transformer = a.components.transformer.clone();
        self.use_measured = false;
        // a reading belongs to the antenna it was taken on
        self.has_reading = false;
    }

    /// Take everything a project file says; the transmitter power is not part of one.
    pub fn load(&mut self, a: &Antenna) {
        self.use_transformer(a);
        self.components = a.components.clone();
        self.cable = a.feedline.as_ref().map(|f| f.cable.clone());
        if let Some(f) = &a.feedline {
            self.length_m = f.length_m;
        }
        self.tuner = a.tuner;
        if let Some(m) = a.measured {
            (self.use_measured, self.measured) = (true, m);
            self.has_reading = true;
        }
    }

    pub fn apply(&self, a: &mut Antenna) {
        a.feed.impedance_ratio = self.ratio;
        a.feed.transformer_loss_db = self.transformer_loss_db;
        a.feed.transformer = self.transformer.clone();
        a.components = self.components.clone();
        a.feedline = self.cable.as_ref().map(|cable| Feedline {
            cable: cable.clone(),
            length_m: self.length_m,
        });
        a.tuner = self.tuner;
        a.measured = self.use_measured.then_some(self.measured);
    }

    fn coax(&mut self, ui: &mut Ui) {
        let shown = self.cable.clone().unwrap_or_else(|| NO_COAX.into());
        ComboBox::from_id_salt("coax")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.cable, None, NO_COAX);
                for c in &rf::CABLES {
                    let name = Some(c.name.to_string());
                    ui.selectable_value(&mut self.cable, name, &*c.name);
                }
                for c in &self.components.coax {
                    let name = Some(c.name.clone());
                    ui.selectable_value(&mut self.cable, name, format!("{} (sheet)", c.name));
                }
            });
        if self.cable.is_some() {
            number(
                ui,
                "Coax length",
                &mut self.length_m,
                0.1,
                0.0..=1000.0,
                " m",
            );
        }
    }

    fn transformer(&mut self, ui: &mut Ui) {
        if let Some(name) = self.transformer.clone() {
            ui.horizontal(|ui| {
                ui.label(format!("Transformer: {name}, loss from its sheet"));
                if ui.button("Use a fixed loss").clicked() {
                    self.transformer = None;
                }
            });
            return;
        }
        number(
            ui,
            "Transformer ratio",
            &mut self.ratio,
            0.5,
            0.1..=100.0,
            " : 1",
        );
        let has_transformer = (self.ratio - 1.0).abs() > 1e-9;
        let guess = if has_transformer {
            model::GUESSED_TRANSFORMER_LOSS_DB
        } else {
            0.0
        };
        let mut loss = self.transformer_loss_db.unwrap_or(guess);
        if number(
            ui,
            "Transformer/balun loss",
            &mut loss,
            0.05,
            0.0..=10.0,
            " dB",
        ) {
            self.transformer_loss_db = Some(loss);
        }
        if has_transformer && self.transformer_loss_db.is_none() {
            ui.weak("a guess until you set it");
        }
    }

    fn tuner(&mut self, ui: &mut Ui) {
        let label = |kind: Option<TunerKind>| match kind {
            None => "No tuner",
            Some(TunerKind::L) => "L network tuner",
            Some(TunerKind::Pi) => "Pi network tuner",
            Some(TunerKind::T) => "T network tuner",
        };
        let current = self.tuner.map(|t| t.kind);
        ComboBox::from_id_salt("tuner")
            .selected_text(label(current))
            .show_ui(ui, |ui| {
                let kinds = [TunerKind::L, TunerKind::Pi, TunerKind::T];
                for kind in std::iter::once(None).chain(kinds.map(Some)) {
                    if ui.selectable_label(kind == current, label(kind)).clicked() {
                        // keep any Q values already set when only the shape changes
                        self.tuner = kind.map(|kind| TunerSettings {
                            kind,
                            ..self.tuner.unwrap_or_else(|| TunerSettings::new(kind))
                        });
                    }
                }
            });
        let Some(t) = &mut self.tuner else { return };
        number(ui, "Inductor Q", &mut t.inductor_q, 1.0, 5.0..=1000.0, "");
        number(
            ui,
            "Capacitor Q",
            &mut t.capacitor_q,
            5.0,
            50.0..=10_000.0,
            "",
        );
        if t.kind != TunerKind::L {
            number(ui, "Network Q", &mut t.network_q, 0.1, 0.5..=30.0, "");
        }
    }

    fn reading(&mut self, ui: &mut Ui, freq_mhz: f64) {
        let toggled = ui
            .checkbox(&mut self.use_measured, "Use a measured impedance")
            .changed();
        if toggled && self.use_measured && !self.has_reading {
            self.measured.freq_mhz = freq_mhz;
            self.has_reading = true;
        }
        if !self.use_measured {
            return;
        }
        let m = &mut self.measured;
        number(ui, "R", &mut m.r_ohm, 0.5, 0.1..=100_000.0, " Ω");
        number(ui, "X", &mut m.x_ohm, 0.5, -100_000.0..=100_000.0, " Ω");
        number(ui, "taken at", &mut m.freq_mhz, 0.005, 0.1..=3000.0, " MHz");
        ui.radio_value(&mut m.at, MeasuredAt::Radio, "at the radio end of the coax");
        ui.radio_value(
            &mut m.at,
            MeasuredAt::Antenna,
            "at the antenna end of the coax",
        );
    }

    pub fn show(&mut self, ui: &mut Ui, freq_mhz: f64) {
        ui.heading("Station");
        number(
            ui,
            "Transmit power",
            &mut self.power_w,
            1.0,
            0.1..=10_000.0,
            " W",
        );
        self.coax(ui);
        self.transformer(ui);
        self.tuner(ui);
        self.reading(ui, freq_mhz);
    }
}

fn number(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    speed: f64,
    range: std::ops::RangeInclusive<f64>,
    suffix: &str,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        let drag = DragValue::new(value)
            .speed(speed)
            .range(range)
            .clamp_existing_to_range(false);
        ui.add(drag.suffix(suffix).max_decimals(3)).changed()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Ground, Kind, Template};

    #[test]
    fn what_is_loaded_is_what_is_applied() {
        let mut original = Template::sized(Kind::Efhw, 7.1).build(Ground::default(), None);
        original.feed.transformer_loss_db = Some(0.7);
        original.tuner = Some(TunerSettings::new(TunerKind::T));
        original.feedline = Some(Feedline {
            cable: "RG-213".into(),
            length_m: 22.0,
        });
        let mut station = Station::default();
        station.load(&original);
        let mut copy = Template::sized(Kind::Efhw, 7.1).build(Ground::default(), None);
        station.apply(&mut copy);
        assert_eq!(format!("{copy:?}"), format!("{original:?}"));
    }
}

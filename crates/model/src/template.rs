//! Parametric starting points. Default dimensions are rules of thumb, not tuned designs.

use crate::{wavelength_m, Antenna, Feed, Ground, Wire};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dipole,
    Vertical,
    Efhw,
    Yagi,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Dipole, Kind::Vertical, Kind::Efhw, Kind::Yagi];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Dipole => "Dipole",
            Kind::Vertical => "Vertical with radials",
            Kind::Efhw => "End-fed half wave",
            Kind::Yagi => "3-element Yagi",
        }
    }
}

/// One editable dimension, for building a form.
pub enum Field<'a> {
    Metres(&'static str, &'a mut f64),
    Millimetres(&'static str, &'a mut f64),
    Count(&'static str, &'a mut u32),
}

/// Serialised for provenance receipts, so a job on a template design can be replayed.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Template {
    Dipole {
        length_m: f64,
        height_m: f64,
        diameter_mm: f64,
    },
    Vertical {
        radiator_m: f64,
        base_m: f64,
        radials: u32,
        radial_m: f64,
        diameter_mm: f64,
    },
    Efhw {
        wire_m: f64,
        feed_height_m: f64,
        far_height_m: f64,
        counterpoise_m: f64,
        diameter_mm: f64,
    },
    /// Elements lie along y on a boom along x; the beam points towards +x.
    Yagi {
        reflector_m: f64,
        driven_m: f64,
        director_m: f64,
        reflector_spacing_m: f64,
        director_spacing_m: f64,
        height_m: f64,
        diameter_mm: f64,
    },
}

fn round_mm(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn wire(name: &str, start: [f64; 3], end: [f64; 3], diameter_mm: f64) -> Wire {
    Wire {
        name: name.into(),
        start,
        end,
        diameter_mm,
        segments: None,
    }
}

impl Template {
    /// Dimensions for `freq_mhz`.
    pub fn sized(kind: Kind, freq_mhz: f64) -> Self {
        let wl = wavelength_m(freq_mhz);
        let in_wl = |fraction: f64| round_mm(fraction * wl);
        // wire on HF, rod or tube on VHF and up; thin wire resonates about 3% longer.
        // At UHF the conductor has to shrink too, or segments cannot be short enough.
        let slimmest = 3.0 * wl;
        let (diameter_mm, thin) = if freq_mhz < 50.0 {
            (2.0, 1.03)
        } else {
            (round_mm(f64::min(6.0, slimmest)), 1.0)
        };
        match kind {
            Kind::Dipole => Template::Dipole {
                length_m: in_wl(0.475 * thin),
                height_m: in_wl(0.5),
                diameter_mm,
            },
            Kind::Vertical => Template::Vertical {
                radiator_m: in_wl(0.244 * thin),
                base_m: in_wl(0.1),
                radials: 4,
                radial_m: in_wl(0.25),
                diameter_mm,
            },
            Kind::Efhw => Template::Efhw {
                wire_m: in_wl(0.478),
                feed_height_m: in_wl(0.09),
                far_height_m: in_wl(0.06),
                counterpoise_m: in_wl(0.05),
                diameter_mm: round_mm(f64::min(1.0, slimmest)),
            },
            Kind::Yagi => Template::Yagi {
                reflector_m: in_wl(0.495 * thin),
                driven_m: in_wl(0.466 * thin),
                director_m: in_wl(0.442 * thin),
                reflector_spacing_m: in_wl(0.2),
                director_spacing_m: in_wl(0.2),
                height_m: in_wl(1.5),
                diameter_mm,
            },
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Template::Dipole { .. } => Kind::Dipole,
            Template::Vertical { .. } => Kind::Vertical,
            Template::Efhw { .. } => Kind::Efhw,
            Template::Yagi { .. } => Kind::Yagi,
        }
    }

    /// Pull impossible values back to possible ones, so what is shown is what is built.
    pub fn constrain(&mut self) {
        if let Template::Efhw {
            wire_m,
            feed_height_m,
            far_height_m,
            ..
        } = self
        {
            // the ends of a wire cannot be further apart than it is long
            *far_height_m = far_height_m.clamp(*feed_height_m - *wire_m, *feed_height_m + *wire_m);
        }
    }

    /// The lengths an optimiser may change, in the order the form shows them.
    pub fn lengths_mut(&mut self) -> Vec<(&'static str, &mut f64)> {
        self.fields()
            .into_iter()
            .filter_map(|field| match field {
                Field::Metres(label, value) => Some((label, value)),
                _ => None,
            })
            .collect()
    }

    /// Indices into `lengths_mut` worth varying by default: those that tune, not mounting
    /// heights.
    pub fn tuning_lengths(&self) -> &'static [usize] {
        match self.kind() {
            Kind::Dipole | Kind::Vertical | Kind::Efhw => &[0],
            Kind::Yagi => &[0, 1, 2],
        }
    }

    pub fn fields(&mut self) -> Vec<Field<'_>> {
        use Field::{Count, Metres, Millimetres};
        match self {
            Template::Dipole {
                length_m,
                height_m,
                diameter_mm,
            } => vec![
                Metres("Length", length_m),
                Metres("Height", height_m),
                Millimetres("Wire diameter", diameter_mm),
            ],
            Template::Vertical {
                radiator_m,
                base_m,
                radials,
                radial_m,
                diameter_mm,
            } => vec![
                Metres("Radiator", radiator_m),
                Metres("Base height", base_m),
                Count("Radials", radials),
                Metres("Radial length", radial_m),
                Millimetres("Diameter", diameter_mm),
            ],
            Template::Efhw {
                wire_m,
                feed_height_m,
                far_height_m,
                counterpoise_m,
                diameter_mm,
            } => vec![
                Metres("Wire length", wire_m),
                Metres("Feed height", feed_height_m),
                Metres("Far end height", far_height_m),
                Metres("Counterpoise", counterpoise_m),
                Millimetres("Wire diameter", diameter_mm),
            ],
            Template::Yagi {
                reflector_m,
                driven_m,
                director_m,
                reflector_spacing_m,
                director_spacing_m,
                height_m,
                diameter_mm,
            } => vec![
                Metres("Reflector", reflector_m),
                Metres("Driven element", driven_m),
                Metres("Director", director_m),
                Metres("Reflector spacing", reflector_spacing_m),
                Metres("Director spacing", director_spacing_m),
                Metres("Boom height", height_m),
                Millimetres("Element diameter", diameter_mm),
            ],
        }
    }

    fn wires(&self) -> Vec<Wire> {
        match *self {
            Template::Dipole {
                length_m,
                height_m: z,
                diameter_mm: d,
            } => {
                let half = length_m / 2.0;
                vec![wire("radiator", [0.0, -half, z], [0.0, half, z], d)]
            }
            Template::Vertical {
                radiator_m,
                base_m: z,
                radials,
                radial_m,
                diameter_mm: d,
            } => {
                let mut wires = vec![wire(
                    "radiator",
                    [0.0, 0.0, z],
                    [0.0, 0.0, z + radiator_m],
                    d,
                )];
                for i in 0..radials {
                    let angle = std::f64::consts::TAU * f64::from(i) / f64::from(radials);
                    let end = [radial_m * angle.cos(), radial_m * angle.sin(), z];
                    let name = format!("radial {}", i + 1);
                    wires.push(wire(&name, [0.0, 0.0, z], end, d));
                }
                wires
            }
            Template::Efhw {
                wire_m,
                feed_height_m: z,
                far_height_m,
                counterpoise_m,
                diameter_mm: d,
            } => {
                // constrain() keeps this from going negative beyond rounding
                let run = (wire_m.powi(2) - (z - far_height_m).powi(2))
                    .max(0.0)
                    .sqrt();
                vec![
                    wire("radiator", [0.0, 0.0, z], [run, 0.0, far_height_m], d),
                    wire(
                        "counterpoise",
                        [0.0, 0.0, z],
                        [0.0, 0.0, z - counterpoise_m],
                        d,
                    ),
                ]
            }
            Template::Yagi {
                reflector_m,
                driven_m,
                director_m,
                reflector_spacing_m,
                director_spacing_m,
                height_m: z,
                diameter_mm: d,
            } => {
                let element = |name: &str, x: f64, length: f64| {
                    wire(name, [x, -length / 2.0, z], [x, length / 2.0, z], d)
                };
                vec![
                    element("driven", 0.0, driven_m),
                    element("reflector", -reflector_spacing_m, reflector_m),
                    element("director", director_spacing_m, director_m),
                ]
            }
        }
    }

    pub fn build(&self, ground: Ground, wire_conductivity_s_m: Option<f64>) -> Antenna {
        let (at, impedance_ratio) = match self.kind() {
            Kind::Dipole | Kind::Yagi => (0.5, 1.0),
            Kind::Vertical => (0.0, 1.0),
            Kind::Efhw => (0.0, 49.0),
        };
        let mut possible = self.clone();
        possible.constrain();
        let wires = possible.wires();
        let feed = Feed {
            // every template lists its fed wire first
            wire: wires[0].name.clone(),
            at,
            z0_ohm: 50.0,
            impedance_ratio,
            transformer_loss_db: None,
            transformer: None,
        };
        Antenna {
            name: self.kind().label().into(),
            ground,
            wire_conductivity_s_m,
            wires,
            feed,
            loads: Vec::new(),
            feedline: None,
            measured: None,
            tuner: None,
            components: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check, Mesh, Severity};

    #[test]
    fn every_template_is_valid_from_160m_to_70cm() {
        let ground = Ground::Real {
            permittivity: 13.0,
            conductivity_s_m: 0.005,
        };
        for kind in Kind::ALL {
            for freq in [0.136, 1.85, 7.1, 14.2, 28.5, 146.0, 435.0, 1296.0, 3000.0] {
                let a = Template::sized(kind, freq).build(ground, Some(5.8e7));
                let bad: Vec<_> = check(&a, &Mesh::new(&a, freq), freq)
                    .into_iter()
                    .filter(|i| i.severity == Severity::Error)
                    .collect();
                assert!(bad.is_empty(), "{kind:?} at {freq}: {bad:?}");
            }
        }
    }

    #[test]
    fn an_end_fed_wire_keeps_its_length() {
        let mut t = Template::sized(Kind::Efhw, 7.1);
        if let Template::Efhw {
            wire_m,
            feed_height_m,
            far_height_m,
            ..
        } = &mut t
        {
            (*wire_m, *feed_height_m, *far_height_m) = (20.0, 3.0, 30.0);
        }
        let radiator = &t.build(Ground::default(), None).wires[0];
        assert!((radiator.length_m() - 20.0).abs() < 1e-9);
        t.constrain();
        assert!(matches!(t, Template::Efhw { far_height_m, .. } if far_height_m == 23.0));
    }

    #[test]
    fn radial_count_sets_wire_count() {
        let mut t = Template::sized(Kind::Vertical, 14.2);
        for field in t.fields() {
            if let Field::Count(_, n) = field {
                *n = 3;
            }
        }
        assert_eq!(t.build(Ground::default(), None).wires.len(), 4);
    }
}

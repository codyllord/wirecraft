//! Where each watt from the transmitter ends up.
//!
//! The transmitter is taken to deliver its full power (into a tuner, or as a rig that does not
//! fold back), so mismatch only costs what it adds to line and tuner loss. The tuner sits at
//! the radio end of the coax. The transformer is an ideal ratio plus a fixed loss.

use crate::{design, swr, Cable, Line, Network, Tuner};
use num_complex::Complex64;

const COAX_OHM: f64 = 50.0;

/// Which end of the coax an impedance was measured at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Radio,
    /// Where the coax meets the transformer (or the antenna).
    Antenna,
}

/// Shares of the power entering the antenna, as the solver gives them.
#[derive(Clone, Copy, Debug)]
pub struct Shares {
    pub conductors: f64,
    pub ground: f64,
    pub far_field: f64,
}

impl Shares {
    /// Make the parts add to exactly one. Pattern integration is good to a fraction of a
    /// percent, and without ground nothing can be lost to it.
    fn balanced(self, grounded: bool) -> Shares {
        let rest = (1.0 - self.conductors).max(0.0);
        let far_field = if grounded {
            self.far_field.min(rest)
        } else {
            rest
        };
        Shares {
            conductors: self.conductors,
            ground: rest - far_field,
            far_field,
        }
    }
}

pub struct Inputs {
    pub power_w: f64,
    pub freq_mhz: f64,
    /// Simulated impedance at the antenna's own feed point.
    pub antenna: Complex64,
    /// Transformer impedance ratio, 1 for none.
    pub ratio: f64,
    pub transformer_loss_db: f64,
    pub coax: Option<(Cable, f64)>,
    /// Takes the place of the simulated impedance when given.
    pub measured: Option<(Complex64, End)>,
    pub shares: Shares,
    /// False in free space.
    pub grounded: bool,
    /// A matching network between transmitter and coax.
    pub tuner: Option<Tuner>,
}

#[derive(Debug, PartialEq)]
pub struct Stage {
    pub name: &'static str,
    pub watts: f64,
}

#[derive(Debug)]
pub struct Budget {
    /// Power lost at each step, transmitter first.
    pub losses: Vec<Stage>,
    pub far_field_w: f64,
    /// What the coax is terminated in.
    pub load: Complex64,
    /// Against 50 ohm, as an analyser reads it, whatever the coax's own impedance.
    pub swr_at_antenna: f64,
    pub at_radio: Complex64,
    pub swr_at_radio: f64,
    pub coax_matched_loss_db: f64,
    /// The tuner's settings, if there is one.
    pub network: Option<Network>,
}

fn line_for(inputs: &Inputs) -> Option<Line> {
    inputs.coax.as_ref().map(|(cable, length_m)| {
        let length_m = *length_m;
        let loss = cable.matched_loss_db(length_m, inputs.freq_mhz);
        Line::new(
            cable.z0_ohm,
            loss,
            length_m,
            cable.velocity_factor,
            inputs.freq_mhz,
        )
    })
}

/// The impedance on the far end of the coax, from measurement if there is one.
fn coax_load(inputs: &Inputs, line: Option<Line>) -> Result<Complex64, String> {
    let load = match inputs.measured {
        None => inputs.antenna / inputs.ratio,
        Some((z, End::Antenna)) => z,
        Some((z, End::Radio)) => line.map_or(z, |l| l.load_from_input(z)),
    };
    if !(load.re > 0.0 && load.is_finite()) {
        let why = match inputs.measured {
            None => "the simulated impedance is unusable",
            Some((_, End::Antenna)) => "the measured resistance must be positive",
            Some((_, End::Radio)) => {
                "the measured impedance cannot come through this much coax: check the \
                 reading, cable type and length"
            }
        };
        return Err(why.into());
    }
    Ok(load)
}

pub fn budget(inputs: &Inputs) -> Result<Budget, String> {
    if !(inputs.power_w > 0.0 && inputs.ratio > 0.0 && inputs.transformer_loss_db >= 0.0) {
        return Err("power and ratio must be positive, losses not negative".into());
    }
    if inputs
        .coax
        .as_ref()
        .is_some_and(|(_, l)| *l < 0.0 || !l.is_finite())
    {
        return Err("coax length cannot be negative".into());
    }
    let line = line_for(inputs);
    let load = coax_load(inputs, line)?;
    let at_radio = line.map_or(load, |l| l.input_impedance(load));
    let mut left = inputs.power_w;
    let mut losses = Vec::new();
    let mut take = |name, watts: f64, left: &mut f64| {
        losses.push(Stage { name, watts });
        *left -= watts;
    };
    let network = inputs
        .tuner
        .map(|t| design(at_radio, inputs.freq_mhz, t))
        .transpose()?;
    let tuned = network.as_ref().map_or(1.0, |n| n.efficiency);
    take("Tuner", left * (1.0 - tuned), &mut left);
    let reaching_load = line.map_or(1.0, |l| l.delivered_fraction(load));
    take("Coax", left * (1.0 - reaching_load), &mut left);
    let through = 10f64.powf(-inputs.transformer_loss_db / 10.0);
    take("Transformer", left * (1.0 - through), &mut left);
    let into_antenna = left;
    let shares = inputs.shares.balanced(inputs.grounded);
    take(
        "Wire and loads",
        into_antenna * shares.conductors,
        &mut left,
    );
    take("Ground", into_antenna * shares.ground, &mut left);
    Ok(Budget {
        losses,
        far_field_w: into_antenna * shares.far_field,
        network,
        load,
        swr_at_antenna: swr(load, COAX_OHM),
        at_radio,
        swr_at_radio: swr(at_radio, COAX_OHM),
        coax_matched_loss_db: inputs.coax.as_ref().map_or(0.0, |(c, length)| {
            c.matched_loss_db(*length, inputs.freq_mhz)
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cable;

    fn inputs() -> Inputs {
        Inputs {
            power_w: 100.0,
            freq_mhz: 14.1,
            antenna: Complex64::new(2450.0, 0.0),
            ratio: 49.0,
            transformer_loss_db: 1.0,
            coax: Some((cable("RG-8X").unwrap().clone(), 20.0)),
            measured: None,
            shares: Shares {
                conductors: 0.04,
                ground: 0.54,
                far_field: 0.42,
            },
            grounded: true,
            tuner: None,
        }
    }

    #[test]
    fn coax_is_a_line_of_its_own_impedance() {
        let spec = |z0_ohm| model::CoaxSpec {
            name: "sheet".into(),
            z0_ohm,
            velocity_factor: 0.66,
            loss_db_per_100m: vec![[1.0, 0.5], [100.0, 5.0]],
            source: model::Source {
                title: "t".into(),
                sheet_sha256: String::new(),
                verified: true,
                pages: vec![],
            },
        };
        let mut i = inputs();
        i.antenna = Complex64::new(75.0 * 49.0, 0.0);
        i.transformer_loss_db = 0.0;
        // 75 ohm load on 75 ohm line: matched on the line, so the radio sees 75 ohm
        // (SWR 1.5 against its 50) and the line loses only its rating
        i.coax = Some((Cable::from(&spec(75.0)), 30.0));
        let b = budget(&i).unwrap();
        assert!(
            (b.at_radio - Complex64::new(75.0, 0.0)).norm() < 1e-6,
            "{}",
            b.at_radio
        );
        assert!((b.swr_at_radio - 1.5).abs() < 1e-6);
        let rated = 1.0 - 10f64.powf(-b.coax_matched_loss_db / 10.0);
        assert!((b.losses[1].watts / 100.0 - rated).abs() < 1e-9);
        // the same load on 50 ohm line has standing waves: more loss, a transformed impedance
        i.coax = Some((Cable::from(&spec(50.0)), 30.0));
        let on_50 = budget(&i).unwrap();
        assert!(on_50.losses[1].watts > b.losses[1].watts);
        assert!((on_50.at_radio - Complex64::new(75.0, 0.0)).norm() > 1.0);
    }

    #[test]
    fn every_watt_is_accounted_for() {
        let b = budget(&inputs()).unwrap();
        let lost: f64 = b.losses.iter().map(|s| s.watts).sum();
        assert!((lost + b.far_field_w - 100.0).abs() < 1e-9);
        assert!((b.swr_at_antenna - 1.0).abs() < 1e-9);
        assert!(b.losses[1].watts > 0.0 && b.losses[2].watts > 0.0);
    }

    #[test]
    fn integration_error_cannot_create_power_or_ground_loss() {
        let mut i = inputs();
        i.shares = Shares {
            conductors: 0.02,
            ground: 0.0,
            far_field: 0.9803,
        };
        for grounded in [true, false] {
            i.grounded = grounded;
            let b = budget(&i).unwrap();
            let total: f64 = b.losses.iter().map(|s| s.watts).sum::<f64>() + b.far_field_w;
            assert!((total - 100.0).abs() < 1e-9, "{total}");
            assert!(b.losses.iter().all(|s| s.watts >= 0.0));
        }
        i.shares.far_field = 0.975;
        i.grounded = false;
        assert_eq!(budget(&i).unwrap().losses[4].watts, 0.0);
    }

    #[test]
    fn nothing_in_the_way_leaves_only_the_antenna() {
        let mut i = inputs();
        i.coax = None;
        i.transformer_loss_db = 0.0;
        let b = budget(&i).unwrap();
        assert!(b.losses[..3].iter().all(|s| s.watts == 0.0));
        assert!((b.far_field_w - 42.0).abs() < 1e-9);
    }

    #[test]
    fn a_reading_at_either_end_gives_the_same_budget() {
        let mut i = inputs();
        i.measured = Some((Complex64::new(120.0, -40.0), End::Antenna));
        let near = budget(&i).unwrap();
        i.measured = Some((near.at_radio, End::Radio));
        let far = budget(&i).unwrap();
        assert!((near.far_field_w - far.far_field_w).abs() < 1e-6);
        assert!(near.swr_at_radio < near.swr_at_antenna, "loss flatters SWR");
    }

    #[test]
    fn a_tuner_takes_its_cut_first_and_matches_the_radio() {
        let mut i = inputs();
        i.measured = Some((Complex64::new(200.0, 80.0), End::Antenna));
        let without = budget(&i).unwrap();
        i.tuner = Some(Tuner {
            topology: crate::Topology::L,
            inductor_q: 100.0,
            capacitor_q: 1000.0,
            network_q: 5.0,
        });
        let with = budget(&i).unwrap();
        let network = with.network.as_ref().unwrap();
        assert!(swr(network.input, 50.0) < 1.1);
        assert!(with.losses[0].name == "Tuner" && with.losses[0].watts > 0.0);
        assert!(with.far_field_w < without.far_field_w);
        let total: f64 = with.losses.iter().map(|s| s.watts).sum::<f64>() + with.far_field_w;
        assert!((total - 100.0).abs() < 1e-9);
    }

    #[test]
    fn impossible_readings_are_refused() {
        let mut i = inputs();
        // an open circuit cannot be seen through a lossy line
        i.measured = Some((Complex64::new(5000.0, 0.0), End::Radio));
        assert!(budget(&i).is_err());
        let mut i = inputs();
        i.power_w = 0.0;
        assert!(budget(&i).is_err());
    }
}

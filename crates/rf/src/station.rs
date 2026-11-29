//! The power budget for an antenna as described in its project file.

use crate::{budget, cable, Budget, Cable, End, Inputs, Line, Shares, Topology, Tuner};
use model::TunerKind;
use model::{Antenna, MeasuredAt};
use num_complex::Complex64;

/// A reading counts for frequencies this close to the one it was taken at.
const MEASUREMENT_REACH: f64 = 0.005;
/// Leftover SWR after the tuner worth mentioning.
const LEFTOVER_SWR: f64 = 1.5;
/// Most transceivers start reducing power around here without a tuner.
const FOLDBACK_SWR: f64 = 2.0;

pub struct Prediction {
    pub budget: Budget,
    /// The impedance came from an analyser, not from the solver.
    pub used_measurement: bool,
    /// What a reader should know before believing the numbers.
    pub notes: Vec<String>,
}

/// Whether an analyser reading may stand in for the simulation at `freq_mhz`.
pub fn reading_applies(m: model::Measured, freq_mhz: f64) -> bool {
    (m.freq_mhz - freq_mhz).abs() <= MEASUREMENT_REACH * freq_mhz
}

fn coax_of(a: &Antenna) -> Result<Option<(&'static Cable, f64)>, String> {
    a.feedline
        .as_ref()
        .map(|f| {
            cable(&f.cable)
                .map(|c| (c, f.length_m))
                .ok_or_else(|| format!("unknown coax {:?}", f.cable))
        })
        .transpose()
}

fn tuner_of(a: &Antenna) -> Option<Tuner> {
    a.tuner.map(|t| Tuner {
        topology: match t.kind {
            TunerKind::L => Topology::L,
            TunerKind::Pi => Topology::Pi,
            TunerKind::T => Topology::T,
        },
        inductor_q: t.inductor_q,
        capacitor_q: t.capacitor_q,
        network_q: t.network_q,
    })
}

/// Problems with the station description that can be found without solving anything.
pub fn check_station(a: &Antenna) -> Result<(), String> {
    let not_negative = |v: f64| v.is_finite() && v >= 0.0;
    coax_of(a)?;
    if a.feedline
        .as_ref()
        .is_some_and(|f| !not_negative(f.length_m))
    {
        return Err("coax length cannot be negative".into());
    }
    if !not_negative(a.feed.effective_transformer_loss_db()) {
        return Err("transformer loss cannot be negative".into());
    }
    let usable = |q: f64| q.is_finite() && q > 0.0;
    let bad_tuner = |t: model::TunerSettings| {
        !(usable(t.inductor_q) && usable(t.capacitor_q) && usable(t.network_q))
    };
    if a.tuner.is_some_and(bad_tuner) {
        return Err("tuner Q values must be positive".into());
    }
    let bad_reading = |m: model::Measured| !(m.r_ohm > 0.0 && m.x_ohm.is_finite());
    if a.measured.is_some_and(bad_reading) {
        return Err("a measured resistance must be positive".into());
    }
    Ok(())
}

/// `simulated` is the solver's impedance at the antenna feed, `shares` its loss split.
pub fn predict(
    a: &Antenna,
    freq_mhz: f64,
    simulated: Complex64,
    shares: Shares,
    power_w: f64,
) -> Result<Prediction, String> {
    let mut notes = Vec::new();
    let mut measured = None;
    if let Some(m) = a.measured {
        if reading_applies(m, freq_mhz) {
            let end = match m.at {
                MeasuredAt::Radio => End::Radio,
                MeasuredAt::Antenna => End::Antenna,
            };
            measured = Some((Complex64::new(m.r_ohm, m.x_ohm), end));
        } else {
            notes.push(format!(
                "reading taken at {} MHz is not used at {freq_mhz} MHz",
                m.freq_mhz
            ));
        }
    }
    let coax = coax_of(a)?;
    let budget = budget(&Inputs {
        power_w,
        freq_mhz,
        antenna: simulated,
        ratio: a.feed.impedance_ratio,
        transformer_loss_db: a.feed.effective_transformer_loss_db(),
        coax,
        measured,
        shares,
        grounded: a.is_grounded(),
        tuner: tuner_of(a),
    })?;
    if a.feed.has_transformer() && a.feed.transformer_loss_db.is_none() {
        notes.push(format!(
            "transformer loss of {} dB is a guess",
            model::GUESSED_TRANSFORMER_LOSS_DB
        ));
    }
    if coax.is_some() && (a.feed.z0_ohm - 50.0).abs() > 1e-9 {
        notes.push(format!(
            "coax figures assume 50 ohm cable, not the file's z0 of {} ohm",
            a.feed.z0_ohm
        ));
    }
    if coax.is_some_and(|(c, _)| c.name == "LMR-400") && freq_mhz < 50.0 {
        notes.push("LMR-400 loss below 50 MHz is extrapolated from its datasheet".into());
    }
    match &budget.network {
        None if budget.swr_at_radio > FOLDBACK_SWR => notes.push(format!(
            "SWR {:.1} at the radio: full power assumes a tuner; choose one to count its loss",
            budget.swr_at_radio
        )),
        None => {}
        Some(network) => {
            if let Some(t) = a.tuner {
                notes.push(format!(
                    "tuner loss assumes inductor Q {:.0} and capacitor Q {:.0}",
                    t.inductor_q, t.capacitor_q
                ));
            }
            let left = crate::swr(network.input, 50.0);
            if left > LEFTOVER_SWR {
                notes.push(format!(
                    "with lossy parts these settings leave SWR {left:.1}: expect to retune, \
                     and more loss than shown"
                ));
            }
            if network.network_q_raised {
                notes.push("tuner Q was raised: the chosen value cannot match this load".into());
            }
        }
    }
    Ok(Prediction {
        budget,
        used_measurement: measured.is_some(),
        notes,
    })
}

/// What the radio end of the coax shows for a simulated antenna impedance (before any tuner).
pub fn impedance_at_radio(a: &Antenna, freq_mhz: f64, simulated: Complex64) -> Option<Complex64> {
    let (coax, length_m) = coax_of(a).ok()??;
    let line = Line::new(
        50.0,
        coax.matched_loss_db(length_m, freq_mhz),
        length_m,
        coax.velocity_factor,
        freq_mhz,
    );
    Some(line.input_impedance(simulated / a.feed.impedance_ratio))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn efhw(extra: &str) -> Antenna {
        let text = format!(
            r#"
            name = "t"
            [[wire]]
            name = "w"
            start = [0.0, 0.0, 3.0]
            end = [20.0, 0.0, 3.0]
            diameter_mm = 1.0
            [feed]
            wire = "w"
            at = 0.0
            impedance_ratio = 49.0
            {extra}"#
        );
        Antenna::from_toml(&text).unwrap()
    }

    const SHARES: Shares = Shares {
        conductors: 0.05,
        ground: 0.5,
        far_field: 0.45,
    };

    fn at_14(a: &Antenna) -> Prediction {
        predict(a, 14.1, Complex64::new(1200.0, 700.0), SHARES, 100.0).unwrap()
    }

    #[test]
    fn guesses_and_mismatch_are_said_out_loud() {
        let p = at_14(&efhw(""));
        assert!(p.notes.iter().any(|n| n.contains("guess")));
        assert!(p.notes.iter().any(|n| n.contains("tuner")), "{:?}", p.notes);
        assert!(!p.used_measurement);
    }

    #[test]
    fn a_reading_is_used_only_near_its_frequency() {
        let near = "[measured]\nr_ohm = 50.0\nx_ohm = 0.0\nfreq_mhz = 14.12\nat = \"antenna\"";
        let p = at_14(&efhw(near));
        assert!(p.used_measurement && (p.budget.swr_at_antenna - 1.0).abs() < 1e-9);
        let far = near.replace("14.12", "7.1");
        let p = at_14(&efhw(&far));
        assert!(!p.used_measurement);
        assert!(p.notes.iter().any(|n| n.contains("not used")));
    }

    #[test]
    fn unknown_coax_is_an_error() {
        let negative = efhw("[feedline]\ncable = \"RG-8X\"\nlength_m = -1.0");
        assert!(check_station(&negative).is_err());
        assert!(check_station(&efhw("")).is_ok());
        let a = efhw("[feedline]\ncable = \"wet string\"\nlength_m = 10.0");
        assert!(predict(&a, 14.1, Complex64::new(50.0, 0.0), SHARES, 100.0).is_err());
        assert!(impedance_at_radio(&a, 14.1, Complex64::new(50.0, 0.0)).is_none());
    }
}

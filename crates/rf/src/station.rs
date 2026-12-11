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

/// The feedline's cable: one from the file's components (a manufacturer sheet) first, then
/// the built-in table.
fn coax_of(a: &Antenna) -> Result<Option<(Cable, f64)>, String> {
    a.feedline
        .as_ref()
        .map(|f| {
            a.components
                .coax(&f.cable)
                .map(Cable::from)
                .or_else(|| cable(&f.cable).cloned())
                .map(|c| (c, f.length_m))
                .ok_or_else(|| format!("unknown coax {:?}", f.cable))
        })
        .transpose()
}

/// A transformer from a sheet, and whether the frequency is outside what the sheet covers.
type SheetLoss<'a> = (&'a model::TransformerSpec, bool);

/// The transformer's loss at a frequency, and the sheet it came from if it did.
fn transformer_loss(a: &Antenna, freq_mhz: f64) -> Result<(f64, Option<SheetLoss<'_>>), String> {
    match &a.feed.transformer {
        None => Ok((a.feed.effective_transformer_loss_db(), None)),
        Some(name) => {
            let t = a
                .components
                .transformer(name)
                .ok_or_else(|| format!("no transformer {name:?} among the file's components"))?;
            let (loss, outside) = t.loss_at(freq_mhz);
            Ok((loss, Some((t, outside))))
        }
    }
}

const COAX_OHM: f64 = 50.0;

fn check_components(a: &Antenna) -> Result<(), String> {
    let rising = |t: &[[f64; 2]]| {
        !t.is_empty()
            && t.iter().all(|p| p[0] > 0.0 && p[1].is_finite())
            && t.windows(2).all(|w| w[0][0] < w[1][0])
    };
    for c in &a.components.coax {
        if !(rising(&c.loss_db_per_100m) && c.loss_db_per_100m.iter().all(|p| p[1] > 0.0)) {
            return Err(format!(
                "coax {}: loss table must be positive, rising frequency",
                c.name
            ));
        }
        if !(c.velocity_factor > 0.0 && c.velocity_factor <= 1.0) {
            return Err(format!("coax {}: velocity factor must be in 0..1", c.name));
        }
    }
    for t in &a.components.transformer {
        if !(rising(&t.loss_db) && t.loss_db.iter().all(|p| p[1] >= 0.0) && t.ratio > 0.0) {
            return Err(format!(
                "transformer {}: needs a positive ratio and a loss table, not negative, rising frequency",
                t.name
            ));
        }
    }
    if let Some(name) = &a.feed.transformer {
        let t = a
            .components
            .transformer(name)
            .ok_or_else(|| format!("no transformer {name:?} among the file's components"))?;
        if (t.ratio - a.feed.impedance_ratio).abs() > 1e-6 * t.ratio {
            return Err(format!(
                "transformer {} is {}:1 but the feed says {}:1",
                t.name, t.ratio, a.feed.impedance_ratio
            ));
        }
    }
    Ok(())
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
    check_components(a)?;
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
    let (transformer_loss_db, sheet) = transformer_loss(a, freq_mhz)?;
    let coax_sheet = a
        .feedline
        .as_ref()
        .and_then(|f| a.components.coax(&f.cable));
    let cable_range = coax.as_ref().map(|(c, _)| c.covers());
    let has_coax = coax.is_some();
    let lmr400 = coax.as_ref().is_some_and(|(c, _)| c.name == "LMR-400");
    let budget = budget(&Inputs {
        power_w,
        freq_mhz,
        antenna: simulated,
        ratio: a.feed.impedance_ratio,
        transformer_loss_db,
        coax,
        measured,
        shares,
        grounded: a.is_grounded(),
        tuner: tuner_of(a),
    })?;
    if let Some((t, outside)) = sheet {
        notes.push(format!(
            "transformer loss {transformer_loss_db:.2} dB from {} ({})",
            t.name,
            t.source.cite()
        ));
        if outside {
            notes.push(format!(
                "{freq_mhz} MHz is outside the {}-{} MHz its sheet covers: loss held at the \
                 nearest point",
                t.loss_db[0][0],
                t.loss_db[t.loss_db.len() - 1][0]
            ));
        }
    } else if a.feed.has_transformer() && a.feed.transformer_loss_db.is_none() {
        notes.push(format!(
            "transformer loss of {} dB is a guess",
            model::GUESSED_TRANSFORMER_LOSS_DB
        ));
    }
    if let Some(c) = coax_sheet {
        notes.push(format!("coax loss from {} ({})", c.name, c.source.cite()));
        if let Some((lo, hi)) = cable_range.filter(|(lo, hi)| freq_mhz < *lo || freq_mhz > *hi) {
            notes.push(format!(
                "{freq_mhz} MHz is outside the {lo}-{hi} MHz its sheet covers: loss \
                 extrapolated as the square root of frequency"
            ));
        }
    }
    if let Some(c) = coax_sheet.filter(|c| (c.z0_ohm - COAX_OHM).abs() > 1e-9) {
        notes.push(format!(
            "{} is {} ohm coax: modelled as {} ohm line, so it transforms the antenna's \
             impedance on the way down; SWR is against the radio's 50 ohm",
            c.name, c.z0_ohm, c.z0_ohm
        ));
    }
    if has_coax && (a.feed.z0_ohm - 50.0).abs() > 1e-9 {
        notes.push(format!(
            "coax figures assume 50 ohm cable, not the file's z0 of {} ohm",
            a.feed.z0_ohm
        ));
    }
    if coax_sheet.is_none() && lmr400 && freq_mhz < 50.0 {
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
/// The simulated feed impedance as it would read where a measurement was taken: on the 50
/// ohm side of any transformer at the antenna, or at the radio through the coax.
pub fn simulated_at(
    a: &Antenna,
    freq_mhz: f64,
    simulated: Complex64,
    at: model::MeasuredAt,
) -> Result<Complex64, String> {
    match at {
        model::MeasuredAt::Antenna => Ok(simulated / a.feed.impedance_ratio),
        model::MeasuredAt::Radio => {
            // an unknown cable is its own error, not "no coax"
            coax_of(a)?.ok_or_else(|| {
                "a reading at the radio needs the coax in the design: add the feedline \
                 (cable and length), or say the reading was taken at the antenna"
                    .to_string()
            })?;
            impedance_at_radio(a, freq_mhz, simulated).ok_or_else(|| "no coax".to_string())
        }
    }
}

pub fn impedance_at_radio(a: &Antenna, freq_mhz: f64, simulated: Complex64) -> Option<Complex64> {
    let (coax, length_m) = coax_of(a).ok()??;
    let line = Line::new(
        coax.z0_ohm,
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

    fn with_sheet_parts(ratio: f64, z0: f64) -> Antenna {
        let source = model::Source {
            title: "test sheet".into(),
            sheet_sha256: "ab".repeat(32),
            verified: true,
            pages: vec![1],
        };
        let mut a = efhw("[feedline]\ncable = \"Sheet coax@1\"\nlength_m = 30.48");
        a.feed.transformer = Some("Sheet unun@1".into());
        a.components.coax.push(model::CoaxSpec {
            name: "Sheet coax@1".into(),
            z0_ohm: z0,
            velocity_factor: 0.8,
            // 1 dB per 100 ft at 10 MHz is 3.2808 dB per 100 m
            loss_db_per_100m: vec![[1.0, 1.0], [10.0, 3.280_839_9], [100.0, 10.0]],
            source: source.clone(),
        });
        a.components.transformer.push(model::TransformerSpec {
            name: "Sheet unun@1".into(),
            ratio,
            loss_db: vec![[3.5, 0.2], [14.0, 0.4], [28.0, 0.8]],
            max_power_w: Some(100.0),
            source,
        });
        a
    }

    #[test]
    fn sheet_parts_replace_the_guess_and_say_where_they_came_from() {
        let a = with_sheet_parts(49.0, 50.0);
        check_station(&a).unwrap();
        let p = predict(&a, 7.0, Complex64::new(2450.0, 0.0), SHARES, 100.0).unwrap();
        // 7 MHz lies between 3.5 (0.2 dB) and 14 (0.4 dB)
        let t = p
            .budget
            .losses
            .iter()
            .find(|s| s.name == "Transformer")
            .unwrap();
        let through = 10f64.powf(-(0.2 + 0.2 * 3.5 / 10.5) / 10.0);
        let coax = p.budget.losses.iter().find(|s| s.name == "Coax").unwrap();
        assert!((t.watts - (100.0 - coax.watts) * (1.0 - through)).abs() < 1e-9);
        // 30.48 m is 100 ft: about 1 dB matched at 10 MHz
        assert!(
            (p.budget.coax_matched_loss_db - 1.0).abs() < 0.2,
            "{}",
            p.budget.coax_matched_loss_db
        );
        let notes = p.notes.join("\n");
        assert!(!notes.contains("guess"), "{notes}");
        assert!(notes.contains("Sheet unun@1") && notes.contains("test sheet, sheet abababab"));
        assert!(notes.contains("coax loss from Sheet coax@1"));
        let p = predict(&a, 50.0, Complex64::new(2450.0, 0.0), SHARES, 100.0).unwrap();
        assert!(
            p.notes.iter().any(|n| n.contains("outside the 3.5-28 MHz")),
            "{:?}",
            p.notes
        );
    }

    #[test]
    fn sheet_parts_must_fit_the_feed() {
        let e = check_station(&with_sheet_parts(64.0, 50.0)).unwrap_err();
        assert!(e.contains("64:1 but the feed says 49:1"), "{e}");
        // coax of any impedance is a line of that impedance, not refused
        check_station(&with_sheet_parts(49.0, 53.5)).unwrap();
        let mut a = with_sheet_parts(49.0, 50.0);
        a.feed.transformer = Some("missing".into());
        assert!(check_station(&a).is_err());
        // and the file round-trips with its parts
        let a = with_sheet_parts(49.0, 50.0);
        assert_eq!(Antenna::from_toml(&a.to_toml().unwrap()).unwrap(), a);
    }
}

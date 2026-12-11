//! 50 ohm coax from manufacturer datasheets (read 2026-11-28). Attenuation is the typical or
//! nominal matched-line figure in dB per 100 ft; real cable, especially old cable, differs.

use std::borrow::Cow;

const FEET_PER_METRE: f64 = 3.280_839_9;

#[derive(Clone, Debug)]
pub struct Cable {
    pub name: Cow<'static, str>,
    /// Characteristic impedance: 50 ohm for the built-ins, as rated for sheet coax.
    pub z0_ohm: f64,
    pub velocity_factor: f64,
    /// (MHz, dB per 100 ft), in frequency order.
    table: Cow<'static, [(f64, f64)]>,
}

pub const CABLES: [Cable; 5] = [
    // Belden 8259: catalog.belden.com/techdata/EN/8259_techdata.pdf
    Cable {
        name: Cow::Borrowed("RG-58"),
        z0_ohm: 50.0,
        velocity_factor: 0.66,
        table: Cow::Borrowed(&[
            (1.0, 0.4),
            (10.0, 1.5),
            (50.0, 3.7),
            (100.0, 5.4),
            (200.0, 8.1),
            (400.0, 12.4),
            (700.0, 17.7),
            (900.0, 21.1),
            (1000.0, 22.8),
        ]),
    },
    // Belden 9258: catalog.belden.com/techdata/EN/9258_techdata.pdf
    Cable {
        name: Cow::Borrowed("RG-8X"),
        z0_ohm: 50.0,
        velocity_factor: 0.82,
        table: Cow::Borrowed(&[
            (1.0, 0.3),
            (10.0, 0.9),
            (50.0, 2.1),
            (100.0, 3.1),
            (200.0, 4.5),
            (400.0, 6.6),
            (700.0, 9.1),
            (900.0, 10.7),
            (1000.0, 11.2),
        ]),
    },
    // Belden 8267: catalog.belden.com/techdata/EN/8267_techdata.pdf
    Cable {
        name: Cow::Borrowed("RG-213"),
        z0_ohm: 50.0,
        velocity_factor: 0.66,
        table: Cow::Borrowed(&[
            (1.0, 0.17),
            (10.0, 0.55),
            (50.0, 1.3),
            (100.0, 1.9),
            (200.0, 2.7),
            (400.0, 4.1),
            (700.0, 6.5),
            (900.0, 7.6),
            (1000.0, 8.0),
            (4000.0, 21.5),
        ]),
    },
    // Times Microwave sheet: cdn.shopify.com/s/files/1/1182/1008/files/LMR-240.pdf
    // Points below 30 MHz come from its formula, 0.242080 sqrt(F) + 0.000330 F.
    Cable {
        name: Cow::Borrowed("LMR-240"),
        z0_ohm: 50.0,
        velocity_factor: 0.84,
        table: Cow::Borrowed(&[
            (1.0, 0.242),
            (10.0, 0.769),
            (30.0, 1.3),
            (50.0, 1.7),
            (150.0, 3.0),
            (220.0, 3.7),
            (450.0, 5.3),
            (900.0, 7.6),
            (1500.0, 9.9),
            (2500.0, 12.9),
            (5800.0, 20.4),
        ]),
    },
    // Times Microwave via fairviewmicrowave.com/images/productPDF/LMR-400.pdf
    // The sheet starts at 50 MHz; HF values are extrapolated from there.
    Cable {
        name: Cow::Borrowed("LMR-400"),
        z0_ohm: 50.0,
        velocity_factor: 0.85,
        table: Cow::Borrowed(&[
            (50.0, 0.9),
            (150.0, 1.5),
            (220.0, 1.9),
            (450.0, 2.7),
            (900.0, 3.9),
            (1500.0, 5.1),
            (2500.0, 6.8),
            (5800.0, 10.8),
        ]),
    },
];

pub fn cable(name: &str) -> Option<&'static Cable> {
    CABLES.iter().find(|c| c.name.eq_ignore_ascii_case(name))
}

impl From<&model::CoaxSpec> for Cable {
    fn from(c: &model::CoaxSpec) -> Self {
        Cable {
            name: Cow::Owned(c.name.clone()),
            z0_ohm: c.z0_ohm,
            velocity_factor: c.velocity_factor,
            // per 100 m to per 100 ft
            table: c
                .loss_db_per_100m
                .iter()
                .map(|&[f, db]| (f, db / FEET_PER_METRE))
                .collect(),
        }
    }
}

impl Cable {
    /// Straight lines on a log-log scale between datasheet points. Outside them loss follows
    /// the square root of frequency, as conductor loss does.
    /// The frequencies its table covers, MHz.
    pub fn covers(&self) -> (f64, f64) {
        (self.table[0].0, self.table[self.table.len() - 1].0)
    }

    fn db_per_100ft(&self, freq_mhz: f64) -> f64 {
        let first = self.table[0];
        let last = self.table[self.table.len() - 1];
        if freq_mhz <= first.0 {
            return first.1 * (freq_mhz / first.0).sqrt();
        }
        if freq_mhz >= last.0 {
            return last.1 * (freq_mhz / last.0).sqrt();
        }
        let above = self.table.partition_point(|p| p.0 < freq_mhz).max(1);
        let ((f0, a0), (f1, a1)) = (self.table[above - 1], self.table[above]);
        let t = (freq_mhz / f0).ln() / (f1 / f0).ln();
        a0 * (a1 / a0).powf(t)
    }

    /// Loss of a matched run, in dB.
    pub fn matched_loss_db(&self, length_m: f64, freq_mhz: f64) -> f64 {
        self.db_per_100ft(freq_mhz) * length_m * FEET_PER_METRE / 100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datasheet_points_come_back_exactly() {
        for c in &CABLES {
            for &(f, db) in c.table.iter() {
                assert!((c.db_per_100ft(f) - db).abs() < 1e-9, "{} {f}", c.name);
            }
            let rising = c
                .table
                .windows(2)
                .all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1);
            assert!(rising, "{}", c.name);
        }
    }

    #[test]
    fn between_and_beyond_points() {
        let rg58 = cable("rg-58").unwrap();
        let mid = rg58.db_per_100ft(14.2);
        assert!((1.5..2.0).contains(&mid), "{mid}");
        let lmr400 = cable("LMR-400").unwrap();
        assert!((lmr400.db_per_100ft(12.5) - 0.45).abs() < 1e-9);
        // 100 ft is 30.48 m
        assert!((rg58.matched_loss_db(30.48, 10.0) - 1.5).abs() < 1e-4);
    }
}

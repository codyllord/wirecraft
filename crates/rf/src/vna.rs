//! Sweeps from a vector network analyser (a NanoVNA, say), read from Touchstone `.s1p` files.

use crate::{swr, Complex64};

/// One frequency of a one-port sweep, as impedance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub freq_mhz: f64,
    pub z: Complex64,
}

impl Point {
    pub fn swr(&self, z0_ohm: f64) -> f64 {
        swr(self.z, z0_ohm)
    }
}

/// A one-port sweep, in frequency order.
#[derive(Clone, Debug, PartialEq)]
pub struct Sweep {
    pub points: Vec<Point>,
}

/// Points beyond this are refused: a NanoVNA writes at most a few thousand.
const MAX_POINTS: usize = 100_000;

#[derive(Clone, Copy)]
enum Format {
    /// Magnitude and angle in degrees.
    Ma,
    /// Magnitude in dB and angle in degrees.
    Db,
    /// Real and imaginary.
    Ri,
}

#[derive(Clone, Copy, PartialEq)]
enum Parameter {
    S,
    Z,
}

impl Sweep {
    /// Read a Touchstone version 1 one-port file. The option line (`# MHz S MA R 50`, all
    /// parts optional) sets units, parameter (S or Z), number format and reference impedance;
    /// the defaults are GHz, S, MA and 50 ohm. `!` starts a comment.
    pub fn from_touchstone(text: &str) -> Result<Sweep, String> {
        let mut hz_per_unit = 1e9;
        let mut parameter = Parameter::S;
        let mut format = Format::Ma;
        let mut reference = 50.0;
        let mut options_seen = false;
        let mut points = Vec::new();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('!').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let at = |what: &str| format!("line {}: {what}", n + 1);
            if let Some(options) = line.strip_prefix('#') {
                if options_seen {
                    continue; // the standard says later option lines are ignored
                }
                options_seen = true;
                let mut words = options.split_whitespace();
                while let Some(w) = words.next() {
                    match w.to_ascii_uppercase().as_str() {
                        "HZ" => hz_per_unit = 1.0,
                        "KHZ" => hz_per_unit = 1e3,
                        "MHZ" => hz_per_unit = 1e6,
                        "GHZ" => hz_per_unit = 1e9,
                        "S" => parameter = Parameter::S,
                        "Z" => parameter = Parameter::Z,
                        "MA" => format = Format::Ma,
                        "DB" => format = Format::Db,
                        "RI" => format = Format::Ri,
                        "R" => {
                            reference = words
                                .next()
                                .and_then(|r| r.parse::<f64>().ok())
                                .filter(|r| *r > 0.0)
                                .ok_or_else(|| at("R needs a positive reference impedance"))?;
                        }
                        other => {
                            return Err(at(&format!(
                                "option {other:?}: only one-port S or Z files are read"
                            )))
                        }
                    }
                }
                continue;
            }
            let numbers: Vec<f64> = line
                .split_whitespace()
                .map(|t| t.parse::<f64>())
                .collect::<Result<_, _>>()
                .map_err(|_| at(&format!("not numbers: {line:?}")))?;
            if numbers.len() != 3 {
                return Err(at(&format!(
                    "{} numbers, not 3: this reads one-port (.s1p) files only",
                    numbers.len()
                )));
            }
            if !numbers.iter().all(|v| v.is_finite()) {
                return Err(at("a number is not finite"));
            }
            let (a, b) = (numbers[1], numbers[2]);
            let value = match format {
                Format::Ri => Complex64::new(a, b),
                Format::Ma => Complex64::from_polar(a, b.to_radians()),
                Format::Db => Complex64::from_polar(10f64.powf(a / 20.0), b.to_radians()),
            };
            let z = match parameter {
                // Z files are normalised to the reference impedance
                Parameter::Z => value * reference,
                Parameter::S => {
                    if (Complex64::new(1.0, 0.0) - value).norm() < 1e-12 {
                        return Err(at("S11 = 1 is an open circuit: no finite impedance"));
                    }
                    reference * (1.0 + value) / (1.0 - value)
                }
            };
            points.push(Point {
                freq_mhz: numbers[0] * hz_per_unit / 1e6,
                z,
            });
            if points.len() > MAX_POINTS {
                return Err(format!("more than {MAX_POINTS} points"));
            }
        }
        if points.is_empty() {
            return Err("no data in the file".into());
        }
        if points.windows(2).any(|w| w[1].freq_mhz <= w[0].freq_mhz) {
            return Err("frequencies must rise from line to line".into());
        }
        if points[0].freq_mhz <= 0.0 {
            return Err("frequencies must be positive".into());
        }
        Ok(Sweep { points })
    }

    /// The lowest SWR against `z0_ohm`, as (frequency, SWR).
    pub fn lowest_swr(&self, z0_ohm: f64) -> (f64, f64) {
        self.points
            .iter()
            .map(|p| (p.freq_mhz, p.swr(z0_ohm)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((f64::NAN, f64::NAN))
    }

    /// Impedance at a frequency inside the sweep, interpolated linearly between points. A
    /// frequency a rounding error past either end counts as the end.
    pub fn at(&self, freq_mhz: f64) -> Option<Complex64> {
        let (lo, hi) = self.range_mhz();
        let slack = 1e-9 * hi;
        let freq_mhz = if (lo - slack..lo).contains(&freq_mhz) {
            lo
        } else if (hi..=hi + slack).contains(&freq_mhz) {
            hi
        } else {
            freq_mhz
        };
        let i = self.points.partition_point(|p| p.freq_mhz < freq_mhz);
        let hi = self.points.get(i)?;
        if (hi.freq_mhz - freq_mhz).abs() < 1e-12 {
            return Some(hi.z);
        }
        let lo = self.points.get(i.checked_sub(1)?)?;
        let t = (freq_mhz - lo.freq_mhz) / (hi.freq_mhz - lo.freq_mhz);
        Some(lo.z + (hi.z - lo.z) * t)
    }

    pub fn range_mhz(&self) -> (f64, f64) {
        (
            self.points[0].freq_mhz,
            self.points[self.points.len() - 1].freq_mhz,
        )
    }
}

/// SWR is read against this, as the analyser and the radio do.
pub const REFERENCE_OHM: f64 = 50.0;
/// Simulated points across a measured range, at most.
pub const MAX_SIMULATED: u32 = 41;

/// A simulated impedance on both meshes, at the measurement plane.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub freq_mhz: f64,
    /// Interpolated from the sweep at this frequency.
    pub measured: Complex64,
    /// Finer mesh: the better estimate.
    pub simulated: Complex64,
    pub simulated_coarse: Complex64,
}

impl Row {
    /// The two meshes agree within `max_change` (relative), e.g. nec::MAX_IMPEDANCE_CHANGE.
    pub fn converged(&self, max_change: f64) -> bool {
        (self.simulated - self.simulated_coarse).norm() / self.simulated.norm() <= max_change
    }
}

/// A measured sweep beside the simulation of the same range.
#[derive(Clone, Debug)]
pub struct Comparison {
    pub rows: Vec<Row>,
    /// (MHz, SWR) of the lowest SWR: measured, simulated on the finer mesh, and on the coarser.
    pub measured_lowest: (f64, f64),
    pub simulated_lowest: (f64, f64),
    pub coarse_lowest: (f64, f64),
    /// Simulated points are this far apart, which limits where the simulated minimum can be.
    pub step_mhz: f64,
}

impl Comparison {
    /// How far the simulated lowest-SWR frequency is from the measured one, percent of it.
    pub fn shift_pct(&self) -> f64 {
        100.0 * (self.simulated_lowest.0 - self.measured_lowest.0) / self.measured_lowest.0
    }

    /// Share of rows where the meshes agree within `max_change`.
    pub fn converged_share(&self, max_change: f64) -> f64 {
        let n = self.rows.iter().filter(|r| r.converged(max_change)).count();
        n as f64 / self.rows.len().max(1) as f64
    }
}

/// The frequencies to simulate a measured sweep at: evenly over its range, at most `max`
/// (and `MAX_SIMULATED`), as (start, step, count). `frequencies` lists them.
pub fn frequencies((start, step, count): (f64, f64, u32)) -> Vec<f64> {
    (0..count).map(|i| start + step * f64::from(i)).collect()
}

pub fn simulation_points(measured: &Sweep, max: u32) -> (f64, f64, u32) {
    let (lo, hi) = measured.range_mhz();
    let count = (measured.points.len() as u32).clamp(1, max.clamp(2, MAX_SIMULATED));
    if count == 1 {
        return (lo, 0.0, 1);
    }
    (lo, (hi - lo) / f64::from(count - 1), count)
}

/// Line up `measured` with simulated feed impedances on both meshes at `freqs` (the
/// frequencies asked for: the engine's listing rounds them to 5 figures), carried to where
/// the measurement was taken.
pub fn compare(
    a: &model::Antenna,
    measured: &Sweep,
    at: model::MeasuredAt,
    freqs: &[f64],
    coarse: &[Complex64],
    fine: &[Complex64],
) -> Result<Comparison, String> {
    if coarse.len() != freqs.len() || fine.len() != freqs.len() || freqs.is_empty() {
        return Err("the simulation did not cover every frequency".into());
    }
    let mut rows = Vec::new();
    for ((&freq_mhz, &z_fine), &z_coarse) in freqs.iter().zip(fine).zip(coarse) {
        rows.push(Row {
            freq_mhz,
            measured: measured
                .at(freq_mhz)
                .ok_or_else(|| format!("{freq_mhz} MHz is outside the measured sweep"))?,
            simulated: crate::simulated_at(a, freq_mhz, z_fine, at)?,
            simulated_coarse: crate::simulated_at(a, freq_mhz, z_coarse, at)?,
        });
    }
    let lowest = |z: fn(&Row) -> Complex64| {
        rows.iter()
            .map(|r| (r.freq_mhz, swr(z(r), REFERENCE_OHM)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((f64::NAN, f64::NAN))
    };
    let step_mhz = if rows.len() > 1 {
        rows[1].freq_mhz - rows[0].freq_mhz
    } else {
        0.0
    };
    Ok(Comparison {
        measured_lowest: measured.lowest_swr(REFERENCE_OHM),
        simulated_lowest: lowest(|r| r.simulated),
        coarse_lowest: lowest(|r| r.simulated_coarse),
        step_mhz,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Complex64, b: Complex64) -> bool {
        (a - b).norm() < 1e-6 * b.norm().max(1.0)
    }

    #[test]
    fn nanovna_saver_style_file_is_read() {
        // as NanoVNA-Saver writes it: Hz, S, RI, 50 ohm
        let text = "! NanoVNA sweep\n# HZ S RI R 50\n\
                    7000000 0.2 0.0\n7100000 0.0 0.0\n7200000 -0.2 0.1\n";
        let s = Sweep::from_touchstone(text).unwrap();
        assert_eq!(s.points.len(), 3);
        assert!((s.points[0].freq_mhz - 7.0).abs() < 1e-12);
        // gamma 0.2 is 75 ohm; gamma 0 is a match
        assert!(near(s.points[0].z, Complex64::new(75.0, 0.0)));
        assert!(near(s.points[1].z, Complex64::new(50.0, 0.0)));
        assert_eq!(s.lowest_swr(50.0).0, 7.1);
        assert!((s.points[0].swr(50.0) - 1.5).abs() < 1e-9);
    }

    #[test]
    fn formats_units_and_reference_all_agree() {
        // the same gamma (0.5 at 90 degrees) written three ways, at 75 ohm reference
        let z = 75.0 * (1.0 + Complex64::new(0.0, 0.5)) / (1.0 - Complex64::new(0.0, 0.5));
        let db = 20.0 * 0.5f64.log10();
        for text in [
            "# MHz S RI R 75\n14.1 0 0.5\n".to_string(),
            "# MHz S MA R 75\n14.1 0.5 90\n".to_string(),
            format!("# kHz S DB R 75\n14100 {db} 90\n"),
            format!("# MHz Z RI R 75\n14.1 {} {}\n", z.re / 75.0, z.im / 75.0),
        ] {
            let s = Sweep::from_touchstone(&text).unwrap();
            assert!((s.points[0].freq_mhz - 14.1).abs() < 1e-9, "{text}");
            assert!(near(s.points[0].z, z), "{text}: {}", s.points[0].z);
        }
        // no option line: GHz, S, MA, 50 ohm
        let s = Sweep::from_touchstone("0.0141 0 0\n").unwrap();
        assert!((s.points[0].freq_mhz - 14.1).abs() < 1e-9);
        assert!(near(s.points[0].z, Complex64::new(50.0, 0.0)));
    }

    #[test]
    fn two_port_and_broken_files_are_refused() {
        let two_port = "# MHz S RI R 50\n7.0 0.1 0 0.9 0 0.9 0 0.1 0\n";
        assert!(Sweep::from_touchstone(two_port)
            .unwrap_err()
            .contains("one-port"));
        assert!(Sweep::from_touchstone("# MHz S RI\n7.0 1 0\n")
            .unwrap_err()
            .contains("open circuit"));
        assert!(Sweep::from_touchstone("# MHz S RI\n7.1 0 0\n7.0 0 0\n").is_err());
        assert!(Sweep::from_touchstone("! nothing\n").is_err());
        assert!(Sweep::from_touchstone("# MHz Y RI\n7 0 0\n").is_err());
    }

    #[test]
    fn a_simulation_that_matches_the_measurement_shows_no_shift() {
        let a = model::Antenna::from_toml(
            "name = \"t\"\n[[wire]]\nname = \"w\"\nstart = [0, -5, 10]\nend = [0, 5, 10]\n\
             diameter_mm = 2\n[feed]\nwire = \"w\"\nat = 0.5\n",
        )
        .unwrap();
        // a resonance at 7.1 MHz: R 50, X crossing zero
        let z = |f: f64| Complex64::new(50.0, 400.0 * (f - 7.1));
        let mut text = String::from("# MHz Z RI R 50\n");
        for i in 0..=20 {
            let f = 7.0 + 0.01 * f64::from(i);
            text.push_str(&format!("{f} {} {}\n", z(f).re / 50.0, z(f).im / 50.0));
        }
        let m = Sweep::from_touchstone(&text).unwrap();
        let points = simulation_points(&m, MAX_SIMULATED);
        assert_eq!(points.2, 21);
        let freqs = frequencies(points);
        let sim: Vec<Complex64> = freqs.iter().map(|&f| z(f)).collect();
        let c = compare(&a, &m, model::MeasuredAt::Antenna, &freqs, &sim, &sim).unwrap();
        assert!(c.shift_pct().abs() < 1e-6, "{}", c.shift_pct());
        assert!((c.measured_lowest.0 - 7.1).abs() < 1e-9);
        assert_eq!(c.converged_share(0.05), 1.0);
        // a reading at the radio needs the coax
        let e = compare(&a, &m, model::MeasuredAt::Radio, &freqs, &sim, &sim).unwrap_err();
        assert!(e.contains("needs the coax"), "{e}");
    }

    #[test]
    fn rebuilt_end_points_land_inside_the_sweep() {
        // 14027081 Hz to 30557630 Hz in 11 points: the last rebuilt point is an ulp past
        let mut text = String::from("# HZ Z RI R 1\n");
        for i in 0..=100u64 {
            text.push_str(&format!(
                "{} 50 0\n",
                14_027_081 + i * (30_557_630 - 14_027_081) / 100
            ));
        }
        let m = Sweep::from_touchstone(&text).unwrap();
        for f in frequencies(simulation_points(&m, 11)) {
            assert!(m.at(f).is_some(), "{f}");
        }
    }

    #[test]
    fn a_reflection_past_one_is_not_a_good_match() {
        // |S11| a little over 1, as an uncalibrated NanoVNA can give near an open
        let s = Sweep::from_touchstone("# MHz S MA R 50\n7.0 1.02 5\n7.1 0.2 0\n").unwrap();
        assert!(s.points[0].swr(50.0).is_infinite());
        assert_eq!(s.lowest_swr(50.0).0, 7.1);
    }

    #[test]
    fn interpolates_inside_the_sweep_only() {
        let s = Sweep::from_touchstone("# MHz Z RI R 1\n7.0 40 0\n7.2 60 20\n").unwrap();
        assert!(near(s.at(7.1).unwrap(), Complex64::new(50.0, 10.0)));
        assert!(near(s.at(7.0).unwrap(), Complex64::new(40.0, 0.0)));
        assert!(s.at(6.9).is_none() && s.at(7.3).is_none());
    }
}

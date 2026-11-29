//! Parser for the NEC-2 output listing, as written by nec2++ and nec2c.

use crate::Error;

#[derive(Clone, Copy, Debug)]
pub struct Impedance {
    pub r_ohm: f64,
    pub x_ohm: f64,
}

impl Impedance {
    /// Standing wave ratio against a purely resistive reference.
    pub fn swr(self, z0_ohm: f64) -> f64 {
        let num = (self.r_ohm - z0_ohm).hypot(self.x_ohm);
        let den = (self.r_ohm + z0_ohm).hypot(self.x_ohm);
        let gamma = num / den;
        (1.0 + gamma) / (1.0 - gamma)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PowerBudget {
    pub input_w: f64,
    /// Input minus wire and load losses. This does NOT account for ground absorption.
    pub radiated_w: f64,
    pub structure_loss_w: f64,
    pub network_loss_w: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct PatternPoint {
    /// From the zenith.
    pub theta_deg: f64,
    /// From +x towards +y.
    pub phi_deg: f64,
    pub gain_dbi: f64,
}

#[derive(Clone, Debug)]
pub struct FreqResult {
    pub freq_mhz: f64,
    pub feed: Impedance,
    pub power: PowerBudget,
    pub pattern: Vec<PatternPoint>,
    /// Average power gain and the solid angle (steradians) it was taken over.
    average: Option<(f64, f64)>,
}

impl FreqResult {
    /// Share of input power that reaches the far field, found by integrating the pattern.
    /// Over real ground this is the efficiency including ground loss.
    pub fn far_field_fraction(&self) -> Option<f64> {
        self.average
            .map(|(gain, sr)| gain * sr / (4.0 * std::f64::consts::PI))
    }

    pub fn peak(&self) -> Option<PatternPoint> {
        self.pattern
            .iter()
            .copied()
            .max_by(|a, b| a.gain_dbi.total_cmp(&b.gain_dbi))
    }
}

#[derive(PartialEq)]
enum Section {
    Other,
    Feed,
    Power,
    Pattern,
}

fn number(s: &str) -> Result<f64, Error> {
    s.trim()
        .parse()
        .map_err(|_| Error::Parse(format!("not a number: {s:?}")))
}

/// First token after `marker`, skipping `=` and `:`.
fn value_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = &line[line.find(marker)? + marker.len()..];
    rest.trim_start_matches([' ', '=', ':'])
        .split_whitespace()
        .next()
}

fn leading_numbers(line: &str, n: usize) -> Option<Vec<f64>> {
    let v: Vec<f64> = line
        .split_whitespace()
        .take(n)
        .map_while(|t| t.parse().ok())
        .collect();
    (v.len() == n).then_some(v)
}

fn read_power(power: &mut PowerBudget, line: &str) -> Result<(), Error> {
    let fields = [
        ("INPUT POWER", &mut power.input_w),
        ("RADIATED POWER", &mut power.radiated_w),
        ("STRUCTURE LOSS", &mut power.structure_loss_w),
        ("NETWORK LOSS", &mut power.network_loss_w),
    ];
    for (marker, slot) in fields {
        if let Some(v) = value_after(line, marker) {
            *slot = number(v)?;
        }
    }
    Ok(())
}

fn read_average(line: &str) -> Result<(f64, f64), Error> {
    let bad = || Error::Parse(format!("average gain line: {line:?}"));
    let gain = number(value_after(line, "AVERAGE POWER GAIN").ok_or_else(bad)?)?;
    let open = line.find('(').ok_or_else(bad)?;
    let close = line.find(")*PI").ok_or_else(bad)?;
    let in_pi = number(line.get(open + 1..close).ok_or_else(bad)?)?;
    Ok((gain, in_pi * std::f64::consts::PI))
}

/// Parse a whole listing into one result per frequency.
pub fn parse(listing: &str) -> Result<Vec<FreqResult>, Error> {
    let mut results: Vec<FreqResult> = Vec::new();
    let mut freq_mhz = None;
    let mut section = Section::Other;
    for line in listing.lines() {
        // the "FREQUENCY" banner is dashed; only the value line has a unit
        if line.contains("FREQUENCY") && line.to_ascii_uppercase().contains("MHZ") {
            if let Some(v) = value_after(line, "FREQUENCY") {
                freq_mhz = v.parse().ok().or(freq_mhz);
                section = Section::Other;
            }
        } else if line.contains("ANTENNA INPUT PARAMETERS") {
            section = Section::Feed;
        } else if line.contains("POWER BUDGET") {
            section = Section::Power;
        } else if line.contains("RADIATION PATTERNS") {
            section = Section::Pattern;
        } else if line.contains("AVERAGE POWER GAIN") {
            let last = results
                .last_mut()
                .ok_or_else(|| Error::Parse("average gain before any result".into()))?;
            last.average = Some(read_average(line)?);
            section = Section::Other;
        } else if section == Section::Feed {
            // tag, segment, V, I, Z, Y, power: only the first source is kept
            if let Some(v) = leading_numbers(line, 11) {
                results.push(FreqResult {
                    freq_mhz: freq_mhz
                        .ok_or_else(|| Error::Parse("no frequency before impedance".into()))?,
                    feed: Impedance {
                        r_ohm: v[6],
                        x_ohm: v[7],
                    },
                    power: PowerBudget::default(),
                    pattern: Vec::new(),
                    average: None,
                });
                section = Section::Other;
            }
        } else if let Some(last) = results.last_mut() {
            if section == Section::Power {
                read_power(&mut last.power, line)?;
            } else if section == Section::Pattern {
                // theta, phi, vertical, horizontal, total
                if let Some(v) = leading_numbers(line, 5) {
                    last.pattern.push(PatternPoint {
                        theta_deg: v[0],
                        phi_deg: v[1],
                        gain_dbi: v[4],
                    });
                }
            }
        }
    }
    if results.is_empty() {
        return Err(Error::Parse("no results in listing".into()));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(listing: &str) {
        let r = parse(listing).unwrap();
        assert_eq!(r.len(), 2);
        assert!((r[0].freq_mhz - 14.0).abs() < 1e-9 && (r[1].freq_mhz - 14.2).abs() < 1e-9);
        assert!((r[1].feed.r_ohm - 66.90).abs() < 0.05);
        assert!((r[1].feed.x_ohm + 44.62).abs() < 0.05);
        assert!(r[1].power.input_w > r[1].power.radiated_w);
        assert!(r[1].power.structure_loss_w > 0.0);
        assert_eq!(r[1].pattern.len(), 7 * 25);
        let fraction = r[1].far_field_fraction().unwrap();
        assert!((0.5..0.9).contains(&fraction), "{fraction}");
    }

    #[test]
    fn parses_necpp_listing() {
        check(include_str!("../testdata/dipole.necpp.txt"));
    }

    #[test]
    fn parses_nec2c_listing() {
        check(include_str!("../testdata/dipole.nec2c.txt"));
    }

    #[test]
    fn empty_listing_is_an_error() {
        assert!(parse("NEC++ Runtime Error:\n").is_err());
    }

    #[test]
    fn swr_of_matched_and_mismatched_loads() {
        let z = |r_ohm, x_ohm| Impedance { r_ohm, x_ohm };
        assert!((z(50.0, 0.0).swr(50.0) - 1.0).abs() < 1e-12);
        assert!((z(100.0, 0.0).swr(50.0) - 2.0).abs() < 1e-12);
        assert!((z(25.0, 0.0).swr(50.0) - 2.0).abs() < 1e-12);
    }
}

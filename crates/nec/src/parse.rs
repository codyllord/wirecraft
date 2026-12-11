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

/// Gains this close to the maximum count as equal to it.
const TIE_DB: f64 = 0.01;
const STEEPEST_CUT_DEG: f64 = 70.0;
const FALLBACK_ELEVATION_DEG: f64 = 30.0;

/// Shares of the input power. Network (transmission line) loss is not included yet.
#[derive(Clone, Copy, Debug)]
pub struct Losses {
    pub conductors: f64,
    pub ground: f64,
    pub far_field: f64,
}

/// Current at the middle of one segment.
#[derive(Clone, Copy, Debug)]
pub struct SegmentCurrent {
    /// Wire tag; segments of a wire are listed in order from its start.
    pub tag: u32,
    pub magnitude_a: f64,
    pub phase_deg: f64,
}

#[derive(Clone, Debug)]
pub struct FreqResult {
    pub freq_mhz: f64,
    pub feed: Impedance,
    pub power: PowerBudget,
    pub pattern: Vec<PatternPoint>,
    pub currents: Vec<SegmentCurrent>,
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

    /// Where the input power goes. `None` without a pattern.
    pub fn losses(&self) -> Option<Losses> {
        let far_field = self.far_field_fraction()?;
        let input = self.power.input_w;
        Some(Losses {
            conductors: self.power.structure_loss_w / input,
            // whatever was radiated but did not reach the sky went into the ground
            ground: (self.power.radiated_w / input - far_field).max(0.0),
            far_field,
        })
    }

    /// Gain around the compass at one zenith angle, as (azimuth, dBi) in degrees.
    pub fn azimuth_cut(&self, theta_deg: f64) -> Vec<(f64, f64)> {
        self.pattern
            .iter()
            .filter(|p| (p.theta_deg - theta_deg).abs() < 0.01)
            .map(|p| (p.phi_deg, p.gain_dbi))
            .collect()
    }

    /// Vertical slice through azimuth `phi_deg` and its opposite, as (angle, dBi): 0 is the
    /// horizon towards `phi_deg`, 90 the zenith, 180 the horizon behind. Ordered by angle.
    pub fn elevation_cut(&self, phi_deg: f64) -> Vec<(f64, f64)> {
        let behind = (phi_deg + 180.0) % 360.0;
        let at = |p: &PatternPoint, phi: f64| (p.phi_deg - phi).abs() < 0.01;
        let mut cut: Vec<(f64, f64)> = self
            .pattern
            .iter()
            .filter_map(|p| {
                if at(p, phi_deg % 360.0) {
                    Some((90.0 - p.theta_deg, p.gain_dbi))
                } else if at(p, behind) {
                    // the zenith and nadir are already in the forward half
                    let angle = 90.0 + p.theta_deg;
                    (p.theta_deg > 0.0 && p.theta_deg < 180.0).then_some((angle, p.gain_dbi))
                } else {
                    None
                }
            })
            .collect();
        cut.sort_by(|a, b| a.0.total_cmp(&b.0));
        cut
    }

    /// Gain at `elevation_deg` above the horizon towards `azimuth_deg`, if the pattern has a
    /// sample there (the grid is every 5 degrees; nothing is interpolated).
    pub fn gain_at(&self, elevation_deg: f64, azimuth_deg: f64) -> Option<f64> {
        let theta = 90.0 - elevation_deg;
        let phi = azimuth_deg.rem_euclid(360.0);
        self.pattern
            .iter()
            .find(|p| {
                let d = (p.phi_deg.rem_euclid(360.0) - phi).abs();
                (p.theta_deg - theta).abs() < 0.01 && d.min(360.0 - d) < 0.01
            })
            .map(|p| p.gain_dbi)
    }

    /// The strongest direction at `elevation_deg` above the horizon, as (azimuth, dBi), if
    /// the pattern has samples there. Ties go to the smallest azimuth.
    pub fn best_at_elevation(&self, elevation_deg: f64) -> Option<(f64, f64)> {
        let ring = self.azimuth_cut(90.0 - elevation_deg);
        let max = ring.iter().map(|s| s.1).max_by(f64::total_cmp)?;
        ring.into_iter()
            .filter(|s| s.1 >= max - TIE_DB)
            .map(|(phi, _)| (phi.rem_euclid(360.0), max))
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Strongest direction. Patterns often have whole circles of equal maxima (a dipole in
    /// free space); of those, the one nearest the horizon is the useful answer.
    pub fn peak(&self) -> Option<PatternPoint> {
        let max = self
            .pattern
            .iter()
            .map(|p| p.gain_dbi)
            .max_by(f64::total_cmp)?;
        self.pattern
            .iter()
            .copied()
            .filter(|p| p.gain_dbi >= max - TIE_DB)
            .min_by(|a, b| {
                (a.theta_deg - 90.0)
                    .abs()
                    .total_cmp(&(b.theta_deg - 90.0).abs())
            })
    }

    /// Where to slice the pattern: (zenith angle for the azimuth cut, azimuth for the
    /// elevation cut). A cut taken almost overhead says nothing, so for those patterns the
    /// slices go through the strongest direction at 30 degrees elevation instead.
    pub fn cut_angles(&self) -> Option<(f64, f64)> {
        let peak = self.peak()?;
        if (90.0 - peak.theta_deg).abs() <= STEEPEST_CUT_DEG {
            return Some((peak.theta_deg, peak.phi_deg));
        }
        let theta = 90.0 - FALLBACK_ELEVATION_DEG;
        let (phi, _) = self
            .azimuth_cut(theta)
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        Some((theta, phi))
    }
}

#[derive(PartialEq)]
enum Section {
    Other,
    Feed,
    Power,
    Pattern,
    Currents,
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
        } else if line.contains("CURRENTS AND LOCATION") {
            section = Section::Currents;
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
                    currents: Vec::new(),
                    average: None,
                });
                section = Section::Other;
            }
        } else if let Some(last) = results.last_mut() {
            if section == Section::Power {
                read_power(&mut last.power, line)?;
            } else if section == Section::Currents {
                // segment, tag, x, y, z, length, real, imaginary, magnitude, phase
                if let Some(v) = leading_numbers(line, 10) {
                    last.currents.push(SegmentCurrent {
                        tag: v[1] as u32,
                        magnitude_a: v[8],
                        phase_deg: v[9],
                    });
                }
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
        for result in &r {
            assert_eq!(result.currents.len(), 21, "one per segment");
        }
        // a centre-fed dipole: strongest in the middle, faint at the ends
        let middle = r[1].currents[10].magnitude_a;
        assert!(r[1]
            .currents
            .iter()
            .all(|c| c.tag == 1 && c.magnitude_a <= middle));
        assert!(r[1].currents[0].magnitude_a < 0.2 * middle);
        let fraction = r[1].far_field_fraction().unwrap();
        assert!((0.5..0.9).contains(&fraction), "{fraction}");
        // every sample can be read back by elevation and azimuth, and nothing between them
        for p in &r[1].pattern {
            let elevation = 90.0 - p.theta_deg;
            assert_eq!(r[1].gain_at(elevation, p.phi_deg), Some(p.gain_dbi));
            assert_eq!(r[1].gain_at(elevation, p.phi_deg + 360.0), Some(p.gain_dbi));
            let (_, best) = r[1].best_at_elevation(elevation).unwrap();
            assert!(best >= p.gain_dbi);
        }
        assert_eq!(r[1].gain_at(12.5, 0.0), None);
        assert_eq!(r[1].best_at_elevation(12.5), None);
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
    fn cuts_cover_the_circle() {
        let r = &parse(include_str!("../testdata/dipole.necpp.txt")).unwrap()[1];
        assert_eq!(r.azimuth_cut(45.0).len(), 25);
        let elevation = r.elevation_cut(0.0);
        assert_eq!(elevation.len(), 13);
        assert_eq!((elevation[0].0, elevation[12].0), (0.0, 180.0));
        let losses = r.losses().unwrap();
        let total = losses.conductors + losses.ground + losses.far_field;
        assert!((total - 1.0).abs() < 1e-3, "{total}");
    }

    fn result_with(points: &[(f64, f64, f64)]) -> FreqResult {
        let mut r = parse(include_str!("../testdata/dipole.necpp.txt"))
            .unwrap()
            .remove(0);
        r.pattern = points
            .iter()
            .map(|&(theta_deg, phi_deg, gain_dbi)| PatternPoint {
                theta_deg,
                phi_deg,
                gain_dbi,
            })
            .collect();
        r
    }

    #[test]
    fn equal_maxima_resolve_towards_the_horizon() {
        let r = result_with(&[(180.0, 0.0, 2.15), (90.0, 0.0, 2.15), (0.0, 0.0, 2.15)]);
        assert_eq!(r.peak().unwrap().theta_deg, 90.0);
    }

    #[test]
    fn overhead_peaks_are_not_cut_overhead() {
        let r = result_with(&[(0.0, 0.0, 6.0), (60.0, 0.0, 1.0), (60.0, 90.0, 3.0)]);
        assert_eq!(r.cut_angles(), Some((60.0, 90.0)));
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

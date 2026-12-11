//! Read a NEC-2 deck written by another tool into an antenna.
//!
//! Cards that would change the geometry and are not understood are errors, since the result
//! would be a different antenna. Others are skipped with a warning.

use crate::Error;
use model::{Antenna, Feed, Ground, Load, Wire};

pub struct Imported {
    pub antenna: Antenna,
    /// The first frequency the deck asks for.
    pub freq_mhz: Option<f64>,
    /// What was left out or changed.
    pub warnings: Vec<String>,
}

struct Card<'a> {
    name: String,
    fields: Vec<&'a str>,
    /// Everything after the card name, as written.
    rest: &'a str,
    line: usize,
}

impl Card<'_> {
    /// Numeric field `i`, or 0 if the card stops short, as NEC treats it.
    fn number(&self, i: usize) -> Result<f64, Error> {
        self.fields.get(i).map_or(Ok(0.0), |text| {
            text.parse().map_err(|_| {
                Error::Deck(format!(
                    "line {}: {} has a bad number {text:?}",
                    self.line, self.name
                ))
            })
        })
    }

    fn integer(&self, i: usize) -> Result<i64, Error> {
        self.number(i).map(|v| v as i64)
    }
}

/// A wire as read, with the NEC tag it carried.
struct Read {
    tag: i64,
    wire: Wire,
    segments: u32,
}

#[derive(Default)]
struct Builder {
    wires: Vec<Read>,
    feed: Option<(i64, i64)>,
    loads: Vec<(i64, i64, i64, i64, [f64; 3])>,
    ground: Ground,
    conductivity: Option<f64>,
    freq_mhz: Option<f64>,
    name: String,
    warnings: Vec<String>,
}

impl Builder {
    fn wire(&mut self, c: &Card<'_>) -> Result<(), Error> {
        let tag = c.integer(0)?;
        let segments = c.integer(1)?;
        let radius = c.number(8)?;
        if !(1..=10_000).contains(&segments) || radius <= 0.0 {
            return Err(Error::Deck(format!(
                "line {}: wire needs segments and a radius (tapered wires are not supported)",
                c.line
            )));
        }
        let point = |at: usize| -> Result<[f64; 3], Error> {
            Ok([c.number(at)?, c.number(at + 1)?, c.number(at + 2)?])
        };
        let mut name = format!("w{tag}");
        while self.wires.iter().any(|w| w.wire.name == name) {
            name.push('b');
        }
        let segments = segments as u32;
        self.wires.push(Read {
            tag,
            segments,
            wire: Wire {
                name,
                start: point(2)?,
                end: point(5)?,
                diameter_mm: radius * 2000.0,
                segments: Some(segments),
            },
        });
        Ok(())
    }

    fn scale(&mut self, factor: f64) {
        for w in &mut self.wires {
            w.wire.start = w.wire.start.map(|v| v * factor);
            w.wire.end = w.wire.end.map(|v| v * factor);
            w.wire.diameter_mm *= factor;
        }
    }

    fn ground(&mut self, c: &Card<'_>) -> Result<(), Error> {
        self.ground = match c.integer(0)? {
            -1 => Ground::Free {},
            1 => Ground::Perfect {},
            0 | 2 => Ground::Real {
                permittivity: c.number(4)?,
                conductivity_s_m: c.number(5)?,
            },
            other => return Err(Error::Deck(format!("ground type {other} is not supported"))),
        };
        if c.integer(1)? != 0 {
            self.warnings.push("ground radial screen ignored".into());
        }
        Ok(())
    }

    fn load(&mut self, c: &Card<'_>) -> Result<(), Error> {
        let kind = c.integer(0)?;
        match kind {
            0 | 1 => {
                let values = [c.number(4)?, c.number(5)?, c.number(6)?];
                let (tag, from, to) = (c.integer(1)?, c.integer(2)?, c.integer(3)?);
                self.loads.push((kind, tag, from, to, values));
            }
            5 if c.integer(1)? == 0 => self.conductivity = Some(c.number(4)?),
            _ => self
                .warnings
                .push(format!("line {}: load type {kind} ignored", c.line)),
        }
        Ok(())
    }

    fn card(&mut self, c: &Card<'_>) -> Result<(), Error> {
        match c.name.as_str() {
            "CM" if self.name.is_empty() => self.name = c.rest.trim().to_string(),
            "CM" | "CE" | "GE" | "EN" | "XQ" | "RP" | "PT" | "EK" => {}
            "GW" => self.wire(c)?,
            "GS" => self.scale(c.number(2)?),
            "GN" => self.ground(c)?,
            "LD" => self.load(c)?,
            "EX" if c.integer(0)? == 0 && self.feed.is_none() => {
                self.feed = Some((c.integer(1)?, c.integer(2)?));
            }
            "EX" => self
                .warnings
                .push("only one voltage source is supported; others ignored".into()),
            "FR" => self.freq_mhz = self.freq_mhz.or(Some(c.number(4)?)),
            // these move, copy or add metal, or connect lines and networks: skipping one would
            // give a different antenna
            "GA" | "GH" | "GM" | "GX" | "GR" | "GC" | "GF" | "SP" | "SM" | "SC" | "TL" | "NT" => {
                return Err(Error::Deck(format!(
                    "line {}: the {} card is not supported",
                    c.line, c.name
                )));
            }
            other => self
                .warnings
                .push(format!("line {}: {other} card ignored", c.line)),
        }
        Ok(())
    }

    /// The wire and fraction along it for NEC's (tag, segment). Tag 0 counts all segments.
    fn locate(&self, tag: i64, segment: i64) -> Option<(usize, f64)> {
        let mut left = segment;
        for (i, w) in self.wires.iter().enumerate() {
            if tag != 0 && w.tag != tag {
                continue;
            }
            let count = i64::from(w.segments);
            if (1..=count).contains(&left) {
                return Some((i, (left as f64 - 0.5) / count as f64));
            }
            left -= count;
        }
        None
    }

    fn loads(&mut self) -> Result<Vec<Load>, Error> {
        let mut out = Vec::new();
        for &(kind, tag, from, to, [r, l, c]) in &self.loads {
            // a range of segments becomes one load on each; zeros mean the whole tag
            let all: i64 = self
                .wires
                .iter()
                .filter(|w| tag == 0 || w.tag == tag)
                .map(|w| i64::from(w.segments))
                .sum();
            // both zero means every segment; a lone first number means just that one
            let (from, to) = match (from, to) {
                (0, 0) => (1, all),
                (from, 0) => (from, from),
                (from, to) => (from.max(1), to),
            };
            if from > to {
                return Err(Error::Deck(format!(
                    "a load on tag {tag} covers no segments"
                )));
            }
            if to - from > 500 {
                return Err(Error::Deck("a load covers too many segments".into()));
            }
            for segment in from..=to {
                let (i, at) = self
                    .locate(tag, segment)
                    .ok_or_else(|| Error::Deck(format!("load on missing segment {segment}")))?;
                out.push(Load {
                    wire: self.wires[i].wire.name.clone(),
                    at,
                    r_ohm: r,
                    l_uh: l * 1e6,
                    c_pf: c * 1e12,
                    parallel: kind == 1,
                    q: None,
                });
            }
        }
        Ok(out)
    }

    fn finish(mut self) -> Result<Imported, Error> {
        if self.wires.is_empty() {
            return Err(Error::Deck("no wires (GW cards) in the file".into()));
        }
        let (tag, segment) = self
            .feed
            .ok_or_else(|| Error::Deck("no voltage source (EX 0 card)".into()))?;
        let (fed, at) = self
            .locate(tag, segment)
            .ok_or_else(|| Error::Deck("the source is on a segment that does not exist".into()))?;
        let loads = self.loads()?;
        if self.wires.iter().any(|w| w.segments % 2 == 0) {
            self.warnings
                .push("even segment counts are solved with one more, to keep centres".into());
        }
        let antenna = Antenna {
            name: if self.name.is_empty() {
                "imported".into()
            } else {
                self.name
            },
            ground: self.ground,
            wire_conductivity_s_m: self.conductivity,
            feed: Feed {
                wire: self.wires[fed].wire.name.clone(),
                at,
                z0_ohm: 50.0,
                impedance_ratio: 1.0,
                transformer_loss_db: None,
                transformer: None,
            },
            wires: self.wires.into_iter().map(|w| w.wire).collect(),
            loads,
            feedline: None,
            measured: None,
            tuner: None,
            components: Default::default(),
        };
        Ok(Imported {
            antenna,
            freq_mhz: self.freq_mhz.filter(|f| *f > 0.0),
            warnings: self.warnings,
        })
    }
}

/// Fields may be separated by spaces, tabs or commas, and may follow the card name directly.
pub fn import(deck: &str) -> Result<Imported, Error> {
    let mut builder = Builder::default();
    // a byte order mark would otherwise hide the first card
    let deck = deck.trim_start_matches('\u{feff}');
    for (number, text) in deck.lines().enumerate() {
        let text = text.trim();
        let Some(name) = text.get(..2) else { continue };
        let name = name.to_ascii_uppercase();
        let rest = &text[2..];
        let card = Card {
            fields: rest
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|f| !f.is_empty())
                .collect(),
            rest,
            line: number + 1,
            name,
        };
        builder.card(&card)?;
        if card.name == "EN" {
            break;
        }
    }
    builder.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{deck, Request, Sweep};
    use model::Mesh;

    const OTHER_TOOL: &str = "CM inverted vee from elsewhere\nCE\n\
        GW1,21,0,-5,8,0,0,10,0.001\nGW 2 21 0 0 10 0 5 8 0.001\nGS 0 0 1.0\nGE 1\n\
        GN 2 0 0 0 13 0.005\nEX 0 2 1 0 1 0\nLD 0 1 11 11 2 3e-6 0\nLD 5 0 0 0 5.8e7\n\
        FR 0 1 0 0 14.1 0\nNE 0 1 1 1 0 0 0\nEN\n";

    #[test]
    fn reads_a_deck_with_commas_loads_and_ground() {
        let got = import(OTHER_TOOL).unwrap();
        let a = &got.antenna;
        assert_eq!(
            (a.wires.len(), a.name.as_str()),
            (2, "inverted vee from elsewhere")
        );
        assert_eq!(a.feed.wire, "w2");
        assert!((a.feed.at - 0.5 / 21.0).abs() < 1e-9);
        assert!((a.loads[0].l_uh - 3.0).abs() < 1e-9 && a.loads[0].wire == "w1");
        assert_eq!(a.wire_conductivity_s_m, Some(5.8e7));
        assert_eq!(got.freq_mhz, Some(14.1));
        assert!(got.warnings.iter().any(|w| w.contains("NE card")));
    }

    #[test]
    fn our_own_export_comes_back_the_same() {
        let first = import(OTHER_TOOL).unwrap().antenna;
        let mesh = Mesh::new(&first, 14.1);
        let request = Request::Pattern { step_deg: 5 };
        let text = deck(&first, &mesh, Sweep::single(14.1), request).unwrap();
        let again = import(&text).unwrap().antenna;
        let round = deck(
            &again,
            &Mesh::new(&again, 14.1),
            Sweep::single(14.1),
            request,
        )
        .unwrap();
        assert_eq!(text, round);
    }

    #[test]
    fn refuses_what_would_change_the_antenna() {
        let moved = OTHER_TOOL.replace("GS 0 0 1.0", "GM 1 1 0 0 0 0 0 1");
        assert!(import(&moved).is_err());
        assert!(import("CE\nGE\nEN\n").is_err());
        let unfed = OTHER_TOOL.replace("EX 0 2 1", "EX 0 9 1");
        assert!(import(&unfed).is_err());
        assert!(import(&OTHER_TOOL.replace("0.001", "x")).is_err());
    }

    #[test]
    fn load_ranges_mean_what_nec_means() {
        let loads = |card: &str| {
            let deck = OTHER_TOOL.replace("LD 0 1 11 11 2 3e-6 0", card);
            import(&deck).map(|got| got.antenna.loads.len())
        };
        assert_eq!(loads("LD 0 1 1 0 0 5e-6 0").unwrap(), 1);
        assert_eq!(loads("LD 0 1 4 0 0 5e-6 0").unwrap(), 1);
        assert_eq!(loads("LD 0 1 0 0 1 0 0").unwrap(), 21);
        assert_eq!(loads("LD 0 1 3 5 1 0 0").unwrap(), 3);
        assert!(loads("LD 0 9 0 0 50 0 0").is_err());
        assert!(loads("LD 0 1 8 5 50 0 0").is_err());
    }

    #[test]
    fn lines_byte_order_marks_and_commas_in_names() {
        assert!(import(&OTHER_TOOL.replace("NE 0", "TL 1")).is_err());
        let marked = format!(
            "\u{feff}{}",
            OTHER_TOOL.replace("CM inverted vee from elsewhere\nCE\n", "")
        );
        assert_eq!(import(&marked).unwrap().antenna.wires.len(), 2);
        let named = OTHER_TOOL.replace("CM inverted vee from elsewhere", "CM vee, 20m, attic");
        assert_eq!(import(&named).unwrap().antenna.name, "vee, 20m, attic");
    }

    #[test]
    fn scaling_applies_to_lengths_and_radius() {
        let feet = OTHER_TOOL.replace("GS 0 0 1.0", "GS 0 0 0.3048");
        let a = import(&feet).unwrap().antenna;
        assert!((a.wires[0].start[2] - 8.0 * 0.3048).abs() < 1e-9);
        assert!((a.wires[0].diameter_mm - 2.0 * 0.3048).abs() < 1e-9);
    }
}

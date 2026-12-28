//! `fit_to_site`: does a template's wire go up between two supports, and at what heights.

use crate::design::{check_freq, kind_id, kind_of, round};
use model::{Kind, Site, Template};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const DEFAULT_END_ROPE_M: f64 = 0.5;
/// Alternatives never put a wire end lower than this. The ends of a half wave carry high
/// RF voltage, so they belong out of reach.
const LOWEST_END_M: f64 = 2.5;

#[derive(Serialize, Deserialize, JsonSchema, Clone)]
pub struct FitToSite {
    /// "efhw" or "dipole": the templates that hang between two supports.
    pub kind: String,
    /// Frequency the wire is sized for, MHz.
    pub freq_mhz: f64,
    /// Height of the attachment point (pulley, knot) on the support at the fed end, m. For
    /// a dipole, either support.
    pub feed_support_height_m: f64,
    /// Height of the attachment point on the other support, m.
    pub far_support_height_m: f64,
    /// Ground distance between the supports, m.
    pub spacing_m: f64,
    /// Wire length, m; default the template's for freq_mhz.
    pub wire_m: Option<f64>,
    /// Least rope and insulator between each end of the wire and its support, m;
    /// default 0.5.
    pub end_rope_m: Option<f64>,
    /// EFHW counterpoise length, m; default the template's.
    pub counterpoise_m: Option<f64>,
    /// EFHW: put the spare rope at the fed end, pulling the wire up to the far support.
    /// Default false: the feed sits at its support and the spare rope is at the far end.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spare_rope_at_feed: bool,
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct Placement {
    /// Pass these to build_design as `dimensions`, with the same kind and freq_mhz.
    pub dimensions: BTreeMap<String, f64>,
    /// Rope from the fed end's support to the wire (a dipole's first support), m.
    pub feed_rope_m: f64,
    /// Rope from the wire to the far support, m.
    pub far_rope_m: f64,
    /// Ground distance the wire covers, m.
    pub wire_span_m: f64,
}

/// A change of attachment height that makes the wire fit.
#[derive(Serialize, JsonSchema, Debug)]
pub struct Alternative {
    pub change: &'static str,
    pub feed_support_height_m: f64,
    pub far_support_height_m: f64,
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct Fit {
    pub kind: &'static str,
    pub fits: bool,
    pub wire_m: f64,
    /// Straight line available between the attachment points, m.
    pub available_m: f64,
    /// Wire plus the least rope at both ends, m.
    pub needed_m: f64,
    /// Longest straight wire these supports take with that rope, m.
    pub longest_wire_m: f64,
    /// Null when the wire does not fit.
    pub placement: Option<Placement>,
    /// Why it does not fit.
    pub problems: Vec<String>,
    /// Attachment heights at which this wire would fit, for the user to choose from. Call
    /// again with one to get its placement.
    pub alternatives: Vec<Alternative>,
    pub assumptions: Vec<String>,
    pub notes: Vec<String>,
    pub source: &'static str,
}

/// What hangs: the wire, the least rope at each end, and an EFHW's counterpoise.
struct Load {
    wire_m: f64,
    rope_m: f64,
    counterpoise_m: Option<f64>,
    spare_at_feed: bool,
}

impl Load {
    fn needed_m(&self) -> f64 {
        self.wire_m + 2.0 * self.rope_m
    }

    fn place(&self, site: &Site) -> Result<Placement, String> {
        let too_short = || {
            format!(
                "the wire and its end ropes need {} m in a straight line; there are {} m",
                round(self.needed_m(), 2),
                round(site.line_m(), 2)
            )
        };
        let spare = site.line_m() - self.needed_m();
        if spare < -1e-9 {
            return Err(too_short());
        }
        // an end-fed wire hangs close to one support, a dipole in the middle
        let first = match self.counterpoise_m {
            Some(_) if self.spare_at_feed => self.rope_m + spare.max(0.0),
            Some(_) => self.rope_m,
            None => self.rope_m + spare.max(0.0) / 2.0,
        };
        let h = site.hang(self.wire_m, first).ok_or_else(too_short)?;
        let dims = match self.counterpoise_m {
            Some(c) => {
                if h.start_height_m - c <= 0.0 {
                    return Err(format!(
                        "the {c} m counterpoise below a feed at {} m reaches the ground",
                        round(h.start_height_m, 2)
                    ));
                }
                vec![
                    ("wire_length_m", self.wire_m),
                    ("feed_height_m", round(h.start_height_m, 3)),
                    ("far_end_height_m", round(h.end_height_m, 3)),
                    ("counterpoise_m", c),
                ]
            }
            None => vec![
                ("length_m", self.wire_m),
                ("height_m", round(h.start_height_m, 3)),
            ],
        };
        Ok(Placement {
            dimensions: dims.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            feed_rope_m: round(h.start_rope_m, 2),
            far_rope_m: round(h.end_rope_m, 2),
            wire_span_m: round(h.span_m, 3),
        })
    }

    /// Lower one attachment until the line is long enough, if both ends stay out of reach.
    fn alternatives(&self, site: &Site) -> Vec<Alternative> {
        // down to the centimetre, so the rounded height still fits
        let below = |h: f64| ((h - site.drop_for(self.needed_m())) * 100.0).floor() / 100.0;
        let far_down = Site {
            end_height_m: below(site.start_height_m),
            ..*site
        };
        let feed_down = Site {
            start_height_m: below(site.end_height_m),
            ..*site
        };
        [
            ("lower the far attachment", far_down),
            ("lower the feed attachment", feed_down),
        ]
        .into_iter()
        .filter(|(_, s)| {
            s.start_height_m.min(s.end_height_m) >= LOWEST_END_M && self.place(s).is_ok()
        })
        .map(|(change, s)| Alternative {
            change,
            feed_support_height_m: s.start_height_m,
            far_support_height_m: s.end_height_m,
        })
        .collect()
    }
}

pub fn fit_to_site(q: &FitToSite) -> Result<Fit, String> {
    check_freq(q.freq_mhz)?;
    let kind = kind_of(&q.kind)?;
    let (default_wire, default_counterpoise) = match Template::sized(kind, q.freq_mhz) {
        Template::Efhw {
            wire_m,
            counterpoise_m,
            ..
        } => (wire_m, Some(counterpoise_m)),
        Template::Dipole { length_m, .. } => (length_m, None),
        _ => {
            return Err(format!(
                "a {} does not hang between two supports; fit_to_site takes efhw or dipole",
                kind_id(kind)
            ))
        }
    };
    if q.counterpoise_m.is_some() && default_counterpoise.is_none() {
        return Err("counterpoise_m: a dipole has none".into());
    }
    if q.spare_rope_at_feed && kind != Kind::Efhw {
        return Err("spare_rope_at_feed: a dipole is centred between its supports".into());
    }
    for (name, v, zero_ok) in [
        (
            "feed_support_height_m",
            Some(q.feed_support_height_m),
            false,
        ),
        ("far_support_height_m", Some(q.far_support_height_m), false),
        ("spacing_m", Some(q.spacing_m), false),
        ("wire_m", q.wire_m, false),
        ("end_rope_m", q.end_rope_m, true),
        ("counterpoise_m", q.counterpoise_m, false),
    ] {
        let ok = |v: f64| v.is_finite() && v <= 10_000.0 && (v > 0.0 || (zero_ok && v == 0.0));
        if !v.is_none_or(ok) {
            return Err(format!("{name}: out of range"));
        }
    }

    let mut assumptions = Vec::new();
    let mut or_default = |name: &str, given: Option<f64>, default: f64, why: &str| {
        given.unwrap_or_else(|| {
            assumptions.push(format!("{name} = {default} m ({why})"));
            default
        })
    };
    let load = Load {
        wire_m: or_default("wire_m", q.wire_m, default_wire, "template starting value"),
        rope_m: or_default(
            "end_rope_m",
            q.end_rope_m,
            DEFAULT_END_ROPE_M,
            "NOT given: rope and insulator at each end",
        ),
        counterpoise_m: default_counterpoise.map(|c| {
            or_default(
                "counterpoise_m",
                q.counterpoise_m,
                c,
                "template starting value",
            )
        }),
        spare_at_feed: q.spare_rope_at_feed,
    };

    let mut notes = vec![
        "straight wire under tension: no sag, and nothing in between is considered. Trees \
         sway: leave slack or a weighted pulley"
            .to_string(),
    ];
    let mut site = Site {
        start_height_m: q.feed_support_height_m,
        end_height_m: q.far_support_height_m,
        spacing_m: q.spacing_m,
    };
    if kind == Kind::Dipole && site.start_height_m != site.end_height_m {
        let level = site.start_height_m.min(site.end_height_m);
        (site.start_height_m, site.end_height_m) = (level, level);
        notes.push(format!(
            "the dipole template is level, so both ends are attached at {level} m"
        ));
    }

    let placed = load.place(&site);
    let (placement, problems, alternatives) = match placed {
        Ok(p) => (Some(p), vec![], vec![]),
        Err(why) => {
            // a level dipole gains nothing from a lower end
            let alternatives = match kind {
                Kind::Efhw => load.alternatives(&site),
                _ => vec![],
            };
            (None, vec![why], alternatives)
        }
    };
    if let Some(p) = placement.as_ref().filter(|_| q.spare_rope_at_feed) {
        notes.push(format!(
            "the feed hangs in the air on {} m of rope: the transformer and coax pull the \
             wire down there, which is not modelled",
            p.feed_rope_m
        ));
    }
    let low = placement.as_ref().is_some_and(|p| {
        ["feed_height_m", "far_end_height_m", "height_m"]
            .iter()
            .filter_map(|k| p.dimensions.get(*k))
            .any(|&h| h < LOWEST_END_M)
    });
    if low {
        notes.push(format!(
            "a wire end is below {LOWEST_END_M} m: the ends carry high RF voltage, keep them \
             out of reach"
        ));
    }
    Ok(Fit {
        kind: kind_id(kind),
        fits: placement.is_some(),
        wire_m: load.wire_m,
        available_m: round(site.line_m(), 3),
        needed_m: round(load.needed_m(), 3),
        longest_wire_m: round((site.line_m() - 2.0 * load.rope_m).max(0.0), 3),
        placement,
        problems,
        alternatives,
        assumptions,
        notes,
        source: "straight-line geometry between the attachment points",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{build_design, summary, BuildDesign};

    fn trees(kind: &str, feed: f64, far: f64, spacing: f64) -> FitToSite {
        FitToSite {
            kind: kind.into(),
            freq_mhz: 7.1,
            feed_support_height_m: feed,
            far_support_height_m: far,
            spacing_m: spacing,
            wire_m: None,
            end_rope_m: None,
            counterpoise_m: None,
            spare_rope_at_feed: false,
        }
    }

    #[test]
    fn spare_rope_goes_where_asked() {
        let mut q = trees("efhw", 12.0, 18.0, 26.0);
        let at_far = fit_to_site(&q).unwrap().placement.unwrap();
        q.spare_rope_at_feed = true;
        let at_feed = fit_to_site(&q).unwrap().placement.unwrap();
        assert_eq!(at_far.feed_rope_m, 0.5);
        assert_eq!(at_feed.far_rope_m, 0.5);
        assert_eq!(at_feed.feed_rope_m, at_far.far_rope_m);
        // the same line, so the wire only slides up it
        assert!(at_feed.dimensions["feed_height_m"] > at_far.dimensions["feed_height_m"]);
        assert_eq!(at_feed.wire_span_m, at_far.wire_span_m);
        q.kind = "dipole".into();
        assert!(fit_to_site(&q).is_err());
    }

    #[test]
    fn what_fits_builds_with_the_same_span_and_no_changes() {
        for (kind, feed, far) in [
            ("efhw", 20.0, 30.0),
            ("efhw", 9.0, 4.0),
            ("dipole", 9.0, 12.0),
        ] {
            let fit = fit_to_site(&trees(kind, feed, far, 25.0)).unwrap();
            let p = fit.placement.expect("fits");
            let d = build_design(&BuildDesign {
                kind: kind.into(),
                freq_mhz: 7.1,
                dimensions: p.dimensions,
                ground: None,
                wire: None,
                feedline: None,
                transformer_loss_db: None,
                transformer: None,
                tuner: None,
                name: None,
            })
            .unwrap();
            assert!(!d.assumptions.iter().any(|a| a.contains("changed from")));
            let span = summary("d1", &d).horizontal_span_m;
            assert!((span - p.wire_span_m).abs() < 0.005, "{span}");
            // the ropes reach the supports
            let used = p.feed_rope_m + fit.wire_m + p.far_rope_m;
            assert!((used - fit.available_m).abs() < 0.02, "{used}");
        }
    }

    #[test]
    fn supports_too_close_get_alternatives_that_fit() {
        let q = trees("efhw", 15.0, 14.0, 18.0);
        let fit = fit_to_site(&q).unwrap();
        assert!(!fit.fits && fit.placement.is_none());
        assert!(fit.problems[0].contains("straight line"));
        assert_eq!(fit.alternatives.len(), 2);
        for a in &fit.alternatives {
            let again = FitToSite {
                feed_support_height_m: a.feed_support_height_m,
                far_support_height_m: a.far_support_height_m,
                ..q.clone()
            };
            assert!(fit_to_site(&again).unwrap().fits, "{a:?}");
        }
        // the longest wire offered does fit
        let shorter = FitToSite {
            wire_m: Some(fit.longest_wire_m - 0.001),
            ..q
        };
        assert!(fit_to_site(&shorter).unwrap().fits);
    }

    #[test]
    fn low_supports_are_not_told_to_go_lower() {
        let fit = fit_to_site(&trees("efhw", 4.0, 4.0, 15.0)).unwrap();
        assert!(!fit.fits && fit.alternatives.is_empty());
        let dipole = fit_to_site(&trees("dipole", 20.0, 9.0, 15.0)).unwrap();
        assert!(!dipole.fits && dipole.alternatives.is_empty());
    }

    #[test]
    fn a_counterpoise_in_the_ground_does_not_fit() {
        let mut q = trees("efhw", 3.0, 9.0, 40.0);
        q.counterpoise_m = Some(4.0);
        let fit = fit_to_site(&q).unwrap();
        assert!(fit.problems[0].contains("reaches the ground"));
    }

    #[test]
    fn wrong_kinds_and_numbers_are_refused() {
        assert!(fit_to_site(&trees("yagi", 9.0, 9.0, 30.0)).is_err());
        assert!(fit_to_site(&trees("efhw", 9.0, 9.0, 0.0)).is_err());
        assert!(fit_to_site(&trees("efhw", f64::NAN, 9.0, 30.0)).is_err());
        let mut q = trees("dipole", 9.0, 9.0, 30.0);
        q.counterpoise_m = Some(1.0);
        assert!(fit_to_site(&q).is_err());
    }
}

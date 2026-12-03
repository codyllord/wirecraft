//! Data for the interactive viewer (an MCP App): the same scene as the desktop app's 3D
//! view, in model coordinates, so the page only has to project and paint. The scene is small
//! and goes with the tool result; the pattern surface and current curves are large and are
//! fetched by the page itself through an app-only tool.

use model::{Antenna, Ground, Soil};
use nec::FreqResult;
use serde::Serialize;
use view::pattern::{self, Surface, RANGE_DB};
use view::scene::{self, Floor, PERSON_M};
use view::{current, Point};

pub const URI: &str = "ui://wirecraft/viewer";
pub const MIME: &str = "text/html;profile=mcp-app";
pub const HTML: &str = include_str!("viewer.html");

/// Centimetres are plenty on screen and halve the size of the overlay.
fn cm(p: Point) -> Point {
    p.map(|v| (v * 100.0).round() / 100.0)
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

#[derive(Serialize)]
pub struct WireOut {
    pub name: String,
    pub start: Point,
    pub end: Point,
}

#[derive(Serialize)]
pub struct Label {
    pub text: String,
    pub at: Point,
}

#[derive(Serialize)]
pub struct FloorOut {
    pub z: f64,
    pub step: f64,
    pub x: [f64; 2],
    pub y: [f64; 2],
}

#[derive(Serialize)]
pub struct Scene {
    pub design_id: String,
    pub title: String,
    /// "free", "perfect" or "real".
    pub ground: &'static str,
    pub ground_label: String,
    pub grid_label: String,
    pub floor: FloorOut,
    pub wires: Vec<WireOut>,
    pub feed: Option<Point>,
    pub loads: Vec<Point>,
    pub wire_labels: Vec<Label>,
    /// Wire ends to drop a height marker from, with their labels.
    pub heights: Vec<Label>,
    pub person: Option<Point>,
    pub person_m: f64,
    /// Element centres along a Yagi's boom, with the spacing labels between them.
    pub boom: Option<Vec<Point>>,
    pub boom_labels: Vec<Label>,
    /// Everything the view may need to fit, overlays included, so it holds still when
    /// they are switched on and off.
    pub frame: Vec<Point>,
    /// Frequency the overlays are for, if any.
    pub freq_mhz: Option<f64>,
}

fn ground_of(g: Ground) -> (&'static str, String) {
    match g {
        Ground::Free {} => ("free", "Free space".into()),
        Ground::Perfect {} => ("perfect", "Perfect ground".into()),
        real @ Ground::Real { .. } => (
            "real",
            Soil::of(real).map_or("Custom ground", |s| s.label).into(),
        ),
    }
}

pub fn scene(id: &str, a: &Antenna, freq_mhz: Option<f64>) -> Scene {
    let floor = Floor::new(a);
    let person = scene::person_at(a, &floor);
    let point = |name: &str, at: f64| {
        let w = &a.wires[a.wire_index(name)?];
        Some(cm(
            [0, 1, 2].map(|i| w.start[i] + at * (w.end[i] - w.start[i]))
        ))
    };
    let mut frame: Vec<Point> = a.wires.iter().flat_map(|w| [w.start, w.end]).collect();
    frame.extend(floor.corners());
    frame.extend(person.map(|p| [p[0], p[1], PERSON_M]));
    if freq_mhz.is_some() {
        frame.extend(pattern::envelope(a, &floor));
        frame.extend(current::envelope(a, &floor));
    }
    let boom = scene::boom(a);
    let boom_labels = boom
        .iter()
        .flat_map(|c| c.windows(2))
        .map(|pair| {
            let (p, q) = (pair[0], pair[1]);
            let gap = (0..3).map(|i| (q[i] - p[i]).powi(2)).sum::<f64>().sqrt();
            Label {
                text: scene::metres(gap),
                at: cm([0, 1, 2].map(|i| (p[i] + q[i]) / 2.0)),
            }
        })
        .collect();
    let (ground, ground_label) = ground_of(a.ground);
    Scene {
        design_id: id.into(),
        title: a.name.clone(),
        ground,
        ground_label,
        grid_label: format!("grid squares {}", scene::metres(floor.step)),
        floor: FloorOut {
            z: floor.z,
            step: floor.step,
            x: [floor.x.0, floor.x.1],
            y: [floor.y.0, floor.y.1],
        },
        wires: a
            .wires
            .iter()
            .map(|w| WireOut {
                name: w.name.clone(),
                start: cm(w.start),
                end: cm(w.end),
            })
            .collect(),
        feed: point(&a.feed.wire, a.feed.at),
        loads: a
            .loads
            .iter()
            .filter_map(|l| point(&l.wire, l.at))
            .collect(),
        wire_labels: scene::wires_to_label(a)
            .into_iter()
            .map(|w| Label {
                text: format!("{} {}", w.name, scene::metres(w.length_m())),
                // two thirds along keeps clear of a centre feed
                at: cm([0, 1, 2].map(|i| w.start[i] + 0.66 * (w.end[i] - w.start[i]))),
            })
            .collect(),
        heights: if a.is_grounded() {
            scene::heights_to_mark(a)
                .into_iter()
                .map(|p| Label {
                    text: format!("{} high", scene::metres(p[2])),
                    at: cm(p),
                })
                .collect()
        } else {
            Vec::new()
        },
        person,
        person_m: PERSON_M,
        boom: boom.map(|c| c.into_iter().map(cm).collect()),
        boom_labels,
        frame: frame.into_iter().map(cm).collect(),
        freq_mhz,
    }
}

/// One patch of the pattern surface: four corners and its shaded colour.
#[derive(Serialize)]
pub struct Patch(pub [Point; 4], pub String);

#[derive(Serialize)]
pub struct Sample {
    pub at: Point,
    pub out: Point,
    pub colour: String,
}

#[derive(Serialize)]
pub struct Overlay {
    pub freq_mhz: f64,
    /// Pattern and currents passed the two-mesh check.
    pub reliable: bool,
    pub max_dbi: f64,
    pub range_db: f64,
    pub patches: Vec<Patch>,
    /// Colour key from the strongest (first) to `range_db` below it.
    pub key: Vec<String>,
    /// Current along each wire.
    pub currents: Vec<Vec<Sample>>,
    pub most_current: Option<Point>,
}

pub fn overlay(a: &Antenna, r: &FreqResult, reliable: bool) -> Result<Overlay, String> {
    let floor = Floor::new(a);
    let surface = Surface::new(a, &floor, r).ok_or("no pattern from the engine")?;
    let patches = surface
        .patches
        .iter()
        .map(|p| {
            let lit = pattern::shade(p.corners);
            let rgb = pattern::colour(p.level).map(|v| (f64::from(v) * lit) as u8);
            Patch(p.corners.map(cm), hex(rgb))
        })
        .collect();
    let runs = current::along_wires(a, &floor, &r.currents);
    let most_current = runs
        .iter()
        .flatten()
        .max_by(|p, q| p.level.total_cmp(&q.level))
        .map(|s| cm(s.out));
    Ok(Overlay {
        freq_mhz: r.freq_mhz,
        reliable,
        max_dbi: surface.max_dbi,
        range_db: RANGE_DB,
        patches,
        key: (0..30)
            .map(|i| hex(pattern::colour(1.0 - f64::from(i) / 29.0)))
            .collect(),
        currents: runs
            .iter()
            .map(|run| {
                run.iter()
                    .map(|s| Sample {
                        at: cm(s.at),
                        out: cm(s.out),
                        colour: hex(pattern::colour(s.level)),
                    })
                    .collect()
            })
            .collect(),
        most_current,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Kind, Template};

    #[test]
    fn the_scene_is_small_and_complete() {
        for kind in Kind::ALL {
            let a = Template::sized(kind, 14.1).build(model::SOILS[1].ground(), None);
            let s = scene("d1", &a, Some(14.1));
            assert!(s.feed.is_some() && !s.wire_labels.is_empty(), "{kind:?}");
            let json = serde_json::to_string(&s).unwrap();
            assert!(json.len() < 8_000, "{kind:?}: {} bytes", json.len());
        }
        let yagi = Template::sized(Kind::Yagi, 14.1).build(Ground::Perfect {}, None);
        assert_eq!(scene("d1", &yagi, None).boom_labels.len(), 2);
    }

    #[test]
    fn the_overlay_has_a_surface_and_currents() {
        let a = Template::sized(Kind::Dipole, 14.1).build(Ground::Perfect {}, None);
        let c = nec::converge(&nec::default_engine(), &a, 14.1).unwrap();
        let o = overlay(&a, &c.fine, c.pattern_ok()).unwrap();
        assert_eq!(o.patches.len(), 18 * 72);
        assert_eq!(o.currents.len(), 1);
        assert!(o.most_current.is_some() && o.reliable);
        let json = serde_json::to_string(&o).unwrap();
        assert!(json.len() < 200_000, "{} bytes", json.len());
    }
}

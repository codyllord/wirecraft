//! Pictures of a design: the app's 3D view drawn as SVG, and that SVG as a PNG. The scene
//! (floor, labels, scale figure, pattern surface, current curves) comes from the `view`
//! crate, so it matches what the desktop app shows.

use model::{Antenna, Ground, Soil};
use nec::FreqResult;
use std::fmt::Write;
use view::current;
use view::pattern::{self, Surface, RANGE_DB};
use view::scene::{self, Floor, PERSON_M};
use view::{Angle, Point};

const WIRE: &str = "#f08c28";
const FEED: &str = "#3caafa";
const LOAD: &str = "#aa6edc";
const TEXT: &str = "#222222";
const FAINT: &str = "#b4b4b4";
const BACKGROUND: &str = "#ffffff";
const FONT_PX: f64 = 12.0;
/// Average advance of the app's font at `FONT_PX`, for keeping labels apart.
const CHAR_PX: f64 = 6.3;
const LINE_PX: f64 = 15.0;
/// Room kept clear at the top for the notes.
const NOTES_PX: f64 = 64.0;
const SURFACE_OPACITY: f64 = 0.6;

pub const MIN_SIDE_PX: u32 = 300;
pub const MAX_SIDE_PX: u32 = 2000;

/// What to draw over the wires.
pub enum Overlay<'a> {
    None,
    /// The radiation pattern as a surface. Its size means nothing in metres.
    Pattern(&'a FreqResult),
    /// Current along the wires.
    Current(&'a FreqResult),
}

pub struct Picture<'a> {
    pub antenna: &'a Antenna,
    pub angle: Angle,
    pub overlay: Overlay<'a>,
    pub width: u32,
    pub height: u32,
    pub title: String,
}

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Rect {
    fn overlaps(self, o: Rect) -> bool {
        self.x < o.x + o.w - 1.0
            && o.x < self.x + self.w - 1.0
            && self.y < o.y + o.h - 1.0
            && o.y < self.y + self.h - 1.0
    }
}

/// Where a label's anchor point sits on it.
#[derive(Clone, Copy)]
enum Anchor {
    LeftBottom,
    LeftCenter,
    LeftTop,
    RightBottom,
    CenterBottom,
    CenterTop,
}

/// Model points to pixels, fitted to the picture. y grows downwards, as in SVG.
struct Camera {
    angle: Angle,
    scale: f64,
    middle: (f64, f64),
    centre: (f64, f64),
}

impl Camera {
    fn fit(angle: Angle, points: &[Point], width: f64, height: f64, left_px: f64) -> Self {
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &p in points {
            let (x, y) = angle.project(p);
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let wide = (high.0 - low.0).max(1e-6);
        let tall = (high.1 - low.1).max(1e-6);
        // margins for labels round the edges, the notes on top and a key on the left
        let room_w = (width - 2.0 * 70.0 - left_px).max(50.0);
        let room_h = (height - NOTES_PX - 2.0 * 28.0).max(50.0);
        Camera {
            angle,
            scale: (room_w / wide).min(room_h / tall),
            middle: ((low.0 + high.0) / 2.0, (low.1 + high.1) / 2.0),
            centre: (
                left_px + (width - left_px) / 2.0,
                NOTES_PX + (height - NOTES_PX) / 2.0,
            ),
        }
    }

    fn screen(&self, p: Point) -> (f64, f64) {
        let (x, y) = self.angle.project(p);
        (
            self.centre.0 + (x - self.middle.0) * self.scale,
            self.centre.1 - (y - self.middle.1) * self.scale,
        )
    }

    fn depth(&self, p: Point) -> f64 {
        self.angle.depth(p)
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn rgb([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn along(a: Point, b: Point, t: f64) -> Point {
    [0, 1, 2].map(|i| a[i] + t * (b[i] - a[i]))
}

struct Pen {
    svg: String,
    camera: Camera,
    taken: Vec<Rect>,
}

impl Pen {
    fn line(&mut self, a: Point, b: Point, colour: &str, width: f64) {
        let (p, q) = (self.camera.screen(a), self.camera.screen(b));
        let _ = writeln!(
            self.svg,
            r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{colour}" stroke-width="{width}" stroke-linecap="round"/>"#,
            p.0, p.1, q.0, q.1
        );
    }

    fn dashed(&mut self, a: Point, b: Point, colour: &str) {
        let (p, q) = (self.camera.screen(a), self.camera.screen(b));
        let _ = writeln!(
            self.svg,
            r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{colour}" stroke-width="1" stroke-dasharray="4 4"/>"#,
            p.0, p.1, q.0, q.1
        );
    }

    fn dot(&mut self, at: Point, radius: f64, colour: &str) {
        let p = self.camera.screen(at);
        let _ = writeln!(
            self.svg,
            r#"<circle cx="{:.1}" cy="{:.1}" r="{radius}" fill="{colour}"/>"#,
            p.0, p.1
        );
    }

    /// A label beside a model point, moved up or down a line or two if it would cover
    /// one already placed.
    fn text(&mut self, at: Point, offset: (f64, f64), anchor: Anchor, label: &str, colour: &str) {
        let p = self.camera.screen(at);
        let (x, y) = (p.0 + offset.0, p.1 + offset.1);
        let (w, h) = (label.chars().count() as f64 * CHAR_PX, LINE_PX);
        let (left, top) = match anchor {
            Anchor::LeftBottom => (x, y - h),
            Anchor::LeftCenter => (x, y - h / 2.0),
            Anchor::LeftTop => (x, y),
            Anchor::RightBottom => (x - w, y - h),
            Anchor::CenterBottom => (x - w / 2.0, y - h),
            Anchor::CenterTop => (x - w / 2.0, y),
        };
        let wanted = Rect {
            x: left,
            y: top,
            w,
            h,
        };
        let spot = (0..12)
            .map(|i| {
                let steps = f64::from((i + 1) / 2) * if i % 2 == 1 { 1.0 } else { -1.0 };
                Rect {
                    y: wanted.y + steps * h,
                    ..wanted
                }
            })
            .find(|s| !self.taken.iter().any(|t| t.overlaps(*s)))
            .unwrap_or(wanted);
        self.taken.push(spot);
        self.raw_text(spot.x, spot.y + 11.0, label, colour, "start");
    }

    fn raw_text(&mut self, x: f64, baseline: f64, label: &str, colour: &str, anchor: &str) {
        let _ = writeln!(
            self.svg,
            r#"<text x="{x:.1}" y="{baseline:.1}" fill="{colour}" text-anchor="{anchor}" stroke="{BACKGROUND}" stroke-width="3" stroke-linejoin="round" paint-order="stroke">{}</text>"#,
            escape(label)
        );
    }

    fn floor(&mut self, floor: &Floor, ground: Ground) {
        let tint = match ground {
            Ground::Free {} => None,
            Ground::Perfect {} => Some("#78829640"),
            Ground::Real { .. } => Some("#6e8c4640"),
        };
        if let Some(fill) = tint {
            let corners: Vec<String> = floor
                .corners()
                .iter()
                .map(|&c| {
                    let p = self.camera.screen(c);
                    format!("{:.1},{:.1}", p.0, p.1)
                })
                .collect();
            let _ = writeln!(
                self.svg,
                r#"<polygon points="{}" fill="{fill}"/>"#,
                corners.join(" ")
            );
        }
        let xs: Vec<f64> = floor.lines(floor.x).collect();
        let ys: Vec<f64> = floor.lines(floor.y).collect();
        for x in xs {
            self.line([x, floor.y.0, floor.z], [x, floor.y.1, floor.z], FAINT, 1.0);
        }
        for y in ys {
            self.line([floor.x.0, y, floor.z], [floor.x.1, y, floor.z], FAINT, 1.0);
        }
    }

    fn axes(&mut self, floor: &Floor) {
        let origin = [floor.x.0, floor.y.0, floor.z];
        let length = 1.5 * floor.step;
        for (d, label, colour) in [
            ([length, 0.0, 0.0], "x (azimuth 0°)", "#dc5a50"),
            ([0.0, length, 0.0], "y (azimuth 90°)", "#5ab45a"),
            ([0.0, 0.0, length], "up", "#648cf0"),
        ] {
            let tip = [0, 1, 2].map(|i| origin[i] + d[i]);
            let (a, b) = (self.camera.screen(origin), self.camera.screen(tip));
            // seen end on, an axis is a dot with a label on top of another's
            if (b.0 - a.0).hypot(b.1 - a.1) < 8.0 {
                continue;
            }
            self.line(origin, tip, colour, 2.0);
            self.text(tip, (0.0, 0.0), Anchor::CenterBottom, label, colour);
        }
    }

    fn height(&mut self, p: Point) {
        let foot = [p[0], p[1], 0.0];
        self.dashed(foot, p, "#666666");
        let label = format!("{} high", scene::metres(p[2]));
        let half = [p[0], p[1], p[2] / 2.0];
        self.text(half, (5.0, 0.0), Anchor::LeftCenter, &label, TEXT);
    }

    fn person(&mut self, feet: Point) {
        // in the picture's plane, so the figure faces the viewer from any turn
        let (s, c) = self.camera.angle.yaw.sin_cos();
        let at = |dx: f64, z: f64| {
            let d = dx * PERSON_M;
            [feet[0] + d * c, feet[1] - d * s, z * PERSON_M]
        };
        for (a, b) in [
            (at(-0.12, 0.0), at(0.0, 0.45)),
            (at(0.12, 0.0), at(0.0, 0.45)),
            (at(0.0, 0.45), at(0.0, 0.8)),
            (at(-0.18, 0.6), at(0.0, 0.75)),
            (at(0.18, 0.6), at(0.0, 0.75)),
        ] {
            self.line(a, b, TEXT, 1.5);
        }
        let head = self.camera.screen(at(0.0, 0.9));
        let radius = (head.1 - self.camera.screen(at(0.0, 1.0)).1).abs().max(1.5);
        let _ = writeln!(
            self.svg,
            r#"<circle cx="{:.1}" cy="{:.1}" r="{radius:.1}" fill="none" stroke="{TEXT}" stroke-width="1.5"/>"#,
            head.0, head.1
        );
        let label = format!("person {PERSON_M} m");
        self.text(feet, (0.0, 3.0), Anchor::CenterTop, &label, TEXT);
    }

    fn boom(&mut self, centres: &[Point]) {
        for pair in centres.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            self.line(a, b, TEXT, 2.0);
            let gap = (0..3).map(|i| (b[i] - a[i]).powi(2)).sum::<f64>().sqrt();
            let label = scene::metres(gap);
            self.text(
                along(a, b, 0.5),
                (0.0, 4.0),
                Anchor::CenterTop,
                &label,
                TEXT,
            );
        }
        if let Some(&end) = centres.last() {
            let label = "boom (not simulated)";
            self.text(end, (8.0, 4.0), Anchor::LeftTop, label, TEXT);
        }
    }

    fn surface(&mut self, s: &Surface) {
        let mut order: Vec<(f64, usize)> = s
            .patches
            .iter()
            .enumerate()
            .map(|(i, p)| (p.corners.iter().map(|&c| self.camera.depth(c)).sum(), i))
            .collect();
        // far patches first, so nearer ones cover them
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, i) in order {
            let patch = &s.patches[i];
            let lit = pattern::shade(patch.corners);
            let fill = pattern::colour(patch.level).map(|v| (f64::from(v) * lit) as u8);
            let corners: Vec<String> = patch
                .corners
                .iter()
                .map(|&c| {
                    let p = self.camera.screen(c);
                    format!("{:.1},{:.1}", p.0, p.1)
                })
                .collect();
            let _ = writeln!(
                self.svg,
                r#"<polygon points="{}" fill="{}" fill-opacity="{SURFACE_OPACITY}"/>"#,
                corners.join(" "),
                rgb(fill)
            );
        }
    }

    /// Colour key down the left edge.
    fn scale_bar(&mut self, height_px: f64, s: &Surface) {
        const STEPS: u32 = 30;
        let (left, top) = (8.0, NOTES_PX + 16.0);
        let tall = (height_px - top - 24.0).clamp(40.0, 200.0);
        let step = tall / f64::from(STEPS);
        for i in 0..STEPS {
            let level = 1.0 - f64::from(i) / f64::from(STEPS - 1);
            let _ = writeln!(
                self.svg,
                r#"<rect x="{left}" y="{:.1}" width="10" height="{:.1}" fill="{}"/>"#,
                top + step * f64::from(i),
                step + 0.5,
                rgb(pattern::colour(level))
            );
        }
        for below in [0.0, 10.0, 20.0, 30.0] {
            let y = top + tall * below / RANGE_DB + 4.0;
            let label = format!("{:.0} dBi", s.max_dbi - below);
            self.raw_text(left + 14.0, y, &label, TEXT, "start");
        }
    }

    fn currents(&mut self, a: &Antenna, floor: &Floor, r: &FreqResult) {
        let runs = current::along_wires(a, floor, &r.currents);
        let mut peak: Option<(f64, Point)> = None;
        for run in &runs {
            for pair in run.windows(2) {
                let level = (pair[0].level + pair[1].level) / 2.0;
                self.line(pair[0].at, pair[1].at, &rgb(pattern::colour(level)), 4.0);
                self.line(pair[0].out, pair[1].out, TEXT, 1.5);
            }
            for (i, sample) in run.iter().enumerate() {
                if i % 3 == 0 {
                    self.line(sample.at, sample.out, "#22222259", 1.0);
                }
                if peak.is_none_or(|(level, _)| sample.level > level) {
                    peak = Some((sample.level, sample.out));
                }
            }
        }
        if let Some((_, at)) = peak {
            self.text(at, (0.0, -4.0), Anchor::CenterBottom, "most current", TEXT);
        }
    }

    fn markers(&mut self, a: &Antenna) {
        for w in scene::wires_to_label(a) {
            // two thirds along keeps clear of a centre feed
            let at = along(w.start, w.end, 0.66);
            let label = format!("{} {}", w.name, scene::metres(w.length_m()));
            self.text(at, (4.0, -4.0), Anchor::LeftBottom, &label, WIRE);
        }
        let point = |name: &str, at: f64| {
            let w = &a.wires[a.wire_index(name)?];
            Some(along(w.start, w.end, at))
        };
        for load in &a.loads {
            if let Some(p) = point(&load.wire, load.at) {
                self.dot(p, 4.0, LOAD);
            }
        }
        if let Some(p) = point(&a.feed.wire, a.feed.at) {
            self.dot(p, 5.0, FEED);
            self.text(p, (-8.0, -4.0), Anchor::RightBottom, "feed", FEED);
        }
    }
}

fn ground_label(g: Ground) -> &'static str {
    match g {
        Ground::Free {} => "Free space",
        Ground::Perfect {} => "Perfect ground",
        real @ Ground::Real { .. } => Soil::of(real).map_or("Custom ground", |s| s.label),
    }
}

/// The picture as an SVG document, and the notes printed on it.
pub fn svg(p: &Picture<'_>) -> Result<(String, Vec<String>), String> {
    let a = p.antenna;
    if a.wires.is_empty() {
        return Err("the design has no wires".into());
    }
    let (width, height) = (f64::from(p.width), f64::from(p.height));
    let floor = Floor::new(a);
    let person = scene::person_at(a, &floor);
    let surface = match p.overlay {
        Overlay::Pattern(r) => Some(Surface::new(a, &floor, r).ok_or("no pattern to draw")?),
        _ => None,
    };
    let mut points: Vec<Point> = a.wires.iter().flat_map(|w| [w.start, w.end]).collect();
    points.extend(floor.corners());
    points.extend(person.map(|q| [q[0], q[1], PERSON_M]));
    match p.overlay {
        Overlay::Pattern(_) => points.extend(pattern::envelope(a, &floor)),
        Overlay::Current(_) => points.extend(current::envelope(a, &floor)),
        Overlay::None => {}
    }
    let key_px = if surface.is_some() { 60.0 } else { 0.0 };
    let mut pen = Pen {
        svg: String::new(),
        camera: Camera::fit(p.angle, &points, width, height, key_px),
        taken: Vec::new(),
    };
    let _ = writeln!(
        pen.svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}" font-family="Ubuntu, sans-serif" font-size="{FONT_PX}">"#,
        p.width, p.height, p.width, p.height
    );
    let _ = writeln!(
        pen.svg,
        r#"<rect width="100%" height="100%" fill="{BACKGROUND}"/>"#
    );
    // the notes area is spoken for
    pen.taken.push(Rect {
        x: 0.0,
        y: 0.0,
        w: width,
        h: NOTES_PX - 4.0,
    });
    pen.floor(&floor, a.ground);
    pen.axes(&floor);
    if let Some(s) = &surface {
        pen.surface(s);
        pen.scale_bar(height, s);
    }
    if a.is_grounded() {
        for q in scene::heights_to_mark(a) {
            pen.height(q);
        }
    }
    if let Some(feet) = person {
        pen.person(feet);
    }
    if let Some(centres) = scene::boom(a) {
        pen.boom(&centres);
    }
    for w in &a.wires {
        pen.line(w.start, w.end, WIRE, 3.0);
    }
    if let Overlay::Current(r) = p.overlay {
        pen.currents(a, &floor, r);
    }
    pen.markers(a);
    let mut notes = vec![
        p.title.clone(),
        format!(
            "{}, grid squares {}",
            ground_label(a.ground),
            scene::metres(floor.step)
        ),
    ];
    match p.overlay {
        Overlay::Pattern(_) => {
            notes.push("pattern: shape and gain only, its size means nothing in metres".into())
        }
        Overlay::Current(_) => {
            notes.push("current: wire colour and curve height are relative".into())
        }
        Overlay::None => {}
    }
    for (i, note) in notes.iter().enumerate() {
        let y = 18.0 + LINE_PX * i as f64;
        pen.raw_text(8.0, y, note, TEXT, "start");
    }
    pen.svg.push_str("</svg>\n");
    Ok((pen.svg, notes))
}

/// Rasterise an SVG from `svg` with the app's own font, so it looks the same everywhere.
pub fn png(svg: &str) -> Result<Vec<u8>, String> {
    use resvg::{tiny_skia, usvg};
    let mut options = usvg::Options::default();
    let db = options.fontdb_mut();
    db.load_font_data(epaint_default_fonts::UBUNTU_LIGHT.to_vec());
    let family = db
        .faces()
        .next()
        .and_then(|f| f.families.first())
        .map(|f| f.0.clone());
    if let Some(family) = family {
        options.font_family = family;
    }
    let tree = usvg::Tree::from_str(svg, &options).map_err(|e| format!("svg: {e}"))?;
    let size = tree.size().to_int_size();
    let mut pixmap =
        tiny_skia::Pixmap::new(size.width(), size.height()).ok_or("picture too large")?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    pixmap.encode_png().map_err(|e| format!("png: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Kind, Template};

    fn picture(a: &Antenna) -> Picture<'_> {
        Picture {
            antenna: a,
            angle: Angle::default(),
            overlay: Overlay::None,
            width: 900,
            height: 600,
            title: "test <&>".into(),
        }
    }

    #[test]
    fn every_template_draws_with_its_labels() {
        for kind in Kind::ALL {
            let a = Template::sized(kind, 14.1).build(model::SOILS[1].ground(), None);
            let (svg, notes) = svg(&picture(&a)).unwrap();
            assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
            assert!(svg.contains(">feed<"), "{kind:?}");
            assert!(svg.contains("test &lt;&amp;&gt;"));
            assert!(notes[1].starts_with("Average ground"));
            let png = png(&svg).unwrap();
            assert_eq!(&png[1..4], b"PNG");
        }
    }

    #[test]
    fn labels_do_not_overlap() {
        let a = Template::sized(Kind::Yagi, 14.1).build(Ground::Perfect {}, None);
        let p = picture(&a);
        let floor = Floor::new(&a);
        let points: Vec<Point> = floor.corners().to_vec();
        let mut pen = Pen {
            svg: String::new(),
            camera: Camera::fit(p.angle, &points, 900.0, 600.0, 0.0),
            taken: Vec::new(),
        };
        for _ in 0..6 {
            pen.text(
                [0.0, 0.0, 0.0],
                (0.0, 0.0),
                Anchor::LeftTop,
                "same place",
                TEXT,
            );
        }
        for (i, a) in pen.taken.iter().enumerate() {
            for b in &pen.taken[i + 1..] {
                assert!(!a.overlaps(*b));
            }
        }
    }

    #[test]
    fn everything_lands_inside_the_picture() {
        let a = Template::sized(Kind::Efhw, 7.1).build(model::SOILS[1].ground(), None);
        let floor = Floor::new(&a);
        let mut points: Vec<Point> = a.wires.iter().flat_map(|w| [w.start, w.end]).collect();
        points.extend(floor.corners());
        for angle in [
            Angle::default(),
            Angle {
                yaw: 0.0,
                pitch: 0.0,
            },
            Angle {
                yaw: 0.0,
                pitch: std::f64::consts::FRAC_PI_2,
            },
        ] {
            let camera = Camera::fit(angle, &points, 900.0, 600.0, 0.0);
            for q in &points {
                let (x, y) = camera.screen(*q);
                assert!((0.0..=900.0).contains(&x) && (NOTES_PX..=600.0).contains(&y));
            }
        }
    }
}

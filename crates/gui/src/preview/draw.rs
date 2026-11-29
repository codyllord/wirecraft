//! Painting the 3D view.

use super::camera::{Camera, View};
use super::current;
use super::pattern::{self, Surface};
use super::scene::{self, Floor, Point, PERSON_M};
use super::{Layers, Solved};
use egui::{Align2, Color32, FontId, Painter, Rect, Shape, Stroke, Vec2, Visuals};
use model::{Antenna, Ground};
use std::cell::RefCell;

const WIRE: Color32 = Color32::from_rgb(240, 140, 40);
const FEED: Color32 = Color32::from_rgb(60, 170, 250);
const LOAD: Color32 = Color32::from_rgb(170, 110, 220);
const X_AXIS: Color32 = Color32::from_rgb(220, 90, 80);
const Y_AXIS: Color32 = Color32::from_rgb(90, 180, 90);
const Z_AXIS: Color32 = Color32::from_rgb(100, 140, 240);

pub struct Colours {
    pub(super) text: Color32,
    faint: Color32,
}

impl Colours {
    pub fn from(visuals: &Visuals) -> Self {
        Colours {
            text: visuals.text_color(),
            faint: visuals.weak_text_color().gamma_multiply(0.6),
        }
    }
}

/// The first place at or near `wanted`, moving down then up, that covers no earlier label.
fn free_spot(wanted: Rect, taken: &[Rect]) -> Rect {
    let line = wanted.height();
    (0..12)
        .map(|i| {
            // 0, +1, -1, +2, -2 ... lines
            let steps = ((i + 1) / 2) as f32 * if i % 2 == 1 { 1.0 } else { -1.0 };
            wanted.translate(Vec2::new(0.0, steps * line))
        })
        .find(|spot| !taken.iter().any(|t| t.intersects(spot.shrink(1.0))))
        .unwrap_or(wanted)
}

pub(super) struct Pen<'a> {
    pub(super) painter: &'a Painter,
    /// Where labels already are.
    taken: RefCell<Vec<Rect>>,
    pub(super) camera: Camera,
    pub(super) colours: &'a Colours,
}

impl Pen<'_> {
    pub(super) fn line(&self, a: Point, b: Point, stroke: Stroke) {
        let ends = [self.camera.screen(a), self.camera.screen(b)];
        self.painter.line_segment(ends, stroke);
    }

    fn dashed(&self, a: Point, b: Point, colour: Color32) {
        let ends = [self.camera.screen(a), self.camera.screen(b)];
        let stroke = Stroke::new(1.0, colour);
        self.painter
            .extend(Shape::dashed_line(&ends, stroke, 4.0, 4.0));
    }

    pub(super) fn text(
        &self,
        at: Point,
        offset: Vec2,
        anchor: Align2,
        label: &str,
        colour: Color32,
    ) {
        let pos = self.camera.screen(at) + offset;
        let font = FontId::proportional(12.0);
        let galley = self.painter.layout_no_wrap(label.into(), font, colour);
        let wanted = anchor.anchor_size(pos, galley.size());
        let mut taken = self.taken.borrow_mut();
        let spot = free_spot(wanted, &taken);
        taken.push(spot);
        self.painter.galley(spot.min, galley, colour);
    }

    fn floor(&self, floor: &Floor, ground: Ground) {
        let tint = match ground {
            Ground::Free {} => None,
            Ground::Perfect {} => Some(Color32::from_rgba_unmultiplied(120, 130, 150, 40)),
            Ground::Real { .. } => Some(Color32::from_rgba_unmultiplied(110, 140, 70, 40)),
        };
        if let Some(fill) = tint {
            let outline = floor.corners().map(|c| self.camera.screen(c));
            let shape = Shape::convex_polygon(outline.to_vec(), fill, Stroke::NONE);
            self.painter.add(shape);
        }
        let stroke = Stroke::new(1.0, self.colours.faint.gamma_multiply(0.6));
        for x in floor.lines(floor.x) {
            self.line([x, floor.y.0, floor.z], [x, floor.y.1, floor.z], stroke);
        }
        for y in floor.lines(floor.y) {
            self.line([floor.x.0, y, floor.z], [floor.x.1, y, floor.z], stroke);
        }
    }

    /// Axes from one corner of the floor, named the way the pattern plots name them.
    fn axes(&self, floor: &Floor) {
        let origin = [floor.x.0, floor.y.0, floor.z];
        let length = 1.5 * floor.step;
        let axes = [
            ([length, 0.0, 0.0], "x (azimuth 0°)", X_AXIS),
            ([0.0, length, 0.0], "y (azimuth 90°)", Y_AXIS),
            ([0.0, 0.0, length], "up", Z_AXIS),
        ];
        for (d, label, colour) in axes {
            let tip = [0, 1, 2].map(|i| origin[i] + d[i]);
            self.line(origin, tip, Stroke::new(2.0, colour));
            self.text(tip, Vec2::ZERO, Align2::CENTER_BOTTOM, label, colour);
        }
    }

    /// A dashed drop to the ground with the height written half way down.
    fn height(&self, p: Point) {
        let foot = [p[0], p[1], 0.0];
        self.dashed(foot, p, self.colours.text.gamma_multiply(0.7));
        let tick = Stroke::new(1.0, self.colours.text);
        let at = self.camera.screen(foot);
        self.painter
            .line_segment([at - Vec2::new(4.0, 0.0), at + Vec2::new(4.0, 0.0)], tick);
        let half = [p[0], p[1], p[2] / 2.0];
        let label = format!("{} high", scene::metres(p[2]));
        let beside = Vec2::new(5.0, 0.0);
        self.text(half, beside, Align2::LEFT_CENTER, &label, self.colours.text);
    }

    fn person(&self, feet: Point) {
        let at = |dx: f64, z: f64| [feet[0] + dx * PERSON_M, feet[1], z * PERSON_M];
        let stroke = Stroke::new(1.5, self.colours.text);
        for (a, b) in [
            (at(-0.12, 0.0), at(0.0, 0.45)),
            (at(0.12, 0.0), at(0.0, 0.45)),
            (at(0.0, 0.45), at(0.0, 0.8)),
            (at(-0.18, 0.6), at(0.0, 0.75)),
            (at(0.18, 0.6), at(0.0, 0.75)),
        ] {
            self.line(a, b, stroke);
        }
        let head = self.camera.screen(at(0.0, 0.9));
        let radius = (head.y - self.camera.screen(at(0.0, 1.0)).y).abs();
        self.painter.circle_stroke(head, radius.max(1.5), stroke);
        let label = format!("person {PERSON_M} m");
        let below = Vec2::new(0.0, 3.0);
        self.text(feet, below, Align2::CENTER_TOP, &label, self.colours.text);
    }

    /// The boom, with the spacing between neighbouring elements written along it.
    fn boom(&self, centres: &[Point]) {
        let stroke = Stroke::new(2.0, self.colours.text);
        for pair in centres.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            self.line(a, b, stroke);
            let half = [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0);
            let gap = (0..3).map(|i| (b[i] - a[i]).powi(2)).sum::<f64>().sqrt();
            let below = Vec2::new(0.0, 4.0);
            let label = scene::metres(gap);
            self.text(half, below, Align2::CENTER_TOP, &label, self.colours.text);
        }
        if let Some(&end) = centres.last() {
            let beside = Vec2::new(8.0, 4.0);
            let label = "boom (not simulated)";
            self.text(end, beside, Align2::LEFT_TOP, label, self.colours.text);
        }
    }

    fn wires(&self, a: &Antenna, highlight: Option<usize>) {
        // a halo under the wire being edited
        if let Some(w) = highlight.and_then(|i| a.wires.get(i)) {
            let halo = Stroke::new(10.0, self.colours.text.gamma_multiply(0.5));
            self.line(w.start, w.end, halo);
        }
        for w in &a.wires {
            self.line(w.start, w.end, Stroke::new(3.0, WIRE));
        }
    }

    fn markers(&self, a: &Antenna) {
        for w in scene::wires_to_label(a) {
            // two thirds along keeps clear of a centre feed
            let at = [0, 1, 2].map(|i| w.start[i] + 0.66 * (w.end[i] - w.start[i]));
            let label = format!("{} {}", w.name, scene::metres(w.length_m()));
            let above = Vec2::new(4.0, -4.0);
            self.text(at, above, Align2::LEFT_BOTTOM, &label, WIRE);
        }
        let point = |name: &str, at: f64| {
            let w = &a.wires[a.wire_index(name)?];
            Some([0, 1, 2].map(|i| w.start[i] + at * (w.end[i] - w.start[i])))
        };
        for load in &a.loads {
            if let Some(p) = point(&load.wire, load.at) {
                self.painter.circle_filled(self.camera.screen(p), 4.0, LOAD);
            }
        }
        if let Some(p) = point(&a.feed.wire, a.feed.at) {
            self.painter.circle_filled(self.camera.screen(p), 5.0, FEED);
            let beside = Vec2::new(-8.0, -4.0);
            self.text(p, beside, Align2::RIGHT_BOTTOM, "feed", FEED);
        }
    }
}

/// Centre of the box around the wires: what zooming closes on.
fn middle_of(a: &Antenna) -> Point {
    let ends = || a.wires.iter().flat_map(|w| [w.start, w.end]);
    [0, 1, 2].map(|i| {
        let low = ends().map(|p| p[i]).fold(f64::INFINITY, f64::min);
        let high = ends().map(|p| p[i]).fold(f64::NEG_INFINITY, f64::max);
        (low + high) / 2.0
    })
}

pub fn scene(
    painter: &Painter,
    rect: Rect,
    a: &Antenna,
    solved: Solved<'_>,
    view: View,
    layers: Layers,
    colours: &Colours,
) {
    let floor = Floor::new(a);
    let person = scene::person_at(a, &floor);
    let surface = solved
        .filter(|_| layers.pattern)
        .and_then(|(_, r)| Surface::new(a, &floor, r));
    let mut points: Vec<Point> = a.wires.iter().flat_map(|w| [w.start, w.end]).collect();
    if !view.close_up {
        points.extend(floor.corners());
        points.extend(person.map(|p| [p[0], p[1], PERSON_M]));
        // envelopes, not the solution itself, so the view holds still while solving
        if layers.pattern {
            points.extend(pattern::envelope(a, &floor));
        }
    }
    if layers.current {
        points.extend(current::envelope(a, &floor));
    }
    let painter = painter.with_clip_rect(rect);
    let pen = Pen {
        painter: &painter,
        taken: RefCell::new(Vec::new()),
        camera: Camera::fit(view, &points, middle_of(a), rect),
        colours,
    };
    pen.floor(&floor, a.ground);
    pen.axes(&floor);
    // the surface goes under the antenna, so the wires can always be seen
    if let Some(s) = &surface {
        pen.surface(s);
        pen.scale_bar(rect, s);
    }
    if a.is_grounded() {
        for p in scene::heights_to_mark(a) {
            pen.height(p);
        }
    }
    if let Some(feet) = person {
        pen.person(feet);
    }
    // under the elements and the feed marker
    if let Some(centres) = scene::boom(a) {
        pen.boom(&centres);
    }
    pen.wires(a, layers.highlight);
    if let Some((solved_antenna, r)) = solved.filter(|_| layers.current) {
        pen.currents(solved_antenna, &floor, r);
    }
    // markers and names last, so nothing is painted across them
    pen.markers(a);
    let ground = crate::form::ground_label(a.ground);
    let mut note = format!(
        "{ground}, grid squares {}\ndrag to turn, right-drag to move, scroll to zoom, \
         double-click to reset",
        scene::metres(floor.step)
    );
    if surface.is_some() {
        note.push_str("\npattern: shape and gain only, its size means nothing in metres");
    }
    if layers.current && solved.is_some() {
        note.push_str("\ncurrent: wire colour and curve are relative; the dBi key is not for them");
    }
    let font = FontId::proportional(12.0);
    painter.text(rect.left_top(), Align2::LEFT_TOP, note, font, colours.text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Pos2;

    #[test]
    fn labels_do_not_land_on_each_other() {
        let wanted = Rect::from_min_size(Pos2::new(10.0, 50.0), Vec2::new(60.0, 14.0));
        let mut taken = Vec::new();
        for _ in 0..5 {
            let spot = free_spot(wanted, &taken);
            assert!(!taken.iter().any(|t: &Rect| t.intersects(spot.shrink(1.0))));
            taken.push(spot);
        }
    }
}

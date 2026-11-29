//! Rules about how pairs of wires sit relative to each other.

use super::Issues;
use crate::{Antenna, Mesh, Wire};

type Point = [f64; 3];

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn distance(a: Point, b: Point) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

/// Closest distance from `p` to the segment `a`..`b`.
fn point_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let ab = sub(b, a);
    let t = (dot(sub(p, a), ab) / dot(ab, ab)).clamp(0.0, 1.0);
    distance(p, [a[0] + t * ab[0], a[1] + t * ab[1], a[2] + t * ab[2]])
}

/// Closest distance between two finite straight wires.
fn wire_distance(p: &Wire, q: &Wire) -> f64 {
    let (u, v, w) = (
        sub(p.end, p.start),
        sub(q.end, q.start),
        sub(p.start, q.start),
    );
    let (a, b, c, d, e) = (dot(u, u), dot(u, v), dot(v, v), dot(u, w), dot(v, w));
    // the closest approach of the infinite lines, if it falls inside both wires
    let det = a * c - b * b;
    if det > 1e-9 * a * c {
        let s = (b * e - c * d) / det;
        let t = (a * e - b * d) / det;
        if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t) {
            let gap = [0, 1, 2].map(|i| w[i] + s * u[i] - t * v[i]);
            return dot(gap, gap).sqrt();
        }
    }
    // otherwise some end is closest
    point_to_segment(p.start, q.start, q.end)
        .min(point_to_segment(p.end, q.start, q.end))
        .min(point_to_segment(q.start, p.start, p.end))
        .min(point_to_segment(q.end, p.start, p.end))
}

/// The shared point and each wire's far end, if two ends coincide.
fn junction(p: &Wire, q: &Wire, tolerance: f64) -> Option<(Point, Point, Point)> {
    let ends = |w: &Wire| [(w.start, w.end), (w.end, w.start)];
    for (pn, pf) in ends(p) {
        for (qn, qf) in ends(q) {
            if distance(pn, qn) <= tolerance {
                return Some((pn, pf, qf));
            }
        }
    }
    None
}

fn check_joined(p: (&Wire, f64), q: (&Wire, f64), at: (Point, Point, Point), out: &mut Issues) {
    let ((pw, p_seg), (qw, q_seg)) = (p, q);
    let names = format!("{:?} and {:?}", pw.name, qw.name);
    let (u, v) = (sub(at.1, at.0), sub(at.2, at.0));
    let cos = dot(u, v) / (dot(u, u) * dot(v, v)).sqrt();
    let angle = cos.clamp(-1.0, 1.0).acos().to_degrees();
    if angle < 1.0 {
        out.error(format!("wires {names} lie on top of each other"));
    } else if angle < 15.0 {
        out.warn(format!("wires {names} meet at only {angle:.0} degrees"));
    }
    if p_seg.max(q_seg) > 2.0 * p_seg.min(q_seg) {
        out.warn(format!(
            "wires {names}: segment lengths at the junction differ more than 2:1"
        ));
    }
    let (a, b) = (pw.diameter_mm, qw.diameter_mm);
    if a.max(b) > 2.0 * a.min(b) {
        out.warn(format!(
            "wires {names}: diameter steps more than 2:1 at a junction"
        ));
    }
}

fn check_apart(p: &Wire, q: &Wire, tolerance: f64, out: &mut Issues) {
    let names = format!("{:?} and {:?}", p.name, q.name);
    let gap = wire_distance(p, q);
    let touching = p.radius_m() + q.radius_m();
    if gap <= touching.max(tolerance) {
        out.error(format!(
            "wires {names} touch or cross away from their ends; split them so ends meet"
        ));
        return;
    }
    let end_gap = [p.start, p.end]
        .iter()
        .flat_map(|&a| [distance(a, q.start), distance(a, q.end)])
        .fold(f64::INFINITY, f64::min);
    if end_gap < 0.01 {
        out.warn(format!("ends of {names} nearly meet but are not connected"));
    } else if gap < 4.0 * touching {
        out.warn(format!("wires {names} run very close together"));
    }
}

pub(super) fn check_pairs(a: &Antenna, mesh: &Mesh, out: &mut Issues) {
    let segment = |i: usize| a.wires[i].length_m() / f64::from(mesh.segments[i]);
    for i in 0..a.wires.len() {
        for j in i + 1..a.wires.len() {
            let (p, q) = (&a.wires[i], &a.wires[j]);
            // NEC joins ends closer than a thousandth of a segment
            let tolerance = 1e-3 * segment(i).min(segment(j));
            match junction(p, q, tolerance) {
                Some(at) => check_joined((p, segment(i)), (q, segment(j)), at, out),
                None => check_apart(p, q, tolerance, out),
            }
        }
    }
}

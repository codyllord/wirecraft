//! Smith chart: impedance across the sweep, normalised so the centre is a perfect match.

use egui::{Align2, Color32, FontId, Pos2, Sense, Shape, Stroke, Ui, Vec2};
use model::{Antenna, MeasuredAt};
use nec::FreqResult;
use rf::Complex64;

const ANTENNA: Color32 = Color32::from_rgb(220, 100, 90);
const RADIO: Color32 = Color32::from_rgb(90, 150, 230);
const MEASURED: Color32 = Color32::from_rgb(120, 200, 120);
const RESISTANCES: [f64; 6] = [0.0, 0.2, 0.5, 1.0, 2.0, 5.0];
const REACTANCES: [f64; 5] = [0.2, 0.5, 1.0, 2.0, 5.0];
const ARC_STEPS: u32 = 90;

/// Reflection coefficient of a normalised impedance.
fn gamma(z: Complex64) -> Complex64 {
    (z - 1.0) / (z + 1.0)
}

/// 0 to very large, crowded where the chart curves most.
fn spread(i: u32) -> f64 {
    (f64::from(i) / f64::from(ARC_STEPS) * 1.5698).tan()
}

fn resistance_circle(r: f64) -> Vec<Complex64> {
    let upper = (0..=ARC_STEPS).map(|i| gamma(Complex64::new(r, spread(i))));
    let lower = (0..=ARC_STEPS).map(|i| gamma(Complex64::new(r, -spread(i))));
    let mut points: Vec<Complex64> = lower.collect();
    points.reverse();
    points.extend(upper);
    points
}

fn reactance_arc(x: f64) -> Vec<Complex64> {
    (0..=ARC_STEPS)
        .map(|i| gamma(Complex64::new(spread(i), x)))
        .collect()
}

struct Chart {
    centre: Pos2,
    radius: f32,
}

impl Chart {
    fn at(&self, g: Complex64) -> Pos2 {
        // screen y grows downwards
        self.centre + Vec2::new(g.re as f32, -g.im as f32) * self.radius
    }

    fn path(&self, points: &[Complex64]) -> Vec<Pos2> {
        points.iter().map(|&g| self.at(g)).collect()
    }
}

fn grid(painter: &egui::Painter, chart: &Chart, faint: Color32, text: Color32) {
    let stroke = Stroke::new(1.0, faint);
    let font = FontId::proportional(10.0);
    for r in RESISTANCES {
        painter.add(Shape::line(chart.path(&resistance_circle(r)), stroke));
        let at = chart.at(gamma(Complex64::new(r, 0.0)));
        painter.text(at, Align2::LEFT_BOTTOM, format!("{r}"), font.clone(), text);
    }
    for x in REACTANCES {
        for signed in [x, -x] {
            painter.add(Shape::line(chart.path(&reactance_arc(signed)), stroke));
        }
    }
    let axis = [chart.at(-Complex64::ONE), chart.at(Complex64::ONE)];
    painter.line_segment(axis, stroke);
    // inside this circle SWR is under 2
    let swr2 = chart.radius / 3.0;
    painter.circle_stroke(chart.centre, swr2, Stroke::new(1.0, text));
    let at = chart.centre + Vec2::new(0.0, -swr2);
    painter.text(at, Align2::CENTER_BOTTOM, "SWR 2", font, text);
}

/// A curve with dots marking its low end (hollow) and the working frequency (filled).
fn trace(
    painter: &egui::Painter,
    chart: &Chart,
    points: &[(f64, Complex64)],
    freq_mhz: f64,
    colour: Color32,
) {
    let path: Vec<Complex64> = points.iter().map(|p| p.1).collect();
    painter.add(Shape::line(chart.path(&path), Stroke::new(2.0, colour)));
    if let Some(&(_, first)) = points.first() {
        painter.circle_stroke(chart.at(first), 4.0, Stroke::new(1.5, colour));
    }
    let nearest = points
        .iter()
        .min_by(|a, b| (a.0 - freq_mhz).abs().total_cmp(&(b.0 - freq_mhz).abs()));
    if let Some(&(_, here)) = nearest {
        painter.circle_filled(chart.at(here), 4.5, colour);
    }
}

pub fn show(ui: &mut Ui, sweep: &[FreqResult], a: &Antenna, freq_mhz: f64) {
    let size = Vec2::new(
        ui.available_width(),
        (ui.available_height() - 4.0).max(200.0),
    );
    let (response, painter) = ui.allocate_painter(size, Sense::hover());
    let rect = response.rect;
    let chart = Chart {
        centre: rect.center(),
        radius: rect.width().min(rect.height()) / 2.0 - 8.0,
    };
    let text = ui.visuals().text_color();
    let faint = ui.visuals().weak_text_color().gamma_multiply(0.45);
    grid(&painter, &chart, faint, text);
    let simulated = |r: &FreqResult| Complex64::new(r.feed.r_ohm, r.feed.x_ohm);
    let reference = a.feed.reference_ohm();
    let antenna: Vec<(f64, Complex64)> = sweep
        .iter()
        .map(|r| (r.freq_mhz, gamma(simulated(r) / reference)))
        .collect();
    let radio: Vec<(f64, Complex64)> = sweep
        .iter()
        .filter_map(|r| {
            let seen = rf::impedance_at_radio(a, r.freq_mhz, simulated(r))?;
            Some((r.freq_mhz, gamma(seen / 50.0)))
        })
        .collect();
    trace(&painter, &chart, &antenna, freq_mhz, ANTENNA);
    // each trace is centred on its own system impedance; say so when they differ
    let name = if (a.feed.z0_ohm - 50.0).abs() > 1e-9 {
        format!("antenna (simulated, centre = {reference:.0} ohm)")
    } else {
        "antenna (simulated)".to_string()
    };
    let mut key = vec![(name, ANTENNA)];
    if !radio.is_empty() {
        trace(&painter, &chart, &radio, freq_mhz, RADIO);
        key.push(("radio end of coax (simulated)".into(), RADIO));
    }
    // the same reach as the budget: a reading from another band does not belong here
    if let Some(m) = a.measured.filter(|&m| rf::reading_applies(m, freq_mhz)) {
        let z = Complex64::new(m.r_ohm, m.x_ohm);
        painter.circle_filled(chart.at(gamma(z / 50.0)), 5.0, MEASURED);
        let end = match m.at {
            MeasuredAt::Radio => "radio",
            MeasuredAt::Antenna => "antenna",
        };
        key.push((format!("your reading, {end} end"), MEASURED));
    }
    key.push(("ring: low end of sweep, dot: your frequency".into(), text));
    for (row, (label, colour)) in key.into_iter().enumerate() {
        let at = rect.left_top() + Vec2::new(4.0, 4.0 + 14.0 * row as f32);
        let font = FontId::proportional(11.0);
        painter.text(at, Align2::LEFT_TOP, label, font, colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landmarks() {
        assert!(gamma(Complex64::ONE).norm() < 1e-12);
        assert!((gamma(Complex64::ZERO) + 1.0).norm() < 1e-12);
        // pure reactance sits on the rim
        assert!((gamma(Complex64::new(0.0, 0.7)).norm() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn grid_lines_stay_on_the_chart() {
        for r in RESISTANCES {
            assert!(resistance_circle(r).iter().all(|g| g.norm() < 1.0 + 1e-9));
        }
        for x in REACTANCES {
            let arc = reactance_arc(x);
            assert!(arc.iter().all(|g| g.norm() < 1.0 + 1e-9 && g.im >= -1e-9));
        }
    }
}

//! Stretching a straight wire between two supports: rope, wire and rope in one straight
//! line from one attachment point to the other. Geometry only: no sag, stretch or sway.

/// Attachment points of the two ends, and the ground distance between the supports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    pub start_height_m: f64,
    pub end_height_m: f64,
    pub spacing_m: f64,
}

/// Where a wire ends up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hang {
    pub start_height_m: f64,
    pub end_height_m: f64,
    pub start_rope_m: f64,
    pub end_rope_m: f64,
    /// Ground distance the wire covers.
    pub span_m: f64,
}

impl Site {
    /// Straight-line distance between the attachment points.
    pub fn line_m(&self) -> f64 {
        self.spacing_m
            .hypot(self.end_height_m - self.start_height_m)
    }

    /// `wire_m` of wire with `start_rope_m` of rope before it and whatever is left after
    /// it. None when that leaves less than nothing.
    pub fn hang(&self, wire_m: f64, start_rope_m: f64) -> Option<Hang> {
        let line = self.line_m();
        let end_rope_m = line - wire_m - start_rope_m;
        // rounding error must not refuse an exact fit
        if line <= 0.0 || end_rope_m < -1e-9 {
            return None;
        }
        let rise = (self.end_height_m - self.start_height_m) / line;
        Some(Hang {
            start_height_m: self.start_height_m + rise * start_rope_m,
            end_height_m: self.start_height_m + rise * (start_rope_m + wire_m),
            start_rope_m,
            end_rope_m: end_rope_m.max(0.0),
            span_m: wire_m * self.spacing_m / line,
        })
    }

    /// How much higher one attachment must be than the other for a line of `line_m`
    /// between them; 0 when the supports are far enough apart already.
    pub fn drop_for(&self, line_m: f64) -> f64 {
        (line_m.powi(2) - self.spacing_m.powi(2)).max(0.0).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: Site = Site {
        start_height_m: 20.0,
        end_height_m: 30.0,
        spacing_m: 24.0,
    };

    #[test]
    fn rope_wire_and_rope_make_up_the_line() {
        // a 10-24-26 triangle
        assert!((SITE.line_m() - 26.0).abs() < 1e-12);
        let h = SITE.hang(13.0, 2.6).unwrap();
        assert!((h.start_height_m - 21.0).abs() < 1e-12);
        assert!((h.end_height_m - 26.0).abs() < 1e-12);
        assert!((h.end_rope_m - 10.4).abs() < 1e-12);
        assert!((h.span_m - 12.0).abs() < 1e-12);
        // the wire's own length survives
        assert!((h.span_m.hypot(h.end_height_m - h.start_height_m) - 13.0).abs() < 1e-12);
    }

    #[test]
    fn a_wire_longer_than_the_line_does_not_hang() {
        assert!(SITE.hang(26.0, 0.0).is_some());
        assert!(SITE.hang(25.0, 1.1).is_none());
    }

    #[test]
    fn dropping_an_end_makes_the_line_longer() {
        assert!((SITE.drop_for(26.0) - 10.0).abs() < 1e-12);
        assert_eq!(SITE.drop_for(20.0), 0.0);
    }
}

//! A lossy transmission line with a real characteristic impedance.

use num_complex::Complex64;

const SPEED_OF_LIGHT_M_S: f64 = 299_792_458.0;
/// Decibels in one neper.
const DB_PER_NEPER: f64 = 8.685_889_638;

#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub z0_ohm: f64,
    /// Attenuation over the whole run, nepers.
    nepers: f64,
    /// Electrical length, radians.
    radians: f64,
}

impl Line {
    pub fn new(
        z0_ohm: f64,
        matched_loss_db: f64,
        length_m: f64,
        velocity_factor: f64,
        freq_mhz: f64,
    ) -> Self {
        let speed = velocity_factor * SPEED_OF_LIGHT_M_S;
        Line {
            z0_ohm,
            nepers: matched_loss_db / DB_PER_NEPER,
            radians: std::f64::consts::TAU * freq_mhz * 1e6 * length_m / speed,
        }
    }

    /// (cosh, sinh) of the line's complex length. Not tanh: that divides by zero on a
    /// lossless quarter wave.
    fn hyperbolics(self) -> (Complex64, Complex64) {
        let length = Complex64::new(self.nepers, self.radians);
        (length.cosh(), length.sinh())
    }

    /// Impedance seen at the near end with `load` at the far end.
    pub fn input_impedance(self, load: Complex64) -> Complex64 {
        let ((c, s), z0) = (self.hyperbolics(), self.z0_ohm);
        z0 * (load * c + z0 * s) / (z0 * c + load * s)
    }

    /// The load that would present `input` at the near end: the line taken back out of a
    /// measurement.
    pub fn load_from_input(self, input: Complex64) -> Complex64 {
        let ((c, s), z0) = (self.hyperbolics(), self.z0_ohm);
        z0 * (input * c - z0 * s) / (z0 * c - input * s)
    }

    /// Share of the power entering the line that reaches `load`, standing waves included.
    pub fn delivered_fraction(self, load: Complex64) -> f64 {
        let gamma2 = ((load - self.z0_ohm) / (load + self.z0_ohm)).norm_sqr();
        let grow = (2.0 * self.nepers).exp();
        (1.0 - gamma2) / (grow - gamma2 / grow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(re: f64, im: f64) -> Complex64 {
        Complex64::new(re, im)
    }

    #[test]
    fn matched_line_loses_exactly_its_rating() {
        let line = Line::new(50.0, 3.0103, 20.0, 0.66, 14.2);
        assert!((line.delivered_fraction(z(50.0, 0.0)) - 0.5).abs() < 1e-4);
        assert!((line.input_impedance(z(50.0, 0.0)) - z(50.0, 0.0)).norm() < 1e-9);
    }

    #[test]
    fn quarter_wave_inverts() {
        // velocity factor 1 at 299.792458 MHz makes a wavelength one metre
        let line = Line::new(50.0, 0.0, 0.25, 1.0, 299.792_458);
        let seen = line.input_impedance(z(100.0, 0.0));
        assert!((seen - z(25.0, 0.0)).norm() < 1e-6, "{seen}");
    }

    #[test]
    fn standing_waves_add_loss() {
        let line = Line::new(50.0, 1.0, 30.0, 0.82, 14.2);
        let matched = line.delivered_fraction(z(50.0, 0.0));
        // textbook: SWR 10 on a 1 dB line costs about 3.5 dB in total
        let mismatched = line.delivered_fraction(z(500.0, 0.0));
        let total_db = -10.0 * mismatched.log10();
        assert!(mismatched < matched);
        assert!((3.3..3.8).contains(&total_db), "{total_db}");
    }

    #[test]
    fn de_embedding_undoes_the_line() {
        let line = Line::new(50.0, 1.4, 17.0, 0.82, 21.2);
        let load = z(30.0, -75.0);
        let back = line.load_from_input(line.input_impedance(load));
        assert!((back - load).norm() < 1e-9, "{back}");
    }
}

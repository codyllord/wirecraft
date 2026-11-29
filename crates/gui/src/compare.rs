//! A solution kept aside to compare the current one against.

use model::Antenna;
use nec::FreqResult;

#[derive(Clone)]
pub struct Kept {
    pub antenna: Antenna,
    pub result: FreqResult,
    pub sweep: Vec<FreqResult>,
}

impl Kept {
    pub fn summary(&self) -> String {
        let reference = self.antenna.feed.reference_ohm();
        let gain = self.result.peak().map_or(f64::NAN, |p| p.gain_dbi);
        let far = self.result.far_field_fraction().unwrap_or(f64::NAN);
        format!(
            "kept: {} at {} MHz\n  SWR {:.2}  {:+.2} dBi  {:.0}% to far field",
            self.antenna.name,
            self.result.freq_mhz,
            self.result.feed.swr(reference),
            gain,
            100.0 * far
        )
    }
}

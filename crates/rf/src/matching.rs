//! Tuner networks: component values for a 50 ohm match, and what the components cost.
//!
//! Design assumes perfect parts; loss and the leftover mismatch are then worked out with
//! finite Q. A network is a ladder, listed from the load back towards the transmitter.

use num_complex::Complex64;

const TARGET_OHM: f64 = 50.0;
/// Reactances and susceptances smaller than this need no component.
const NEGLIGIBLE: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    /// Two components; the lowest-loss arrangement that matches is chosen.
    L,
    /// Shunt, series, shunt (low pass).
    Pi,
    /// Series, shunt, series (the high-pass arrangement of most manual tuners).
    T,
}

#[derive(Clone, Copy, Debug)]
pub struct Tuner {
    pub topology: Topology,
    pub inductor_q: f64,
    pub capacitor_q: f64,
    /// Working Q of a pi or T network; raised if too low to match the load. Unused for L.
    pub network_q: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    InductorUh(f64),
    CapacitorPf(f64),
}

#[derive(Clone, Copy, Debug)]
pub struct Element {
    /// In series with the signal path, else from it to ground.
    pub series: bool,
    pub part: Part,
}

#[derive(Debug)]
pub struct Network {
    pub elements: Vec<Element>,
    /// Share of the power put in that reaches the load.
    pub efficiency: f64,
    /// What the transmitter sees, losses included.
    pub input: Complex64,
    pub network_q_raised: bool,
}

/// An ideal design step: (series?, reactance in ohms if series, else susceptance in siemens).
type Step = (bool, f64);

/// Every two-component match from `z` to the target.
fn l_designs(z: Complex64) -> Vec<Vec<Step>> {
    let mut found = Vec::new();
    // series part at the load, shunt part on the transmitter side
    if z.re <= TARGET_OHM {
        let total = (z.re * (TARGET_OHM - z.re)).sqrt();
        for x in [total, -total] {
            let shunt = x / (z.re * z.re + x * x);
            found.push(vec![(true, x - z.im), (false, shunt)]);
        }
    }
    // shunt part at the load, series part on the transmitter side
    let y = z.inv();
    if y.re <= 1.0 / TARGET_OHM {
        let total = (y.re / TARGET_OHM - y.re * y.re).max(0.0).sqrt();
        for b in [total, -total] {
            let series = b / (y.re * y.re + b * b);
            found.push(vec![(false, b - y.im), (true, series)]);
        }
    }
    found
}

/// Two L sections meeting at a low "virtual" resistance. Returns the design and the Q used.
fn pi_design(z: Complex64, q: f64) -> (Vec<Step>, f64) {
    let y = z.inv();
    let load_r = 1.0 / y.re;
    let high = load_r.max(TARGET_OHM);
    let low = load_r.min(TARGET_OHM);
    // below this the virtual resistance would not be under both ends
    let q = q.max((high / low - 1.0).sqrt() * 1.05).max(0.1);
    let virtual_r = high / (1.0 + q * q);
    let q_load = (load_r / virtual_r - 1.0).sqrt();
    let q_source = (TARGET_OHM / virtual_r - 1.0).sqrt();
    let steps = vec![
        // cancel the load's susceptance, then the load-side capacitor
        (false, q_load / load_r - y.im),
        (true, virtual_r * (q_load + q_source)),
        (false, q_source / TARGET_OHM),
    ];
    (steps, q)
}

/// Two L sections meeting at a high virtual resistance.
fn t_design(z: Complex64, q: f64) -> (Vec<Step>, f64) {
    let low = z.re.min(TARGET_OHM);
    let high = z.re.max(TARGET_OHM);
    let q = q.max((high / low - 1.0).sqrt() * 1.05).max(0.1);
    let virtual_r = low * (1.0 + q * q);
    let q_load = (virtual_r / z.re - 1.0).sqrt();
    let q_source = (virtual_r / TARGET_OHM - 1.0).sqrt();
    let steps = vec![
        (true, -z.re * q_load - z.im),
        // shunt inductor: both sections' susceptances together
        (false, -(q_load + q_source) / virtual_r),
        (true, -TARGET_OHM * q_source),
    ];
    (steps, q)
}

/// Turn ideal reactances into parts and run the power through them with their losses.
fn realise(load: Complex64, steps: &[Step], tuner: Tuner, omega: f64) -> Network {
    let mut z = load;
    let mut efficiency = 1.0;
    let mut elements = Vec::new();
    for &(series, value) in steps {
        if value.abs() < NEGLIGIBLE {
            continue;
        }
        let reactance = if series { value } else { -1.0 / value };
        let (part, q) = if reactance > 0.0 {
            (Part::InductorUh(reactance / omega * 1e6), tuner.inductor_q)
        } else {
            let farads = -1.0 / (omega * reactance);
            (Part::CapacitorPf(farads * 1e12), tuner.capacitor_q)
        };
        let component = Complex64::new(reactance.abs() / q, reactance);
        if series {
            // same current through both: power splits by resistance
            let total = z + component;
            efficiency *= z.re / total.re;
            z = total;
        } else {
            // same voltage across both: power splits by conductance
            let total = z.inv() + component.inv();
            efficiency *= z.inv().re / total.re;
            z = total.inv();
        }
        elements.push(Element { series, part });
    }
    Network {
        elements,
        efficiency,
        input: z,
        network_q_raised: false,
    }
}

/// A network matching `load` to 50 ohm at `freq_mhz`.
pub fn design(load: Complex64, freq_mhz: f64, tuner: Tuner) -> Result<Network, String> {
    let positive = |v: f64| v.is_finite() && v > 0.0;
    if !(positive(load.re) && load.im.is_finite() && positive(freq_mhz)) {
        return Err("cannot match a load without positive resistance".into());
    }
    if !(positive(tuner.inductor_q) && positive(tuner.capacitor_q) && positive(tuner.network_q)) {
        return Err("component and network Q must be positive".into());
    }
    let omega = std::f64::consts::TAU * freq_mhz * 1e6;
    let build = |steps: &[Step]| realise(load, steps, tuner, omega);
    let (steps, used_q) = match tuner.topology {
        Topology::L => {
            return l_designs(load)
                .iter()
                .map(|steps| build(steps))
                .max_by(|a, b| a.efficiency.total_cmp(&b.efficiency))
                .ok_or_else(|| "no two-component match exists".into());
        }
        Topology::Pi => pi_design(load, tuner.network_q),
        Topology::T => t_design(load, tuner.network_q),
    };
    let mut network = build(&steps);
    network.network_q_raised = used_q > tuner.network_q + 1e-9;
    Ok(network)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swr;

    const ALL: [Topology; 3] = [Topology::L, Topology::Pi, Topology::T];

    fn tuner(topology: Topology, q: f64) -> Tuner {
        Tuner {
            topology,
            inductor_q: q,
            capacitor_q: q,
            network_q: 5.0,
        }
    }

    const LOADS: [(f64, f64); 7] = [
        (10.0, 0.0),
        (25.0, -60.0),
        (50.0, 40.0),
        (120.0, 0.0),
        (300.0, 250.0),
        (2000.0, -900.0),
        (5.0, 300.0),
    ];

    #[test]
    fn near_perfect_parts_give_a_near_perfect_match() {
        for topology in ALL {
            for (r, x) in LOADS {
                let load = Complex64::new(r, x);
                let n = design(load, 14.1, tuner(topology, 1e9)).unwrap();
                let left = swr(n.input, 50.0);
                assert!(left < 1.001, "{topology:?} {load}: SWR {left}");
                assert!(n.efficiency > 0.9999, "{topology:?} {load}");
            }
        }
    }

    #[test]
    fn lossy_parts_cost_power() {
        for topology in ALL {
            let n = design(Complex64::new(10.0, 0.0), 7.1, tuner(topology, 100.0)).unwrap();
            assert!((0.8..1.0).contains(&n.efficiency), "{topology:?}");
        }
        // a two-component match has no Q to choose: the harder load must cost more
        let at = |r| {
            design(Complex64::new(r, 0.0), 7.1, tuner(Topology::L, 100.0))
                .unwrap()
                .efficiency
        };
        assert!(at(2.0) < at(10.0));
    }

    #[test]
    fn l_network_loss_matches_the_textbook_estimate() {
        // matching 200 ohm to 50: Q = sqrt(3), loss about Q / Qu for one lossy part
        let mut t = tuner(Topology::L, 1e9);
        t.inductor_q = 100.0;
        let n = design(Complex64::new(200.0, 0.0), 14.1, t).unwrap();
        let lost = 1.0 - n.efficiency;
        assert!((0.012..0.022).contains(&lost), "{lost}");
    }

    #[test]
    fn too_low_a_network_q_is_raised_and_said_so() {
        let n = design(
            Complex64::new(2000.0, 0.0),
            14.1,
            tuner(Topology::Pi, 200.0),
        )
        .unwrap();
        assert!(n.network_q_raised);
        assert!(swr(n.input, 50.0) < 1.2);
    }

    #[test]
    fn nonsense_is_refused() {
        let load = Complex64::new(0.0, 10.0);
        assert!(design(load, 14.1, tuner(Topology::L, 100.0)).is_err());
        let load = Complex64::new(50.0, 0.0);
        assert!(design(load, 14.1, tuner(Topology::T, 0.0)).is_err());
    }
}

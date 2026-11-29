//! Nelder-Mead downhill simplex: no derivatives, which an engine run cannot give.

/// Size of the first steps, as a fraction of a dimension.
const FIRST_STEP: f64 = 0.04;
/// A restart has to gain this much to be worth another.
const WORTH_RESTARTING: f64 = 1e-6;
const MAX_RESTARTS: usize = 4;
/// The simplex has settled when it is this small in every direction.
const SETTLED_SIZE: f64 = 2e-4;

pub struct Found {
    pub at: Vec<f64>,
    pub cost: f64,
    pub trials: usize,
    pub settled: bool,
}

/// A point and its cost.
type Vertex = (Vec<f64>, f64);

/// Minimise `f` within `bounds` (the same for every variable). `f` returns `None` to stop.
pub fn minimise(
    start: &[f64],
    bounds: (f64, f64),
    max_trials: usize,
    mut f: impl FnMut(&[f64]) -> Option<f64>,
) -> Found {
    let mut trials = 0;
    let mut best: Vertex = (start.to_vec(), f64::INFINITY);
    let mut eval = |mut x: Vec<f64>| -> Option<Vertex> {
        x.iter_mut().for_each(|v| *v = v.clamp(bounds.0, bounds.1));
        if trials >= max_trials {
            return None;
        }
        let cost = f(&x)?;
        trials += 1;
        if cost < best.1 {
            best = (x.clone(), cost);
        }
        Some((x, cost))
    };
    // Clamping can flatten the simplex against a bound, where it can never leave. So once it
    // settles, start a fresh one from the best point until that stops paying.
    let mut from = start.to_vec();
    let mut reached = f64::INFINITY;
    let mut settled = false;
    for _ in 0..=MAX_RESTARTS {
        let Some(lowest) = descend(&from, bounds.1, &mut eval) else {
            settled = false;
            break;
        };
        settled = true;
        if lowest.1 > reached - WORTH_RESTARTING {
            break;
        }
        (from, reached) = lowest;
    }
    Found {
        at: best.0,
        cost: best.1,
        trials,
        settled,
    }
}

/// `None` if `eval` called a halt; the simplex's lowest point once it has settled.
fn descend(
    start: &[f64],
    upper: f64,
    eval: &mut impl FnMut(Vec<f64>) -> Option<Vertex>,
) -> Option<Vertex> {
    let n = start.len();
    let mut simplex = vec![eval(start.to_vec())?];
    for i in 0..n {
        let mut x = start.to_vec();
        // step inwards from an upper bound, or the step would be clamped away
        x[i] += if x[i] + FIRST_STEP > upper {
            -FIRST_STEP
        } else {
            FIRST_STEP
        };
        simplex.push(eval(x)?);
    }
    loop {
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        let size = (0..n)
            .flat_map(|i| simplex.iter().map(move |v| (i, v.0[i])))
            .map(|(i, v)| (v - simplex[0].0[i]).abs())
            .fold(0.0, f64::max);
        if size < SETTLED_SIZE {
            return Some(simplex.swap_remove(0));
        }
        step(&mut simplex, eval)?;
    }
}

fn step(simplex: &mut [Vertex], eval: &mut impl FnMut(Vec<f64>) -> Option<Vertex>) -> Option<()> {
    let n = simplex.len() - 1;
    let centre: Vec<f64> = (0..n)
        .map(|i| simplex[..n].iter().map(|v| v.0[i]).sum::<f64>() / n as f64)
        .collect();
    let worst = simplex[n].clone();
    let along = |t: f64| -> Vec<f64> {
        (0..n)
            .map(|i| centre[i] + t * (centre[i] - worst.0[i]))
            .collect()
    };
    let reflected = eval(along(1.0))?;
    if reflected.1 < simplex[0].1 {
        let further = eval(along(2.0))?;
        simplex[n] = if further.1 < reflected.1 {
            further
        } else {
            reflected
        };
    } else if reflected.1 < simplex[n - 1].1 {
        simplex[n] = reflected;
    } else {
        let outside = reflected.1 < worst.1;
        let contracted = eval(along(if outside { 0.5 } else { -0.5 }))?;
        if contracted.1 < worst.1.min(reflected.1) {
            simplex[n] = contracted;
        } else {
            // nothing worked: draw everything towards the best point
            let anchor = simplex[0].0.clone();
            for vertex in simplex.iter_mut().skip(1) {
                let x = (0..n)
                    .map(|i| anchor[i] + 0.5 * (vertex.0[i] - anchor[i]))
                    .collect();
                *vertex = eval(x)?;
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_bottom_of_a_bowl() {
        let f = |x: &[f64]| Some((x[0] - 1.1).powi(2) + 3.0 * (x[1] - 0.9).powi(2));
        let found = minimise(&[1.0, 1.0], (0.5, 1.5), 500, f);
        assert!(found.settled, "{}", found.trials);
        assert!((found.at[0] - 1.1).abs() < 1e-3 && (found.at[1] - 0.9).abs() < 1e-3);
    }

    #[test]
    fn does_not_stick_to_a_bound() {
        // a curved valley whose descent runs into the upper bound before turning back inside
        let f = |x: &[f64]| {
            let (a, b) = (x[0] - 1.45, x[1] - 1.0);
            Some(a * a + 50.0 * (b - 2.0 * a * a).powi(2))
        };
        let found = minimise(&[0.6, 1.4], (0.5, 1.5), 2000, f);
        assert!(found.cost < 1e-5, "{:?} {}", found.at, found.cost);
    }

    #[test]
    fn respects_bounds_limits_and_stops() {
        let found = minimise(&[1.0], (0.9, 1.1), 500, |x| Some(-x[0]));
        assert!((found.at[0] - 1.1).abs() < 1e-9);
        let found = minimise(&[1.0], (0.5, 1.5), 3, |x| Some(x[0]));
        assert!(!found.settled && found.trials == 3);
        let found = minimise(&[1.0], (0.5, 1.5), 100, |_| None);
        assert_eq!((found.trials, found.settled), (0, false));
    }
}

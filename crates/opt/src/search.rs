//! Nelder-Mead downhill simplex: no derivatives, which an engine run cannot give.

/// Size of the first steps, as a fraction of a dimension.
const FIRST_STEP: f64 = 0.04;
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
    let settled = descend(start, &mut eval).is_some();
    Found {
        at: best.0,
        cost: best.1,
        trials,
        settled,
    }
}

/// `None` if `eval` called a halt; `Some` once the simplex has settled.
fn descend(start: &[f64], eval: &mut impl FnMut(Vec<f64>) -> Option<Vertex>) -> Option<()> {
    let n = start.len();
    let mut simplex = vec![eval(start.to_vec())?];
    for i in 0..n {
        let mut x = start.to_vec();
        x[i] += FIRST_STEP;
        simplex.push(eval(x)?);
    }
    loop {
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        let size = (0..n)
            .flat_map(|i| simplex.iter().map(move |v| (i, v.0[i])))
            .map(|(i, v)| (v - simplex[0].0[i]).abs())
            .fold(0.0, f64::max);
        if size < SETTLED_SIZE {
            return Some(());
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
    fn respects_bounds_limits_and_stops() {
        let found = minimise(&[1.0], (0.9, 1.1), 500, |x| Some(-x[0]));
        assert!((found.at[0] - 1.1).abs() < 1e-9);
        let found = minimise(&[1.0], (0.5, 1.5), 3, |x| Some(x[0]));
        assert!(!found.settled && found.trials == 3);
        let found = minimise(&[1.0], (0.5, 1.5), 100, |_| None);
        assert_eq!((found.trials, found.settled), (0, false));
    }
}

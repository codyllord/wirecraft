//! Changes to a wire list that keep the feed and loads pointing at the right wire.

use model::{Antenna, Load, Wire};

/// "wire 3", or the first such name not yet taken.
fn unused_name(a: &Antenna) -> String {
    (1..)
        .map(|n| format!("wire {n}"))
        .find(|name| a.wire_index(name).is_none())
        .unwrap_or_default()
}

/// A new wire carrying on upwards from the end of wire `after`.
pub fn add_wire(a: &mut Antenna, after: usize) -> usize {
    let template = a.wires.get(after);
    let start = template.map_or([0.0, 0.0, 5.0], |w| w.end);
    let wire = Wire {
        name: unused_name(a),
        start,
        end: [start[0], start[1], start[2] + 2.0],
        diameter_mm: template.map_or(2.0, |w| w.diameter_mm),
        segments: None,
    };
    a.wires.push(wire);
    a.wires.len() - 1
}

/// Rename a wire, unless the name is taken or empty.
pub fn rename(a: &mut Antenna, loads: &mut [Load], index: usize, to: &str) -> bool {
    if to.is_empty() || a.wire_index(to).is_some() {
        return false;
    }
    let from = std::mem::replace(&mut a.wires[index].name, to.to_string());
    if a.feed.wire == from {
        a.feed.wire = to.to_string();
    }
    for load in loads.iter_mut().filter(|l| l.wire == from) {
        load.wire = to.to_string();
    }
    true
}

/// Cut a wire in two at its middle so something can join there. The feed and loads stay where
/// they were in space.
pub fn split(a: &mut Antenna, loads: &mut [Load], index: usize) -> usize {
    let whole = a.wires[index].clone();
    let middle = [0, 1, 2].map(|i| (whole.start[i] + whole.end[i]) / 2.0);
    let mut second = whole.clone();
    second.name = unused_name(a);
    second.start = middle;
    second.segments = None;
    let first = &mut a.wires[index];
    first.end = middle;
    first.segments = None;
    let moved = |wire: &mut String, at: &mut f64| {
        if *wire != whole.name {
            return;
        }
        if *at > 0.5 {
            *wire = second.name.clone();
            *at = 2.0 * *at - 1.0;
        } else {
            *at *= 2.0;
        }
    };
    moved(&mut a.feed.wire, &mut a.feed.at);
    for load in loads.iter_mut() {
        moved(&mut load.wire, &mut load.at);
    }
    a.wires.insert(index + 1, second);
    index + 1
}

/// Remove a wire and any loads on it; a feed on it moves to the first wire left. The last wire
/// cannot be removed.
pub fn remove(a: &mut Antenna, loads: &mut Vec<Load>, index: usize) {
    if a.wires.len() < 2 {
        return;
    }
    let gone = a.wires.remove(index).name;
    loads.retain(|l| l.wire != gone);
    if a.feed.wire == gone {
        a.feed.wire = a.wires[0].name.clone();
        a.feed.at = 0.5;
    }
}

/// Every wire end except those of wire `index`, labelled, for joining to.
pub fn other_ends(a: &Antenna, index: usize) -> Vec<(String, [f64; 3])> {
    a.wires
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != index)
        .flat_map(|(_, w)| {
            [
                (format!("start of {}", w.name), w.start),
                (format!("end of {}", w.name), w.end),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Ground, Kind, Template};

    fn dipole() -> (Antenna, Vec<Load>) {
        let a = Template::sized(Kind::Dipole, 14.1).build(Ground::default(), None);
        let load = Load {
            wire: "radiator".into(),
            at: 0.75,
            r_ohm: 1.0,
            l_uh: 1.0,
            c_pf: 0.0,
            parallel: false,
            q: None,
        };
        (a, vec![load])
    }

    #[test]
    fn splitting_keeps_feed_and_loads_in_place() {
        let (mut a, mut loads) = dipole();
        split(&mut a, &mut loads, 0);
        assert_eq!(a.wires[0].end, a.wires[1].start);
        // the centre feed is now the far end of the first half
        assert_eq!((a.feed.wire.as_str(), a.feed.at), ("radiator", 1.0));
        assert_eq!((loads[0].wire.as_str(), loads[0].at), ("wire 1", 0.5));
    }

    #[test]
    fn renaming_and_removing_carry_references() {
        let (mut a, mut loads) = dipole();
        assert!(rename(&mut a, &mut loads, 0, "element"));
        assert_eq!(
            (a.feed.wire.as_str(), loads[0].wire.as_str()),
            ("element", "element")
        );
        let added = add_wire(&mut a, 0);
        assert_eq!(a.wires[added].start, a.wires[0].end);
        assert!(!rename(&mut a, &mut loads, added, "element"));
        remove(&mut a, &mut loads, 0);
        assert!(loads.is_empty() && a.feed.wire == "wire 1");
        remove(&mut a, &mut loads, 0);
        assert_eq!(a.wires.len(), 1, "the last wire stays");
    }
}

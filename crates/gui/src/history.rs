//! Undo and redo by keeping whole copies, which are small.

/// Older steps than this are forgotten.
const DEPTH: usize = 200;

pub struct History<T> {
    past: Vec<T>,
    future: Vec<T>,
    present: T,
}

impl<T: Clone + PartialEq> History<T> {
    pub fn new(present: T) -> Self {
        History {
            past: Vec::new(),
            future: Vec::new(),
            present,
        }
    }

    /// Note the current state; does nothing if it is unchanged.
    pub fn record(&mut self, state: &T) {
        if *state == self.present {
            return;
        }
        self.past
            .push(std::mem::replace(&mut self.present, state.clone()));
        self.future.clear();
        if self.past.len() > DEPTH {
            self.past.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo(&mut self) -> Option<T> {
        let earlier = self.past.pop()?;
        self.future
            .push(std::mem::replace(&mut self.present, earlier));
        Some(self.present.clone())
    }

    pub fn redo(&mut self) -> Option<T> {
        let later = self.future.pop()?;
        self.past.push(std::mem::replace(&mut self.present, later));
        Some(self.present.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_back_and_forth() {
        let mut h = History::new(1);
        h.record(&1);
        assert!(!h.can_undo());
        h.record(&2);
        h.record(&3);
        assert_eq!(h.undo(), Some(2));
        assert_eq!(h.undo(), Some(1));
        assert_eq!(h.undo(), None);
        assert_eq!(h.redo(), Some(2));
        // a new edit drops the redo branch
        h.record(&9);
        assert!(!h.can_redo());
        assert_eq!(h.undo(), Some(2));
    }
}

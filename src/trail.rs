//! Back and Forward between the threads that were open, as in a browser.

use std::{cell::RefCell, path::PathBuf, rc::Rc};
use uuid::Uuid;

const LIMIT: usize = 100;

/// Something the main pane can show.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Stop {
    Thread(Uuid),
    /// An empty message box for this project, or for no project.
    New(Option<PathBuf>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Back,
    Forward,
}

#[derive(Default)]
struct Visits {
    stops: Vec<Stop>,
    at: usize,
}

impl Visits {
    fn find(&self, direction: Direction, open: impl Fn(&Stop) -> bool) -> Option<usize> {
        match direction {
            Direction::Back => (0..self.at).rev().find(|&index| open(&self.stops[index])),
            Direction::Forward => {
                (self.at + 1..self.stops.len()).find(|&index| open(&self.stops[index]))
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct Trail(Rc<RefCell<Visits>>);

impl Trail {
    /// Note what is on screen. Arriving by `step` adds nothing.
    pub fn observe(&self, stop: Stop) {
        let mut visits = self.0.borrow_mut();
        if visits.stops.get(visits.at) == Some(&stop) {
            return;
        }
        let keep = (visits.at + 1).min(visits.stops.len());
        visits.stops.truncate(keep);
        if visits.stops.last() != Some(&stop) {
            visits.stops.push(stop);
        }
        if visits.stops.len() > LIMIT {
            visits.stops.remove(0);
        }
        visits.at = visits.stops.len() - 1;
    }

    /// `open` says whether a stop can still be shown.
    pub fn can(&self, direction: Direction, open: impl Fn(&Stop) -> bool) -> bool {
        self.0.borrow().find(direction, open).is_some()
    }

    pub fn step(&self, direction: Direction, open: impl Fn(&Stop) -> bool) -> Option<Stop> {
        let mut visits = self.0.borrow_mut();
        let index = visits.find(direction, open)?;
        visits.at = index;
        Some(visits.stops[index].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward_follow_the_visits_and_skip_what_is_gone() {
        let [one, two, three] = [1, 2, 3].map(|id| Stop::Thread(Uuid::from_u128(id)));
        let trail = Trail::default();
        for stop in [&one, &one, &two, &three] {
            trail.observe(stop.clone());
        }
        let every = |_: &Stop| true;
        assert!(!trail.can(Direction::Forward, every));
        assert_eq!(
            trail.step(Direction::Back, |stop| *stop != two),
            Some(one.clone())
        );
        trail.observe(one.clone());
        assert!(!trail.can(Direction::Back, every));
        assert_eq!(trail.step(Direction::Forward, every), Some(two.clone()));
        trail.observe(Stop::New(None));
        assert!(!trail.can(Direction::Forward, every));
        trail.observe(three.clone());
        assert_eq!(trail.step(Direction::Back, every), Some(Stop::New(None)));
        assert_eq!(trail.step(Direction::Back, every), Some(two));
    }
}

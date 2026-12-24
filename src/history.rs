//! Bounded undo/redo history for colour states.
//!
//! A snapshot is small (a grade, an `Arc` to the selected LUT and the mix), so the
//! history stores them by value and never re-reads a LUT from disk while undoing.
//! Identical states are not recorded again, which keeps slider drags from flooding the
//! stack.

use crate::grade::Grade;
use crate::lut::Lut;
use std::path::PathBuf;
use std::sync::Arc;

pub const DEFAULT_LIMIT: usize = 128;
const MIX_EPSILON: f32 = 1e-6;

#[derive(Clone, Debug)]
pub struct Snapshot {
    /// What the user did, shown in the status line ("Авто: кино", "Сброс", …).
    pub label: String,
    pub grade: Grade,
    pub lut: Option<Arc<Lut>>,
    pub lut_path: Option<PathBuf>,
    pub lut_mix: f32,
}

impl Snapshot {
    pub fn new(label: &str, grade: &Grade) -> Self {
        Self {
            label: label.to_owned(),
            grade: grade.sanitized(),
            lut: None,
            lut_path: None,
            lut_mix: 1.0,
        }
    }

    /// Compares everything that can change the rendered image (the label is metadata).
    pub fn same_state(&self, other: &Snapshot) -> bool {
        let mix_equal = match (self.lut_mix.is_finite(), other.lut_mix.is_finite()) {
            (true, true) => (self.lut_mix - other.lut_mix).abs() <= MIX_EPSILON,
            (false, false) => true,
            _ => false,
        };
        self.grade == other.grade && self.lut_path == other.lut_path && mix_equal
    }
}

pub struct History {
    past: Vec<Snapshot>,
    future: Vec<Snapshot>,
    current: Snapshot,
    limit: usize,
}

impl History {
    pub fn new(initial: Snapshot) -> Self {
        Self::with_limit(initial, DEFAULT_LIMIT)
    }

    pub fn with_limit(initial: Snapshot, limit: usize) -> Self {
        Self {
            past: Vec::new(),
            future: Vec::new(),
            current: initial,
            limit: limit.max(1),
        }
    }

    pub fn current(&self) -> &Snapshot {
        &self.current
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo_depth(&self) -> usize {
        self.past.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.future.len()
    }

    /// Records a new state. Returns `false` when it is identical to the current one.
    pub fn push(&mut self, snapshot: Snapshot) -> bool {
        if snapshot.same_state(&self.current) {
            return false;
        }
        let previous = std::mem::replace(&mut self.current, snapshot);
        self.past.push(previous);
        if self.past.len() > self.limit {
            self.past.remove(0);
        }
        self.future.clear();
        true
    }

    /// Replaces the state without creating an undo step (used when opening a project).
    pub fn reset(&mut self, snapshot: Snapshot) {
        self.past.clear();
        self.future.clear();
        self.current = snapshot;
    }

    pub fn undo(&mut self) -> Option<Snapshot> {
        let previous = self.past.pop()?;
        let current = std::mem::replace(&mut self.current, previous);
        self.future.push(current);
        Some(self.current.clone())
    }

    pub fn redo(&mut self) -> Option<Snapshot> {
        let next = self.future.pop()?;
        let current = std::mem::replace(&mut self.current, next);
        self.past.push(current);
        if self.past.len() > self.limit {
            self.past.remove(0);
        }
        Some(self.current.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn records_steps_and_walks_them_back() {
        let start = Snapshot::new("открытие", &Grade::neutral());
        let mut history = History::new(start);
        assert!(!history.can_undo() && !history.can_redo());

        let mut brighter = Grade::neutral();
        brighter.brightness = 0.2;
        assert!(history.push(Snapshot::new("яркость", &brighter)));
        let mut contrasted = brighter;
        contrasted.contrast = 1.5;
        assert!(history.push(Snapshot::new("контраст", &contrasted)));

        let undone = history.undo().unwrap();
        assert_eq!(undone.label, "яркость");
        assert_eq!(undone.grade.brightness, 0.2);
        assert!(history.can_redo());
        let undone = history.undo().unwrap();
        assert_eq!(undone.label, "открытие");
        assert!(!history.can_undo());
        assert!(history.undo().is_none());

        let redone = history.redo().unwrap();
        assert_eq!(redone.label, "яркость");
        assert_eq!(redone.grade.brightness, 0.2);
    }

    #[test]
    fn identical_states_are_not_recorded_twice() {
        let mut history = History::new(Snapshot::new("старт", &Grade::neutral()));
        assert!(!history.push(Snapshot::new("то же", &Grade::neutral())));
        assert_eq!(history.undo_depth(), 0);
    }

    #[test]
    fn new_state_clears_redo_stack() {
        let mut history = History::new(Snapshot::new("старт", &Grade::neutral()));
        let mut grade = Grade::neutral();
        grade.contrast = 2.0;
        history.push(Snapshot::new("контраст", &grade));
        history.undo().unwrap();
        assert!(history.can_redo());
        let mut other = Grade::neutral();
        other.saturation = 0.5;
        history.push(Snapshot::new("насыщенность", &other));
        assert!(!history.can_redo());
    }

    #[test]
    fn history_is_bounded() {
        let mut history = History::with_limit(Snapshot::new("старт", &Grade::neutral()), 3);
        for step in 1..=10 {
            let mut grade = Grade::neutral();
            grade.brightness = step as f32 * 0.05;
            history.push(Snapshot::new(&format!("шаг {step}"), &grade));
        }
        assert_eq!(history.undo_depth(), 3);
        let mut last = None;
        while let Some(snapshot) = history.undo() {
            last = Some(snapshot);
        }
        assert!(last.is_some());
        assert!(history.undo_depth() == 0);
    }

    #[test]
    fn lut_state_participates_in_equality() {
        let mut base = Snapshot::new("lut", &Grade::neutral());
        base.lut_path = Some(PathBuf::from("/tmp/a.cube"));
        let mut same = Snapshot::new("lut", &Grade::neutral());
        same.lut_path = Some(PathBuf::from("/tmp/a.cube"));
        assert!(base.same_state(&same));
        same.lut_mix = 0.5;
        assert!(!base.same_state(&same));
        same.lut_mix = f32::NAN;
        base.lut_mix = f32::NAN;
        assert!(base.same_state(&same));
        assert!(Path::new("/tmp/a.cube").is_absolute());
    }

    #[test]
    fn reset_clears_but_keeps_the_given_state() {
        let mut history = History::new(Snapshot::new("старт", &Grade::neutral()));
        let mut grade = Grade::neutral();
        grade.contrast = 1.5;
        history.push(Snapshot::new("контраст", &grade));
        history.reset(Snapshot::new("сброс", &Grade::neutral()));
        assert!(!history.can_undo() && !history.can_redo());
        assert_eq!(history.current().label, "сброс");
    }
}

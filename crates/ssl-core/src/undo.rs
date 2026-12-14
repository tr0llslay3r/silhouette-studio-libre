//! Snapshot-based undo/redo.
//!
//! Each step stores the complete list of shapes before and after, rather
//! than per-edit inverse logic: at the size of a cutting design that's
//! cheap, and every edit -- including ones added later -- is undoable just
//! by calling `record` afterwards.
//!
//! `record` is diff-based: nothing changed (a click on empty canvas, a line
//! type change with nothing selected) pushes nothing.

use crate::shape::Shape;

#[derive(Clone, Debug)]
struct Step {
    /// English; the UI translates it.
    label: String,
    before: Vec<Shape>,
    after: Vec<Shape>,
    mergeable: bool,
}

#[derive(Clone, Debug)]
pub struct UndoHistory {
    steps: Vec<Step>,
    /// Steps 0..index are done.
    index: usize,
    /// The index at which the document was last saved; None if that state
    /// can no longer be reached.
    clean_index: Option<usize>,
    last: Vec<Shape>,
}

impl UndoHistory {
    pub fn new(shapes: &[Shape]) -> Self {
        UndoHistory {
            steps: Vec::new(),
            index: 0,
            clean_index: Some(0),
            last: shapes.to_vec(),
        }
    }

    /// Record the change since the last recorded state. `merge` folds
    /// consecutive steps with the same label into one (holding an arrow key
    /// to nudge) -- never into the saved state, so the unsaved-changes flag
    /// stays right. Returns whether a step was recorded.
    pub fn record(&mut self, label: &str, merge: bool, current: &[Shape]) -> bool {
        if current == self.last.as_slice() {
            return false;
        }
        self.steps.truncate(self.index);
        if self.clean_index.is_some_and(|c| c > self.index) {
            self.clean_index = None;
        }
        let can_merge = merge
            && self.clean_index != Some(self.index)
            && self
                .steps
                .last()
                .is_some_and(|s| s.mergeable && s.label == label);
        if can_merge {
            self.steps.last_mut().unwrap().after = current.to_vec();
        } else {
            self.steps.push(Step {
                label: label.to_string(),
                before: self.last.clone(),
                after: current.to_vec(),
                mergeable: merge,
            });
            self.index += 1;
        }
        self.last = current.to_vec();
        true
    }

    /// The shapes to restore, if there is anything to undo.
    pub fn undo(&mut self) -> Option<Vec<Shape>> {
        if self.index == 0 {
            return None;
        }
        self.index -= 1;
        self.last = self.steps[self.index].before.clone();
        Some(self.last.clone())
    }

    pub fn redo(&mut self) -> Option<Vec<Shape>> {
        let step = self.steps.get(self.index)?;
        self.last = step.after.clone();
        self.index += 1;
        Some(self.last.clone())
    }

    pub fn can_undo(&self) -> bool {
        self.index > 0
    }

    pub fn can_redo(&self) -> bool {
        self.index < self.steps.len()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.index
            .checked_sub(1)
            .map(|i| self.steps[i].label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.steps.get(self.index).map(|s| s.label.as_str())
    }

    /// Forget all history, e.g. after opening or starting a project.
    pub fn reset(&mut self, shapes: &[Shape]) {
        *self = UndoHistory::new(shapes);
    }

    /// The current state is what's saved.
    pub fn set_clean(&mut self) {
        self.clean_index = Some(self.index);
    }

    pub fn is_clean(&self) -> bool {
        self.clean_index == Some(self.index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LineType, Rgba};
    use kurbo::{Rect, Vec2};

    fn square() -> Shape {
        Shape::rect(Rect::new(0.0, 0.0, 10.0, 10.0), LineType::Cut)
    }

    #[test]
    fn record_without_changes_pushes_nothing() {
        let mut history = UndoHistory::new(&[]);
        assert!(!history.record("Move", false, &[]));
        assert!(!history.can_undo());
    }

    #[test]
    fn undo_and_redo_restore_everything() {
        let mut shapes = vec![square()];
        let mut history = UndoHistory::new(&shapes);
        shapes[0].pos = Vec2::new(5.0, 5.0);
        shapes[0].line_color = Rgba::rgb(255, 0, 0);
        shapes[0].line_type = LineType::Score;
        history.record("Move", false, &shapes);
        assert_eq!(history.undo_label(), Some("Move"));
        let before = history.undo().unwrap();
        assert_eq!(before[0], square_with_id(&shapes[0]));
        assert_eq!(history.redo().unwrap(), shapes);
    }

    fn square_with_id(like: &Shape) -> Shape {
        Shape {
            id: like.id,
            ..square()
        }
    }

    #[test]
    fn new_edit_after_undo_discards_redo() {
        let mut shapes = vec![square()];
        let mut history = UndoHistory::new(&[]);
        history.record("Draw", false, &shapes);
        history.undo();
        shapes.push(square());
        history.record("Draw", false, &shapes);
        assert!(!history.can_redo());
    }

    #[test]
    fn nudges_merge_but_never_into_the_saved_state() {
        let mut shapes = vec![square()];
        let mut history = UndoHistory::new(&shapes);
        for _ in 0..3 {
            shapes[0].pos.x += 1.0;
            history.record("Nudge", true, &shapes);
        }
        assert!(history.undo().is_some());
        assert!(!history.can_undo());
        history.redo();
        history.set_clean();
        shapes[0].pos.x += 1.0;
        history.record("Nudge", true, &shapes);
        assert!(!history.is_clean());
        history.undo();
        assert!(history.is_clean());
    }

    #[test]
    fn clean_state_is_lost_when_its_branch_is_discarded() {
        let mut shapes = vec![square()];
        let mut history = UndoHistory::new(&shapes);
        shapes[0].pos.x = 1.0;
        history.record("Move", false, &shapes);
        history.set_clean();
        history.undo();
        shapes[0].pos.x = 2.0;
        history.record("Move", false, &shapes);
        assert!(!history.is_clean());
        history.undo();
        assert!(!history.is_clean());
    }
}

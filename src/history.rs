//! Snapshot-based undo/redo. Image pixels live behind `Arc`, so a snapshot of the
//! whole document costs little more than its vector geometry and strings.

use crate::model::Document;

pub struct History {
    undo: Vec<Document>,
    redo: Vec<Document>,
    limit: usize,
    revision: u64,
}

impl Default for History {
    fn default() -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), limit: 200, revision: 0 }
    }
}

impl History {
    /// Changes whenever history is recorded or rewound.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Put `doc` back to the last checkpoint and forget it (an abandoned drag).
    pub fn revert(&mut self, doc: &mut Document) {
        if let Some(prev) = self.undo.pop() {
            *doc = prev;
        }
    }

    /// Record `doc` as it is *before* a modification.
    pub fn checkpoint(&mut self, doc: &Document) {
        self.push(doc.clone());
    }

    /// Record an already-captured snapshot of the state before a modification.
    pub fn push(&mut self, before: Document) {
        self.revision += 1;
        if self.undo.last() == Some(&before) {
            return;
        }
        self.undo.push(before);
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Forget the most recent checkpoint (the modification turned out to be a no-op).
    pub fn discard_last(&mut self) {
        self.undo.pop();
    }

    pub fn undo(&mut self, doc: &mut Document) -> bool {
        self.revision += 1;
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(doc, prev));
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, doc: &mut Document) -> bool {
        self.revision += 1;
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(doc, next));
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        self.revision += 1;
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LayerKind, ShapeKind, ShapeLayer};
    use egui::{pos2, Color32};

    fn add_shape(d: &mut Document) {
        d.add(LayerKind::Shape(ShapeLayer {
            kind: ShapeKind::Rectangle,
            a: pos2(0.0, 0.0),
            b: pos2(5.0, 5.0),
            color: Color32::RED,
            width: 2.0,
        }));
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut h = History::default();
        let mut d = Document::default();
        h.checkpoint(&d);
        add_shape(&mut d);
        h.checkpoint(&d);
        add_shape(&mut d);
        assert_eq!(d.layers.len(), 2);
        assert!(h.undo(&mut d));
        assert_eq!(d.layers.len(), 1);
        assert!(h.undo(&mut d));
        assert_eq!(d.layers.len(), 0);
        assert!(!h.undo(&mut d));
        assert!(h.redo(&mut d));
        assert!(h.redo(&mut d));
        assert_eq!(d.layers.len(), 2);
        assert!(!h.redo(&mut d));
    }

    #[test]
    fn new_change_clears_redo() {
        let mut h = History::default();
        let mut d = Document::default();
        h.checkpoint(&d);
        add_shape(&mut d);
        h.undo(&mut d);
        assert!(h.can_redo());
        h.checkpoint(&d);
        add_shape(&mut d);
        assert!(!h.can_redo());
    }

    #[test]
    fn duplicate_checkpoints_collapse() {
        let mut h = History::default();
        let d = Document::default();
        h.checkpoint(&d);
        h.checkpoint(&d);
        let mut d2 = d.clone();
        assert!(h.undo(&mut d2));
        assert!(!h.can_undo());
    }
}

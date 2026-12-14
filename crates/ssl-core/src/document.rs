//! The design: the media (mat/roll) and the shapes on it, bottom-most first.

use std::collections::{BTreeSet, HashMap};

use crate::media::Media;
use crate::shape::{Shape, ShapeId, new_group_id};

pub type Selection = BTreeSet<ShapeId>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub media: Media,
    /// Stacking order: index 0 is at the bottom.
    pub shapes: Vec<Shape>,
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, shape: Shape) -> ShapeId {
        let id = shape.id;
        self.shapes.push(shape);
        id
    }

    pub fn get(&self, id: ShapeId) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: ShapeId) -> Option<&mut Shape> {
        self.shapes.iter_mut().find(|s| s.id == id)
    }

    pub fn index_of(&self, id: ShapeId) -> Option<usize> {
        self.shapes.iter().position(|s| s.id == id)
    }

    pub fn remove(&mut self, ids: &Selection) {
        self.shapes.retain(|s| !ids.contains(&s.id));
    }

    /// Replace a shape in place (same stacking position).
    pub fn replace(&mut self, id: ShapeId, replacement: Shape) {
        if let Some(index) = self.index_of(id) {
            self.shapes[index] = replacement;
        }
    }

    pub fn clear_shapes(&mut self) {
        self.shapes.clear();
    }

    /// Shapes in `ids`, in stacking order (bottom first).
    pub fn shapes_in<'a>(&'a self, ids: &'a Selection) -> impl Iterator<Item = &'a Shape> + 'a {
        self.shapes.iter().filter(move |s| ids.contains(&s.id))
    }

    pub fn ids_in_order(&self, ids: &Selection) -> Vec<ShapeId> {
        self.shapes_in(ids).map(|s| s.id).collect()
    }

    /// Every shape in the outermost group `group_id`.
    pub fn group_members(&self, group_id: &str) -> Vec<ShapeId> {
        self.shapes
            .iter()
            .filter(|s| s.group_path.first().map(String::as_str) == Some(group_id))
            .map(|s| s.id)
            .collect()
    }

    /// Keep groups selected or deselected as a whole. Diffed against the
    /// previous selection, so deselecting one member (Ctrl+click) deselects
    /// its group rather than the rest of the group re-selecting it.
    pub fn expand_selection(&self, previous: &Selection, current: &Selection) -> Selection {
        let mut result = current.clone();
        for id in previous.difference(current) {
            if let Some(group) = self.get(*id).and_then(|s| s.group_path.first()) {
                for member in self.group_members(group) {
                    result.remove(&member);
                }
            }
        }
        for id in current.difference(previous) {
            if let Some(group) = self.get(*id).and_then(|s| s.group_path.first()) {
                result.extend(self.group_members(group));
            }
        }
        result.retain(|id| self.get(*id).is_some());
        result
    }

    /// Units that move as one: each selected outermost group, and each
    /// ungrouped selected shape (stacking order of their first member).
    pub fn units(&self, ids: &Selection) -> Vec<Vec<ShapeId>> {
        let mut units: Vec<Vec<ShapeId>> = Vec::new();
        let mut by_group: HashMap<&str, usize> = HashMap::new();
        for shape in self.shapes_in(ids) {
            match shape.group_path.first() {
                Some(group) => match by_group.get(group.as_str()) {
                    Some(&index) => units[index].push(shape.id),
                    None => {
                        by_group.insert(group, units.len());
                        units.push(vec![shape.id]);
                    }
                },
                None => units.push(vec![shape.id]),
            }
        }
        units
    }

    /// Detached copies of `ids` with fresh shape ids. Group ids are
    /// remapped to fresh ones (consistently across the batch), so copies
    /// form groups of their own instead of joining the originals'.
    pub fn clone_shapes(&self, ids: &Selection) -> Vec<Shape> {
        clone_shapes(self.shapes_in(ids))
    }
}

pub fn clone_shapes<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> Vec<Shape> {
    let mut fresh: HashMap<String, String> = HashMap::new();
    shapes
        .into_iter()
        .map(|shape| {
            let mut clone = shape.duplicate();
            clone.group_path = shape
                .group_path
                .iter()
                .map(|gid| {
                    fresh
                        .entry(gid.clone())
                        .or_insert_with(new_group_id)
                        .clone()
                })
                .collect();
            clone
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line_type::LineType;
    use kurbo::Rect;

    fn grouped_doc() -> (Document, ShapeId, ShapeId, ShapeId) {
        let mut doc = Document::new();
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        let a = doc.add(Shape::rect(r, LineType::Cut).with_groups(vec!["g1".into()]));
        let b = doc.add(Shape::rect(r, LineType::Cut).with_groups(vec!["g1".into(), "g2".into()]));
        let c = doc.add(Shape::rect(r, LineType::Cut));
        (doc, a, b, c)
    }

    #[test]
    fn selecting_one_member_selects_the_whole_group() {
        let (doc, a, b, _) = grouped_doc();
        let selection = doc.expand_selection(&Selection::new(), &[b].into());
        assert_eq!(selection, [a, b].into());
    }

    #[test]
    fn deselecting_one_member_deselects_the_whole_group() {
        let (doc, a, b, c) = grouped_doc();
        let selection = doc.expand_selection(&[a, b, c].into(), &[b, c].into());
        assert_eq!(selection, [c].into());
    }

    #[test]
    fn duplicate_of_a_group_is_its_own_group() {
        let (doc, a, b, _) = grouped_doc();
        let clones = doc.clone_shapes(&[a, b].into());
        assert_eq!(clones[0].group_path[0], clones[1].group_path[0]);
        assert_ne!(clones[0].group_path[0], "g1");
        assert_ne!(clones[0].id, a);
    }

    #[test]
    fn units_group_members_together() {
        let (doc, a, b, c) = grouped_doc();
        assert_eq!(doc.units(&[a, b, c].into()), vec![vec![a, b], vec![c]]);
    }
}

//! The node tree a React reconciler builds, one [`Op`] at a time. Node 0 is
//! the root container (the window); every other node is created, then
//! appended or inserted under a parent.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What a node is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A box: background, corners, padding, children.
    #[default]
    View,
    /// A run of text.
    Text,
}

/// Main axis of a view's children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    /// Left to right.
    Row,
    /// Top to bottom.
    Column,
}

/// Cross-axis alignment of a view's children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Align {
    /// Start.
    Start,
    /// Centre.
    Center,
    /// End.
    End,
    /// Stretch.
    Stretch,
}

/// Main-axis distribution of a view's children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Justify {
    /// Start.
    Start,
    /// Centre.
    Center,
    /// End.
    End,
    /// Space between.
    SpaceBetween,
}

/// The spike's style subset: flexbox sizing and spacing, colours, corner
/// radius and font size.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Style {
    /// Fixed width.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Fixed height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    /// Main axis (a column when unset).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    /// Padding on every side.
    pub padding: f32,
    /// Gap between children.
    pub gap: f32,
    /// Flex grow.
    pub grow: f32,
    /// Corner radius.
    pub radius: f32,
    /// Background as `#rrggbb` or `#rrggbbaa`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// Text colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Font size in logical pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    /// Cross-axis alignment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    /// Main-axis distribution.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub justify: Option<Justify>,
}

/// One change to the tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Op {
    /// A new node, not yet attached.
    Create {
        /// Its id (not 0).
        id: u32,
        /// What it is.
        kind: Kind,
        /// Its style.
        #[serde(default)]
        style: Style,
        /// A text node's text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// New text for a text node.
    Text {
        /// The node.
        id: u32,
        /// The text.
        text: String,
    },
    /// A new style.
    Style {
        /// The node.
        id: u32,
        /// The style.
        style: Style,
    },
    /// `child` becomes `parent`'s last child.
    Append {
        /// The parent (0 for the root).
        parent: u32,
        /// The child.
        child: u32,
    },
    /// `child` goes in before `before`.
    Insert {
        /// The parent.
        parent: u32,
        /// The child.
        child: u32,
        /// The sibling it goes before.
        before: u32,
    },
    /// `child` leaves `parent` (and the tree, with its children).
    Remove {
        /// The parent.
        parent: u32,
        /// The child.
        child: u32,
    },
}

/// One node.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    /// What it is.
    pub kind: Kind,
    /// Its style.
    pub style: Style,
    /// A text node's text.
    pub text: String,
    /// Its children, in order.
    pub children: Vec<u32>,
}

/// The nodes by id; node 0 is the root.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    nodes: HashMap<u32, Node>,
}

impl Default for Tree {
    fn default() -> Self {
        let mut nodes = HashMap::new();
        nodes.insert(0, Node::default());
        Tree { nodes }
    }
}

impl Tree {
    /// A node.
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// How many nodes, the root included.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Only the root.
    pub fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    /// Applies a JSON array of ops.
    pub fn apply_json(&mut self, json: &str) -> Result<(), String> {
        let ops: Vec<Op> = serde_json::from_str(json).map_err(|e| e.to_string())?;
        ops.into_iter().try_for_each(|op| self.apply(op))
    }

    /// Applies one op.
    pub fn apply(&mut self, op: Op) -> Result<(), String> {
        match op {
            Op::Create {
                id,
                kind,
                style,
                text,
            } => {
                if id == 0 {
                    return Err("node 0 is the root".into());
                }
                self.nodes.insert(
                    id,
                    Node {
                        kind,
                        style,
                        text: text.unwrap_or_default(),
                        children: Vec::new(),
                    },
                );
            }
            Op::Text { id, text } => self.get(id)?.text = text,
            Op::Style { id, style } => self.get(id)?.style = style,
            Op::Append { parent, child } => {
                self.detach(child);
                self.get(parent)?.children.push(child);
            }
            Op::Insert {
                parent,
                child,
                before,
            } => {
                self.detach(child);
                let kids = &mut self.get(parent)?.children;
                let at = kids.iter().position(|k| *k == before).unwrap_or(kids.len());
                kids.insert(at, child);
            }
            Op::Remove { parent, child } => {
                self.get(parent)?.children.retain(|k| *k != child);
                self.drop_subtree(child);
            }
        }
        Ok(())
    }

    fn get(&mut self, id: u32) -> Result<&mut Node, String> {
        self.nodes
            .get_mut(&id)
            .ok_or_else(|| format!("no node {id}"))
    }

    fn detach(&mut self, child: u32) {
        for n in self.nodes.values_mut() {
            n.children.retain(|k| *k != child);
        }
    }

    fn drop_subtree(&mut self, id: u32) {
        if let Some(n) = self.nodes.remove(&id) {
            for k in n.children {
                self.drop_subtree(k);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_build_reorder_and_remove() {
        let mut t = Tree::default();
        t.apply_json(
            r#"[
            {"op":"create","id":1,"kind":"view","style":{"padding":4}},
            {"op":"create","id":2,"kind":"text","text":"a"},
            {"op":"create","id":3,"kind":"text","text":"b"},
            {"op":"append","parent":0,"child":1},
            {"op":"append","parent":1,"child":2},
            {"op":"insert","parent":1,"child":3,"before":2},
            {"op":"text","id":2,"text":"c"}
        ]"#,
        )
        .unwrap();
        assert_eq!(t.node(1).unwrap().children, [3, 2]);
        assert_eq!(t.node(2).unwrap().text, "c");
        assert_eq!(t.node(1).unwrap().style.padding, 4.0);
        t.apply(Op::Remove {
            parent: 0,
            child: 1,
        })
        .unwrap();
        assert!(t.is_empty());
        assert!(t
            .apply(Op::Text {
                id: 9,
                text: "x".into()
            })
            .is_err());
    }
}

//! Accessibility projection using `accesskit`: turns a laid-out [`Tree`] into
//! an [`accesskit::TreeUpdate`] (roles, labels, values, numeric ranges, bounds,
//! focus) and translates incoming [`accesskit::ActionRequest`]s into
//! [`UiEvent`]s for `@fantasycorp/superb`.

use crate::ui::layout::Laid;
use crate::ui::screen::{Screen, UiEvent};
use crate::ui::tree::{Kind, Props, Tree};
use accesskit::{
    Action, ActionData, ActionRequest, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate,
};

/// Maps a node id (`0` for root) to an [`accesskit::NodeId`].
pub fn node_id(id: u32) -> NodeId {
    NodeId(u64::from(id) + 1)
}

/// Inverse of [`node_id`].
pub fn tree_id(id: NodeId) -> Option<u32> {
    id.0.checked_sub(1).and_then(|v| u32::try_from(v).ok())
}

fn role_of(id: u32, kind: Kind, props: &Props) -> Role {
    if id == 0 {
        return Role::Window;
    }
    if let Some(r) = props.role.as_deref() {
        return match r {
            "button" => Role::Button,
            "textbox" | "textinput" => Role::TextInput,
            "slider" => Role::Slider,
            "meter" => Role::Meter,
            "checkbox" | "switch" => Role::CheckBox,
            "heading" => Role::Heading,
            "region" | "group" => Role::Group,
            "scroll" | "scrollview" => Role::ScrollView,
            "image" => Role::Image,
            _ => Role::GenericContainer,
        };
    }
    match kind {
        Kind::View => {
            if props.focusable {
                Role::Button
            } else {
                Role::GenericContainer
            }
        }
        Kind::Text => Role::Label,
        Kind::Image | Kind::Path => Role::Image,
        Kind::Scroll => Role::ScrollView,
        Kind::Meter => Role::Meter,
        Kind::Playhead => Role::Slider,
    }
}

/// Builds a full [`accesskit::TreeUpdate`] from the laid-out tree and focus state.
pub fn tree_update(tree: &Tree, laid: &Laid, focus: Option<u32>, window_title: &str) -> TreeUpdate {
    let mut nodes: Vec<(NodeId, Node)> = Vec::new();
    collect(tree, laid, 0, window_title, &mut nodes);
    let root = node_id(0);
    let focus_id = focus
        .filter(|id| tree.node(*id).is_some())
        .map_or(root, node_id);
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(root)),
        tree_id: TreeId::ROOT,
        focus: focus_id,
    }
}

fn collect(tree: &Tree, laid: &Laid, id: u32, window_title: &str, out: &mut Vec<(NodeId, Node)>) {
    let Some(n) = tree.node(id) else {
        return;
    };
    let role = role_of(id, n.kind, &n.props);
    let mut ak = Node::new(role);

    if let Some(b) = laid.get(id) {
        ak.set_bounds(Rect {
            x0: f64::from(b.x),
            y0: f64::from(b.y),
            x1: f64::from(b.x + b.w),
            y1: f64::from(b.y + b.h),
        });
    }

    if id == 0 && !window_title.is_empty() {
        ak.set_label(window_title.to_string());
    } else if let Some(lbl) = &n.props.accessibility_label {
        ak.set_label(lbl.clone());
    } else if n.kind == Kind::Text {
        let text = tree.text_of(id);
        if !text.is_empty() {
            ak.set_label(text);
        }
    }

    if let Some(val) = &n.props.accessibility_value {
        ak.set_value(val.clone());
    }
    if let Some(v) = n.props.accessibility_now {
        ak.set_numeric_value(v);
    }
    if let Some(v) = n.props.accessibility_min {
        ak.set_min_numeric_value(v);
    }
    if let Some(v) = n.props.accessibility_max {
        ak.set_max_numeric_value(v);
    }
    if n.props.disabled {
        ak.set_disabled();
    }

    if n.props.focusable && !n.props.disabled {
        ak.add_action(Action::Focus);
        if matches!(role, Role::Button | Role::CheckBox) {
            ak.add_action(Action::Click);
        }
        if role == Role::TextInput {
            ak.add_action(Action::SetValue);
            ak.add_action(Action::SetTextSelection);
        }
    }

    let kids: Vec<NodeId> = n
        .children
        .iter()
        .filter(|c| tree.node(**c).is_some())
        .map(|c| node_id(*c))
        .collect();
    if !kids.is_empty() {
        ak.set_children(kids);
    }

    out.push((node_id(id), ak));
    for &c in &n.children {
        collect(tree, laid, c, window_title, out);
    }
}

/// Translates an incoming [`accesskit::ActionRequest`] into [`UiEvent`]s on `screen`.
pub fn handle_action(screen: &mut Screen, req: &ActionRequest) -> Vec<UiEvent> {
    let Some(id) = tree_id(req.target_node) else {
        return Vec::new();
    };
    if screen.tree.node(id).is_none() {
        return Vec::new();
    }
    match req.action {
        Action::Focus => screen.set_focus(Some(id)),
        Action::Click => {
            let center = screen
                .laid()
                .get(id)
                .map(|b| (b.x + b.w * 0.5, b.y + b.h * 0.5));
            let Some((cx, cy)) = center else {
                return Vec::new();
            };
            let mut evs = screen.pointer_move(cx, cy);
            evs.extend(screen.pointer_down(0));
            evs.extend(screen.pointer_up(0));
            evs
        }
        Action::SetValue => {
            let text = match req.data.as_ref() {
                Some(ActionData::Value(v)) => v.to_string(),
                Some(ActionData::NumericValue(n)) => n.to_string(),
                _ => return Vec::new(),
            };
            let mut evs = screen.set_focus(Some(id));
            evs.extend(screen.set_value(id, &text));
            evs
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn projects_roles_labels_bounds_and_handles_actions() {
        let mut s = Screen::default();
        s.resize(400.0, 200.0, 2.0);
        let ops = json!([
            {"op": "create", "id": 1, "kind": "view", "style": {"width": 120, "height": 32},
             "props": {"focusable": true, "role": "button", "accessibilityLabel": "Play"}},
            {"op": "append", "parent": 0, "child": 1},
            {"op": "create", "id": 2, "kind": "view", "style": {"width": 200, "height": 28},
             "props": {"focusable": true, "role": "textbox", "accessibilityLabel": "Track Name", "accessibilityValue": "Bass"}},
            {"op": "append", "parent": 0, "child": 2}
        ]);
        s.commit(&ops.to_string()).unwrap();

        let update = s.a11y_tree("Superb");
        assert_eq!(update.focus, node_id(0));
        let root = update
            .nodes
            .iter()
            .find(|(id, _)| *id == node_id(0))
            .unwrap();
        assert_eq!(root.1.role(), Role::Window);
        assert_eq!(root.1.label(), Some("Superb"));

        let btn = update
            .nodes
            .iter()
            .find(|(id, _)| *id == node_id(1))
            .unwrap();
        assert_eq!(btn.1.role(), Role::Button);
        assert_eq!(btn.1.label(), Some("Play"));
        assert!(btn.1.supports_action(Action::Click));
        assert!(btn.1.bounds().is_some());

        let input = update
            .nodes
            .iter()
            .find(|(id, _)| *id == node_id(2))
            .unwrap();
        assert_eq!(input.1.role(), Role::TextInput);
        assert_eq!(input.1.value(), Some("Bass"));
        assert!(input.1.supports_action(Action::SetValue));

        let focus_evs = s.a11y_action(&ActionRequest {
            action: Action::Focus,
            target_tree: TreeId::ROOT,
            target_node: node_id(2),
            data: None,
        });
        assert!(focus_evs.iter().any(|e| e.kind == "focus"));
        assert_eq!(s.focus(), Some(2));
        assert_eq!(s.a11y_tree("Superb").focus, node_id(2));

        let val_evs = s.a11y_action(&ActionRequest {
            action: Action::SetValue,
            target_tree: TreeId::ROOT,
            target_node: node_id(2),
            data: Some(ActionData::Value("Synth".into())),
        });
        let sv = val_evs.iter().find(|e| e.kind == "setvalue").unwrap();
        assert_eq!(sv.text.as_deref(), Some("Synth"));

        let click_evs = s.a11y_action(&ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: node_id(1),
            data: None,
        });
        assert!(click_evs.iter().any(|e| e.kind == "pointerdown"));
        assert!(click_evs.iter().any(|e| e.kind == "pointerup"));
    }
}

//! Local projection over an unmodified patch base. A layout selects keyed
//! controls from the host tree. It cannot create a second set of actions.
use super::resources;
use kui_document::{Kind, Node};
use serde_json::{Value, json};

fn find<'a>(n: &'a Node, key: &str) -> Option<&'a Node> {
    if n.props.get("key").and_then(Value::as_str) == Some(key) {
        return Some(n);
    }
    n.groups.values().flatten().find_map(|c| find(c, key))
}
fn fill(n: &mut Node, base: &Node) -> bool {
    if !n.events.is_empty() {
        return false;
    }
    if let Some(key) = n.props.get("local_slot").and_then(Value::as_str) {
        let Some(control) = find(base, key) else {
            return false;
        };
        *n = control.clone();
        return true;
    }
    n.groups.values_mut().flatten().all(|c| fill(c, base))
}

// An alternative must retain every binding exactly once. The signed package
// may wrap an existing control but can never provide the handler itself.
fn action_ids(node: &Node) -> Vec<u32> {
    let mut ids: Vec<_> = node.events.values().map(|event| event.id).collect();
    for child in node.groups.values().flatten() {
        ids.extend(action_ids(child))
    }
    ids.sort_unstable();
    ids
}

fn insert_content(node: &mut Node, content: &Node) -> usize {
    if matches!(&node.kind,Kind::Component(name) if name=="content") {
        *node = content.clone();
        return 1;
    }
    node.groups
        .values_mut()
        .flatten()
        .map(|n| insert_content(n, content))
        .sum()
}

pub(super) fn project(n: &mut Node, choice: Option<&str>, assets: &resources::Client) {
    if let Some(name) = n
        .props
        .remove("resource_component")
        .and_then(|v| v.as_str().map(str::to_owned))
        && let Some(layout) = assets.layouts.get(&name)
    {
        let mut expanded = layout.clone();
        let slots = insert_content(&mut expanded, n);
        if slots == 1 || (slots == 0 && action_ids(n).is_empty()) {
            *n = expanded;
            return;
        }
    }
    if n.props.remove("resource_status") == Some(Value::Bool(true)) && n.kind == Kind::Text {
        n.props
            .insert("value".into(), Value::String(assets.summary()));
    }
    if let Some(view) = n.props.remove("local_views")
        && let Some(key) = choice
        && let Some(alt) = view.get(key)
        && let Ok(mut layout) = serde_json::from_value::<Node>(alt.clone())
        && fill(&mut layout, n)
        && action_ids(&layout) == action_ids(n)
    {
        *n = layout;
    }
    if n.props.get("local_selector") == Some(&Value::Bool(true))
        && let Some(key) = choice
    {
        n.props.insert("value".into(), json!(key));
    }
    if let Some(styles) = n.props.remove("local_titles")
        && let Some(key) = choice
        && let Some(list) = styles.get(key)
    {
        n.props.insert("font_title".into(), list.clone());
    }
    if let Some(name) = n.props.remove("resource_font")
        && let Some(face) = name.as_str().and_then(|k| assets.fonts.get(k))
        && let Some(Value::Array(list)) = n.props.get_mut("font_data")
    {
        list.insert(0, json!(face));
    }
    for child in n.groups.values_mut().flatten() {
        project(child, choice, assets)
    }
}

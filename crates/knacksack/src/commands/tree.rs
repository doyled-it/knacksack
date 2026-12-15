//! Print the dependency tree in the selected scope.

use serde_json::json;

use crate::{
    ExitCode, Globals,
    output::sync,
    sync::graph::{Graph, Node},
};

pub(super) fn run(globals: &Globals) -> ExitCode {
    let (manifest, lock) = match super::scope::read_graph(globals, "tree") {
        Ok(input) => input,
        Err(error) => return sync::failure(globals, &error, Default::default()),
    };
    let tree = Graph::new(&manifest, &lock).tree();
    if !globals.json {
        let mut lines = Vec::new();
        for root in &tree {
            draw(root, "", None, &mut lines);
        }
        sync::lines(lines);
    }
    sync::data(globals, json!({"packages": tree}))
}

fn draw(node: &Node<'_>, indent: &str, branch: Option<bool>, lines: &mut Vec<String>) {
    let prefix = match branch {
        None => "",
        Some(true) => "`-- ",
        Some(false) => "+-- ",
    };
    let version = node.version.as_deref().unwrap_or("untagged");
    let repeated = if node.repeated { " (*)" } else { "" };
    lines.push(format!("{indent}{prefix}{} {version}{repeated}", node.name));
    let next = format!(
        "{indent}{}",
        match branch {
            None => "",
            Some(true) => "    ",
            Some(false) => "|   ",
        }
    );
    for (index, child) in node.children.iter().enumerate() {
        draw(child, &next, Some(index + 1 == node.children.len()), lines);
    }
}

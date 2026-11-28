//! A quick action's file is shaped as a project (`{"graph": {"nodes": ..., "edges": ...}}`), with each node's rule and
//! each edge's beside it (`"rule"`), so the app's config patches bring an old one up to date as they
//! would a project, and says the versions that wrote it, as copied settings do.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ApplyBaseDirectory, Home, MARKER, QuickAction, Role, RoleEdge, Rule, is_default};
use crate::config_patching::{PatchSets, Versions};
use crate::engine::{NodeId, NodesEnum};

/// A quick action's file, as JSON (see the module docs).
#[derive(Serialize, Deserialize)]
struct File {
    #[serde(rename = "ephys-rs quick action")]
    versions: Versions,
    name: String,
    #[serde(default)]
    description: String,
    graph: FileGraph,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_directory: Option<ApplyBaseDirectory>,
    #[serde(default, skip_serializing_if = "is_default")]
    home: Home,
}

/// A quick action's graph, as a project's is saved, with each node's rule and each edge's.
#[derive(Serialize, Deserialize)]
struct FileGraph {
    #[serde(default)]
    next_id: u64,
    nodes: BTreeMap<NodeId, FileNode>,
    #[serde(default)]
    edges: Vec<RoleEdge>,
}

#[derive(Serialize, Deserialize)]
struct FileNode {
    label: String,
    #[serde(default)]
    pos: [f32; 2],
    node: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    show_in_basic_override: Option<bool>,
    #[serde(default)]
    rule: Rule,
}

/// Whether `text` is a quick action's file (rather than any other text, or JSON).
pub fn is_quick_action(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|v| v.get(MARKER).is_some())
}

impl<N: NodesEnum> QuickAction<N> {
    /// Reads a quick action from its file's text, bringing it up to date with `patches`. A node of a type this
    /// program doesn't have, or settings it can't read, make it unreadable, saying why.
    pub fn parse(text: &str, patches: &PatchSets) -> Result<Self, String> {
        let mut json: Value = serde_json::from_str(text).map_err(|e| format!("Isn't a quick action: {e}"))?;
        let versions: Versions = json
            .get(MARKER)
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .ok_or_else(|| "Isn't a quick action".to_string())?;
        patches.apply_to_project(&versions, &mut json);
        let file: File = serde_json::from_value(json).map_err(|e| format!("Can't be read: {e}"))?;
        let mut roles = Vec::new();
        for (id, entry) in file.graph.nodes {
            let kind = entry.node.get("type").and_then(Value::as_str).unwrap_or("?").to_string();
            let node = serde_json::from_value::<N>(entry.node)
                .map_err(|e| format!("{} ({kind}) can't be read here: {e}", entry.label))?;
            roles.push(Role {
                id,
                label: entry.label,
                pos: entry.pos,
                node,
                show_in_basic_override: entry.show_in_basic_override,
                rule: entry.rule,
            });
        }
        Ok(QuickAction {
            name: file.name,
            description: file.description,
            roles,
            edges: file.graph.edges,
            base_directory: file.base_directory,
            home: file.home,
        })
    }

    /// The quick action's file, saying the versions of `patches`.
    pub fn to_text(&self, patches: &PatchSets) -> String {
        let nodes = self
            .roles
            .iter()
            .map(|role| {
                let entry = FileNode {
                    label: role.label.clone(),
                    pos: role.pos,
                    node: serde_json::to_value(&role.node).unwrap_or_default(),
                    show_in_basic_override: role.show_in_basic_override,
                    rule: role.rule.clone(),
                };
                (role.id, entry)
            })
            .collect();
        let next_id = self.roles.iter().map(|r| r.id.0 + 1).max().unwrap_or(1);
        let file = File {
            versions: patches.versions(),
            name: self.name.clone(),
            description: self.description.clone(),
            graph: FileGraph { next_id, nodes, edges: self.edges.clone() },
            base_directory: self.base_directory.clone(),
            home: self.home,
        };
        serde_json::to_string_pretty(&file).unwrap_or_default()
    }
}

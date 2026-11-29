//! The basic view offers quick actions to people who'd rather not build the graph node by node: ready-made changes to
//! it ("the standard LTX graph", say). A quick action is data, not code, so people can make, change and share their
//! own: a build ships some (`Components::QUICK_ACTIONS`), and people's own are files in a folder beside the app's
//! settings (see `crate::gui::quick_actions`).
//!
//! A quick action is a small graph, its nodes each a *role* with a rule (`Rule`) for how it's found in the graph
//! it's done on, and what's done in each case. The rule mirrors the quick action editor: each choice is
//! saved under the question it answers (`if_found`, `if_not_found`, `if_window_open`, `if_window_closed`), and only
//! what isn't the default is written.
//!
//! - A role's found by its node's type, and a regular expression its label matches (`Match`): one node, each node one
//!   role's at most, paired first where there's only one candidate, then left to right (see `QuickAction::find`).
//! - A role found can be enabled or disabled, and have some of its settings set as the quick action has them
//!   (`IfFound`). One not found (`IfNotFound`) is left out, created as it is in the quick action, or stops the quick
//!   action being offered.
//! - A role's window can be closed if it's open (`IfWindowOpen`), and opened if it isn't (`IfWindowClosed`: a window
//!   opened for the first time goes as its `Placement` says).
//!
//! Each of the quick action's edges, between the nodes found for its ends, is enabled or disabled if they're connected
//! already, connected if its input's free, and swapped in if its input's occupied, or not, in each case (`EdgeRule`).
//! Nothing's ever disconnected, and nodes are never removed: a quick action disables them, which keeps their settings
//! for when they're wanted again.
//!
//! A quick action can also apply a base directory mode (`ApplyBaseDirectory`).
//!
//! The basic view offers a quick action if its required roles are found and doing it would change the graph (or, for
//! one that only opens and closes windows, which are open: see `QuickAction::changes_graph`). So one that's done is no
//! longer offered until something changes.
//!
//! A quick action's file is shaped as a project, so config patches bring an old one up to date (see `file`). Where the
//! nodes it adds go on the canvas is in `nodes`, and where the windows it opens go exactly, in `exact`.

mod exact;
mod file;
mod nodes;

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::engine::{Edge, Graph, NodeId, NodesEnum, PortAddress, PortRole, SavedPort};

pub use super::layout::Layout;
use super::layout::{Pane, WindowState};
pub use exact::Spot;
pub use file::is_quick_action;
pub(crate) use nodes::clear;

/// A role's label pattern, by default: any label.
pub const ANY_LABEL: &str = ".*";

/// A quick action's file says it's one, and the versions that wrote it, under this key.
pub const MARKER: &str = "ephys-rs quick action";

/// A choice that, by default, does nothing.
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A node, or an edge, found is enabled or disabled, or left as it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnableOrDisable {
    #[default]
    DoNothing,
    Enable,
    Disable,
}

impl EnableOrDisable {
    /// Whether it's to be enabled (or disabled), if it's to be either.
    pub fn wanted(self) -> Option<bool> {
        match self {
            EnableOrDisable::DoNothing => None,
            EnableOrDisable::Enable => Some(true),
            EnableOrDisable::Disable => Some(false),
        }
    }
}

/// A node found has some of its settings (by name) set as the quick action has them, or none.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Settings {
    #[default]
    DoNothing,
    Apply(Vec<String>),
}

impl Settings {
    /// The settings applied, by name: none, doing nothing.
    pub fn applied(&self) -> &[String] {
        match self {
            Settings::DoNothing => &[],
            Settings::Apply(names) => names,
        }
    }
}

/// What's done to the node found for a role.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IfFound {
    #[serde(skip_serializing_if = "is_default")]
    pub enable_or_disable: EnableOrDisable,
    #[serde(skip_serializing_if = "is_default")]
    pub settings: Settings,
}

/// What's done when a role isn't found: nothing (the quick action is still offered, leaving the role out), the node
/// created (as the quick action has it, enabled), or the quick action not offered.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfNotFound {
    DoNothing,
    #[default]
    Create,
    DontOffer,
}

impl IfNotFound {
    pub const ALL: [IfNotFound; 3] = [IfNotFound::DoNothing, IfNotFound::Create, IfNotFound::DontOffer];

    /// The choice, as the editor offers it.
    pub fn choice(self) -> &'static str {
        match self {
            IfNotFound::DoNothing => "Do nothing",
            IfNotFound::Create => "Create the node and apply all settings",
            IfNotFound::DontOffer => "Don't offer the quick action",
        }
    }
}

/// How a role's found: of the nodes of its type, those whose labels match this regular expression (`^Band-pass`,
/// say), or, without one, any (`ANY_LABEL`). One that's empty, or can't be read, matches nothing.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Match {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// What's done with the window of the node found (or created), if it's open.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfWindowOpen {
    #[default]
    DoNothing,
    Close,
}

/// What's done with the window of the node found (or created), if it isn't open: opened, placed (the first time it's
/// opened) as `Placement` says, or left closed.
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfWindowClosed {
    #[default]
    DoNothing,
    Open(Placement),
}

/// A role's rule: how it's found, and what's done in each case (see the module docs). The file says only what isn't
/// the default.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    #[serde(rename = "match", skip_serializing_if = "is_default")]
    pub matching: Match,
    #[serde(skip_serializing_if = "is_default")]
    pub if_found: IfFound,
    #[serde(skip_serializing_if = "is_default")]
    pub if_not_found: IfNotFound,
    #[serde(skip_serializing_if = "is_default")]
    pub if_window_open: IfWindowOpen,
    #[serde(skip_serializing_if = "is_default")]
    pub if_window_closed: IfWindowClosed,
}

impl Rule {
    /// The rule of a role made from node `id` of `graph`: created if not found, and its window, if it's open in
    /// `layout`, opened if not (where it is, if it's docked; otherwise in the default location). If found, nothing's
    /// done to it, unless it's disabled in the graph: then it's disabled, and its window, if it's closed, closed.
    pub fn of<N: NodesEnum>(graph: &Graph<N>, layout: &Layout, id: NodeId) -> Rule {
        let open = layout.open_windows().contains(&id);
        let disabled = graph.get(id).is_some_and(|entry| entry.disabled);
        let if_window_closed = match layout.spot(Pane::Node(id)) {
            Some(spot) => IfWindowClosed::Open(Placement::Exact(Exact::of(spot))),
            None if open => IfWindowClosed::Open(Placement::Default),
            None => IfWindowClosed::DoNothing,
        };
        let enable_or_disable = if disabled { EnableOrDisable::Disable } else { EnableOrDisable::DoNothing };
        let if_window_open = if disabled && !open { IfWindowOpen::Close } else { IfWindowOpen::DoNothing };
        Rule {
            if_found: IfFound { enable_or_disable, ..IfFound::default() },
            if_window_open,
            if_window_closed,
            ..Rule::default()
        }
    }
}

/// A role: one of the quick action's nodes, with its rule.
#[derive(Clone, PartialEq, Debug)]
pub struct Role<N> {
    /// The role's id among the quick action's nodes, which its edges and windows name it by.
    pub id: NodeId,
    pub label: String,
    /// Where the role's node is in the quick action, which places it, when added, beside the nodes it's connected to.
    pub pos: [f32; 2],
    pub node: N,
    /// When added, whether the node's listed in the basic view, if the quick action says.
    pub show_in_basic_override: Option<bool>,
    pub rule: Rule,
}

impl<N: NodesEnum> Role<N> {
    /// The role's node's settings, as saved.
    pub fn settings(&self) -> Value {
        settings_of(&self.node)
    }
}

fn settings_of<N: NodesEnum>(node: &N) -> Value {
    serde_json::to_value(node).ok().and_then(|mut v| v.get_mut("settings").map(Value::take)).unwrap_or_default()
}

/// An edge that takes the end that takes just the one edge (a data stream's input, or the reading end of a value),
/// free, is connected, or not.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfFree {
    DoNothing,
    #[default]
    Connect,
}

/// An edge whose end that takes just the one edge is occupied (connected to something else) is swapped in for that,
/// or not.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfOccupied {
    #[default]
    DoNothing,
    Swap,
}

/// What a quick action does to an edge between the nodes found for its ends, in each case: if they're connected
/// already, enabled or disabled; else, if the end that takes just the one edge is free, connected; else (that end
/// occupied), swapped in. A quick action never disconnects an edge, and an edge it connects is enabled.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgeRule {
    #[serde(skip_serializing_if = "is_default")]
    pub if_connected: EnableOrDisable,
    #[serde(skip_serializing_if = "is_default")]
    pub if_free: IfFree,
    #[serde(skip_serializing_if = "is_default")]
    pub if_occupied: IfOccupied,
}

impl EdgeRule {
    /// The rule for an edge that's only there to show what surrounds the rest: nothing's done to it.
    pub const NOTHING: EdgeRule = EdgeRule {
        if_connected: EnableOrDisable::DoNothing,
        if_free: IfFree::DoNothing,
        if_occupied: IfOccupied::DoNothing,
    };

    pub fn does_nothing(self) -> bool {
        self == Self::NOTHING
    }
}

/// One of the quick action's edges, between roles, by port id, with what's done to it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct RoleEdge {
    pub from: SavedPort,
    pub to: SavedPort,
    #[serde(default, skip_serializing_if = "is_default")]
    pub rule: EdgeRule,
}

/// A tab goes at the front of its group, or the back.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    Front,
    Back,
}

/// A group of tabs chosen by its shape, as laid out: the largest, the widest or the tallest.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Largest,
    Widest,
    Tallest,
}

/// A window placed in a group chosen by its shape, as a tab at the front or the back.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ByShape {
    pub shape: Shape,
    pub at: Position,
}

/// A window placed exactly: where a window was when the quick action was made, as its group's rectangle (fractions of
/// the docked panes' area: see `Layout::spot`), as a tab at the front or the back.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Exact {
    pub rect: [f32; 4],
    pub at: Position,
}

impl Exact {
    pub fn of(spot: Spot) -> Self {
        Exact { rect: spot.rect, at: if spot.front { Position::Front } else { Position::Back } }
    }

    pub fn spot(self) -> Spot {
        Spot { rect: self.rect, front: self.at == Position::Front }
    }
}

/// A window that's been open before opens where it was. Opened for the first time, it goes here: exactly where a
/// window was (see `Layout::place_exactly`); where the app puts a new window (see `Layout::place`); or as a tab in a
/// group chosen by its shape (`Layout::largest_group`, say). Windows are placed in that order, in passes (see `run`).
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// Where the app puts a new window (the editor's "Use default location").
    #[default]
    #[serde(rename = "default_location")]
    Default,
    /// The editor's "Specific location".
    #[serde(rename = "specific_location")]
    Exact(Exact),
    ByGroupShape(ByShape),
}

/// A quick action (see the module docs).
#[derive(Clone, PartialEq, Debug)]
pub struct QuickAction<N> {
    pub name: String,
    pub description: String,
    /// The roles, in the order they're found and added.
    pub roles: Vec<Role<N>>,
    pub edges: Vec<RoleEdge>,
    /// The base directory mode applied, if any (see `crate::base_directory`).
    pub base_directory: Option<ApplyBaseDirectory>,
    /// What's done with the home pane.
    pub home: Home,
}

/// What a quick action does with the home pane, as with a node's window: closed if it's open, or opened if it isn't.
/// Home always has its place in the layout (closing it hides it there), so opened, it's where it was.
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Home {
    #[serde(skip_serializing_if = "is_default")]
    pub if_window_open: IfWindowOpen,
    #[serde(skip_serializing_if = "is_default")]
    pub if_window_closed: IfHomeClosed,
}

/// The home pane, if it isn't open, is opened (where it was), or not.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfHomeClosed {
    #[default]
    DoNothing,
    Open,
}

/// A quick action works from this.
pub struct QuickState<'a, N: NodesEnum> {
    pub graph: &'a Graph<N>,
    /// The panes, and where they are.
    pub layout: &'a Layout,
}

/// Doing a quick action gives this.
pub struct QuickChange<N: NodesEnum> {
    pub graph: Graph<N>,
    /// The panes, where they're to be.
    pub layout: Layout,
    /// The log says what the action did, in a line: "added Spike Detector, Spike Viewer; connected 3", say.
    pub summary: String,
    /// The base directory mode to apply, if any (see `crate::base_directory`).
    pub base_directory: Option<ApplyBaseDirectory>,
}

/// A quick action can apply a base directory mode (see `crate::base_directory`): a base directory type, by its name,
/// used with what it has (its directory, say), which the quick action leaves alone.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct ApplyBaseDirectory {
    pub mode: String,
}

impl<N: NodesEnum> QuickAction<N> {
    /// A quick action made from some of a graph's nodes (`ids`, or all of them, if none): each a role, created if not
    /// found, with nothing done to what's found; the edges between them, connected if free; and the windows of theirs
    /// that are open, opened: those docked exactly where they are (see `Layout::spot`), and those floating where the
    /// app puts a new window.
    pub fn from_graph(name: &str, graph: &Graph<N>, layout: &Layout, ids: &[NodeId]) -> Self {
        let chosen: Vec<NodeId> = if ids.is_empty() { graph.ids().collect() } else { ids.to_vec() };
        let roles: Vec<Role<N>> = chosen
            .iter()
            .filter_map(|id| {
                let entry = graph.get(*id)?;
                Some(Role {
                    id: *id,
                    label: entry.label.clone(),
                    pos: entry.pos,
                    node: entry.node.clone(),
                    show_in_basic_override: entry.show_in_basic_override,
                    rule: Rule::of(graph, layout, *id),
                })
            })
            .collect();
        let edges = graph
            .edges()
            .iter()
            .filter(|e| chosen.contains(&e.from.node) && chosen.contains(&e.to.node))
            .filter_map(|e| graph.saved_edge(e))
            .map(|e| RoleEdge { from: e.from, to: e.to, rule: EdgeRule::default() })
            .collect();
        QuickAction {
            name: name.to_string(),
            description: String::new(),
            roles,
            edges,
            base_directory: None,
            home: Home::default(),
        }
    }

    /// The quick action's roles as a graph, each node with the id of its role (so the quick action's edges and windows
    /// name them), and the mode of each of the graph's edges. The quick action editor shows and
    /// changes it on a canvas (see `crate::gui::quick_actions`), and puts it back with `set_graph`.
    pub fn graph(&self) -> (Graph<N>, Vec<(Edge, EdgeRule)>) {
        let nodes: serde_json::Map<String, Value> = self
            .roles
            .iter()
            .map(|role| {
                let entry = serde_json::json!({
                    "label": role.label,
                    "pos": role.pos,
                    "node": serde_json::to_value(&role.node).unwrap_or_default(),
                    "show_in_basic_override": role.show_in_basic_override,
                    // A node created is always enabled.
                    "disabled": false,
                });
                (role.id.0.to_string(), entry)
            })
            .collect();
        let saved: Vec<Value> =
            (self.edges.iter()).map(|e| serde_json::json!({ "from": e.from, "to": e.to })).collect();
        let next_id = self.roles.iter().map(|r| r.id.0 + 1).max().unwrap_or(1);
        let file = serde_json::json!({ "next_id": next_id, "nodes": nodes, "edges": saved });
        let graph: Graph<N> = serde_json::from_value(file).unwrap_or_default();
        let modes = (self.edges.iter())
            .filter_map(|e| {
                let saved = crate::engine::SavedEdge { from: e.from.clone(), to: e.to.clone() };
                Some((graph.edge_of(&saved)?, e.rule))
            })
            .collect();
        (graph, modes)
    }

    /// The quick action with the nodes and edges `graph` has (see `graph`): each node a role, with its rule from
    /// `rules` (or, without one, the default), and each edge with its rule from `rules_of_edges` (or the default).
    pub fn set_graph(&mut self, graph: &Graph<N>, rules: &BTreeMap<NodeId, Rule>, rules_of_edges: &[(Edge, EdgeRule)]) {
        self.roles = graph
            .iter()
            .map(|(id, entry)| Role {
                id,
                label: entry.label.clone(),
                pos: entry.pos,
                node: entry.node.clone(),
                show_in_basic_override: entry.show_in_basic_override,
                rule: rules.get(&id).cloned().unwrap_or_default(),
            })
            .collect();
        self.edges = (graph.edges().iter())
            .filter_map(|edge| {
                let saved = graph.saved_edge(edge)?;
                let rule =
                    (rules_of_edges.iter()).find(|(e, _)| e == edge).map_or(EdgeRule::default(), |(_, rule)| *rule);
                Some(RoleEdge { from: saved.from, to: saved.to, rule })
            })
            .collect();
    }

    /// The role with id `id`.
    pub fn role(&self, id: NodeId) -> Option<&Role<N>> {
        self.roles.iter().find(|r| r.id == id)
    }

    /// The nodes in `graph` that `role` could be found as (see `Rule`): those of its type whose labels match its
    /// label pattern, left-most first.
    fn candidates(&self, role: &Role<N>, graph: &Graph<N>) -> Vec<NodeId> {
        let kind = role.node.node_type();
        let pattern = match role.rule.matching.label.as_deref() {
            Some("") => return Vec::new(),
            Some(pattern) => match regex::Regex::new(pattern) {
                Ok(pattern) => Some(pattern),
                Err(_) => return Vec::new(),
            },
            None => None,
        };
        let mut fits: Vec<(NodeId, [f32; 2])> = graph
            .iter()
            .filter(|(_, e)| e.node.node_type() == kind)
            .filter(|(_, e)| pattern.as_ref().is_none_or(|p| p.is_match(&e.label)))
            .map(|(id, e)| (id, e.pos))
            .collect();
        fits.sort_by(|(a_id, a), (b_id, b)| left_most(*a, *b).then(a_id.cmp(b_id)));
        fits.into_iter().map(|(id, _)| id).collect()
    }

    /// The node in `graph` found for each role, by the role's id (roles not found left out); or, if a
    /// required role isn't found, its label.
    ///
    /// Each role is paired with one of its candidates (see `candidates`), each node with one role at most. A role with
    /// just one candidate left is paired first, and that node struck off the others' candidates; when none has just
    /// one, the left-most role (as the quick action has them) is paired with its left-most candidate; and so on,
    /// until no role has a candidate left. So a node only one role could be is that role's, and the rest pair up left
    /// to right, as they'd be matched by eye.
    pub fn find(&self, graph: &Graph<N>) -> Result<BTreeMap<NodeId, NodeId>, String> {
        let mut roles: Vec<&Role<N>> = self.roles.iter().collect();
        roles.sort_by(|a, b| left_most(a.pos, b.pos).then(a.id.cmp(&b.id)));
        let mut open: Vec<(NodeId, Vec<NodeId>)> =
            roles.iter().map(|role| (role.id, self.candidates(role, graph))).collect();
        let mut found = BTreeMap::new();
        loop {
            open.retain(|(_, candidates)| !candidates.is_empty());
            if open.is_empty() {
                break;
            }
            let next = open.iter().position(|(_, candidates)| candidates.len() == 1).unwrap_or(0);
            let (role, candidates) = open.remove(next);
            let node = candidates[0];
            found.insert(role, node);
            for (_, candidates) in &mut open {
                candidates.retain(|n| *n != node);
            }
        }
        let required = |r: &&Role<N>| r.rule.if_not_found == IfNotFound::DontOffer && !found.contains_key(&r.id);
        match self.roles.iter().find(required) {
            Some(role) => Err(role.label.clone()),
            None => Ok(found),
        }
    }

    /// The quick action done on `state`: the graph and layout changed, and what changed; or nothing if a required role
    /// isn't found, or nothing would change (when it isn't offered).
    pub fn run(&self, state: &QuickState<N>) -> Option<QuickChange<N>> {
        let mut graph = state.graph.clone();
        let mut summary = Summary::default();
        let mut found = self.find(&graph).ok()?;
        let added = self.add_missing(&mut graph, &mut found, &mut summary);
        self.apply_node_rules(&mut graph, &found, &added, &mut summary);
        self.apply_edge_rules(&mut graph, &found, &mut summary);
        let layout = self.open_and_close_windows(state.layout, &found);

        let windows = |layout: &Layout| (layout.open_windows(), layout.is_shown(Pane::Home));
        let changed = match self.changes_graph() {
            true => graph != *state.graph,
            false => windows(&layout) != windows(state.layout),
        };
        let base_directory = self.base_directory.clone();
        changed.then(|| QuickChange { graph, layout, summary: summary.line(), base_directory })
    }

    /// Doing the quick action adds the roles missing that are created if not found with this, each placed by one in
    /// the graph already (see `place`), enabled, and found as what's added; it gives the nodes added. Next is one
    /// connected to a node in the graph (from it, preferably; then to it), so as many as can be are placed by what
    /// they're connected to; otherwise the left-most.
    fn add_missing(
        &self,
        graph: &mut Graph<N>,
        found: &mut BTreeMap<NodeId, NodeId>,
        summary: &mut Summary,
    ) -> HashSet<NodeId> {
        let mut missing: Vec<NodeId> = (self.roles.iter())
            .filter(|role| role.rule.if_not_found == IfNotFound::Create)
            .filter(|role| !found.contains_key(&role.id))
            .map(|role| role.id)
            .collect();
        let labels: HashSet<String> = graph.iter().map(|(_, e)| e.label.clone()).collect();
        let empty = labels.is_empty();
        let origin = self.origin();
        let mut added = HashSet::new();
        while !missing.is_empty() {
            let placed = |others: Vec<NodeId>| others.iter().any(|other| found.contains_key(other));
            let next = (missing.iter().position(|id| placed(self.upstream(*id))))
                .or_else(|| missing.iter().position(|id| placed(self.downstream(*id))))
                .unwrap_or(0);
            let id = missing.remove(next);
            let Some(role) = self.role(id) else { continue };
            let (pos, anchor) = self.place(role, graph, found, empty, origin);
            let node = graph.add(role.node.clone(), pos);
            clear(graph, node, anchor);
            if let Some(entry) = graph.get_mut(node) {
                // The role's label, unless a node in the graph had it already.
                if !labels.contains(&role.label) {
                    entry.label = role.label.clone();
                }
                entry.show_in_basic_override = role.show_in_basic_override;
                summary.added.push(entry.label.clone());
            }
            found.insert(id, node);
            added.insert(node);
        }
        added
    }

    /// Doing the quick action sets what each role's rule says on the node found for it with this: the settings applied,
    /// and enabled or disabled (but for those just `added`, which are enabled).
    fn apply_node_rules(
        &self,
        graph: &mut Graph<N>,
        found: &BTreeMap<NodeId, NodeId>,
        added: &HashSet<NodeId>,
        summary: &mut Summary,
    ) {
        for role in &self.roles {
            let Some(entry) = found.get(&role.id).and_then(|id| graph.get_mut(*id)) else { continue };
            let applied = role.rule.if_found.settings.applied();
            if !applied.is_empty()
                && let Some(node) = with_settings(&entry.node, &role.settings(), applied)
                && node != entry.node
            {
                entry.node = node;
                summary.set.push(entry.label.clone());
            }
            if let Some(enabled) = role.rule.if_found.enable_or_disable.wanted()
                && !added.contains(&found[&role.id])
                && entry.disabled == enabled
            {
                entry.disabled = !enabled;
                let list = if enabled { &mut summary.enabled } else { &mut summary.disabled };
                list.push(entry.label.clone());
            }
        }
    }

    /// Doing the quick action does what each edge's rule says, between the nodes found for its ends, with this: if
    /// they're connected that way already, enabling or disabling the edge; otherwise connecting them, if the end that
    /// takes just one edge is free, or swapping the edge in, if it isn't.
    fn apply_edge_rules(&self, graph: &mut Graph<N>, found: &BTreeMap<NodeId, NodeId>, summary: &mut Summary) {
        for edge in self.edges.iter().filter(|e| !e.rule.does_nothing()) {
            let (Some(&from), Some(&to)) = (found.get(&edge.from.node), found.get(&edge.to.node)) else { continue };
            let (Some(from), Some(to)) = (address(graph, from, &edge.from), address(graph, to, &edge.to)) else {
                continue;
            };
            let existing = Edge { from, to };
            if graph.edges().contains(&existing) {
                if let Some(enabled) = edge.rule.if_connected.wanted()
                    && graph.is_edge_disabled(&existing) == enabled
                {
                    graph.set_edge_disabled(existing, !enabled);
                    let count = if enabled { &mut summary.edges_enabled } else { &mut summary.edges_disabled };
                    *count += 1;
                }
                continue;
            }
            let single = if to.role == PortRole::DataStreamIn { to } else { from };
            let free = !graph.edges().iter().any(|e| e.from == single || e.to == single);
            let wanted =
                if free { edge.rule.if_free == IfFree::Connect } else { edge.rule.if_occupied == IfOccupied::Swap };
            if wanted && graph.connect(from, to).is_ok() {
                summary.connected += 1;
            }
        }
    }

    /// Doing the quick action gives `layout` with the windows of the nodes found closed or opened, as their rules say,
    /// with this. Each window's rule goes by whether it was open before, so a window that's both closed if open and
    /// opened if not is toggled, not closed and opened again.
    ///
    /// Windows are opened in three passes: those placed where they were (cutting the layout to fit: see
    /// `Layout::place_exactly`), then those in the default location (with those that couldn't be placed where they
    /// were), then those by group shape; each pass in the order the roles are in the quick action, left to right (and
    /// of two as far left, top to bottom).
    fn open_and_close_windows(&self, layout: &Layout, found: &BTreeMap<NodeId, NodeId>) -> Layout {
        let open_before = layout.open_windows();
        let mut layout = layout.clone();
        // Home first, as it was before the quick action: closed (hidden, keeping its place), or opened where it was
        // (or, if it's not in the layout at all, where the app puts a new pane).
        let home_open = layout.is_shown(Pane::Home);
        match (self.home.if_window_open, self.home.if_window_closed) {
            (IfWindowOpen::Close, _) if home_open => layout.hide(Pane::Home),
            (_, IfHomeClosed::Open) if !home_open => {
                if layout.tile(Pane::Home).is_none() {
                    layout.place(Pane::Home, None);
                }
                layout.show(Pane::Home);
            }
            _ => {}
        }
        let mut roles: Vec<&Role<N>> = self.roles.iter().collect();
        roles.sort_by(|a, b| left_most(a.pos, b.pos));
        let mut to_open = Vec::new();
        for role in roles {
            let Some(&id) = found.get(&role.id) else { continue };
            let open = open_before.contains(&id);
            match (role.rule.if_window_open, role.rule.if_window_closed) {
                (IfWindowOpen::Close, _) if open => layout.close(id),
                (_, IfWindowClosed::Open(placement)) if !open => to_open.push((id, placement)),
                _ => {}
            }
        }
        // Placed where they were, the first time they're opened; those that can't be go in the default location.
        let exactly: Vec<(Pane, Spot)> = (to_open.iter())
            .filter(|(id, _)| layout.window(*id) == WindowState::Closed)
            .filter_map(|(id, placement)| match placement {
                Placement::Exact(exact) => Some((Pane::Node(*id), exact.spot())),
                _ => None,
            })
            .collect();
        let unplaced = layout.place_exactly(&exactly);
        to_open.retain_mut(|(id, placement)| {
            let placed = exactly.iter().any(|(pane, _)| *pane == Pane::Node(*id));
            if unplaced.contains(&Pane::Node(*id)) {
                *placement = Placement::Default;
            }
            !placed || unplaced.contains(&Pane::Node(*id))
        });
        // The rest (and those reopening where they were), the default location before group shapes.
        to_open.sort_by_key(|(_, placement)| matches!(placement, Placement::ByGroupShape(_)));
        for (id, placement) in to_open {
            open_window(&mut layout, id, placement);
        }
        layout.close_empty();
        layout
    }

    /// Whether the quick action can change the graph: whether it adds nodes, sets settings, enables or disables nodes,
    /// or connects or disconnects edges. One that can is offered only while it would change the graph, as the windows
    /// it opens are for what it adds, and closing one shouldn't bring it back. One that can't (that only opens and
    /// closes windows, and home) is offered while it would change which are open.
    pub fn changes_graph(&self) -> bool {
        let acts = |r: &Role<N>| {
            let found = &r.rule.if_found;
            let changes = found.enable_or_disable != EnableOrDisable::DoNothing || !found.settings.applied().is_empty();
            r.rule.if_not_found == IfNotFound::Create || changes
        };
        self.edges.iter().any(|e| !e.rule.does_nothing()) || self.roles.iter().any(acts)
    }
}

/// The window of `id` (a node found for a role), opened as `placement` says, the first time; otherwise where it was.
fn open_window(layout: &mut Layout, id: NodeId, placement: Placement) {
    if layout.window(id) != WindowState::Closed {
        return layout.open(id, None);
    }
    let pane = Pane::Node(id);
    match placement {
        Placement::ByGroupShape(by) if let Some(group) = group_by_shape(layout, by.shape) => {
            layout.add_tab(group, pane);
            if by.at == Position::Front {
                layout.show(pane);
            }
        }
        _ => layout.open(id, None),
    }
}

/// The group of tabs with `shape` (the largest, the widest or the tallest), if any are showing.
fn group_by_shape(layout: &Layout, shape: Shape) -> Option<egui_tiles::TileId> {
    match shape {
        Shape::Largest => layout.largest_group(&[]),
        Shape::Widest => layout.widest_group(&[]),
        Shape::Tallest => layout.tallest_group(&[]),
    }
}

/// Which of two places on the canvas is further left (or, as far left, higher).
pub(super) fn left_most(a: [f32; 2], b: [f32; 2]) -> std::cmp::Ordering {
    a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]))
}

/// The port on `node` that `port` names by id.
fn address<N: NodesEnum>(graph: &Graph<N>, node: NodeId, port: &SavedPort) -> Option<PortAddress> {
    let ids = graph.get(node)?.node.port_ids(port.role);
    let port_idx = ids.iter().position(|id| *id == port.port)?;
    Some(PortAddress { node, role: port.role, port_idx })
}

/// `node` with the settings named in `names` as `settings` has them, or nothing if that can't be read.
fn with_settings<N: NodesEnum>(node: &N, settings: &Value, names: &[String]) -> Option<N> {
    let mut json = serde_json::to_value(node).ok()?;
    let target = json.get_mut("settings")?.as_object_mut()?;
    for name in names {
        if let Some(value) = settings.get(name) {
            target.insert(name.clone(), value.clone());
        }
    }
    serde_json::from_value(json).ok()
}

/// What a quick action did, for the log.
#[derive(Default)]
struct Summary {
    added: Vec<String>,
    set: Vec<String>,
    enabled: Vec<String>,
    disabled: Vec<String>,
    connected: usize,
    edges_enabled: usize,
    edges_disabled: usize,
}

impl Summary {
    fn line(&self) -> String {
        let mut done = Vec::new();
        let list = |what: &str, names: &[String]| format!("{what} {}", names.join(", "));
        if !self.added.is_empty() {
            done.push(list("added", &self.added));
        }
        if !self.set.is_empty() {
            done.push(list("set the settings of", &self.set));
        }
        if !self.enabled.is_empty() {
            done.push(list("enabled", &self.enabled));
        }
        if !self.disabled.is_empty() {
            done.push(list("disabled", &self.disabled));
        }
        if self.connected > 0 {
            done.push(format!("connected {}", self.connected));
        }
        if self.edges_enabled > 0 {
            done.push(format!("enabled {} connections", self.edges_enabled));
        }
        if self.edges_disabled > 0 {
            done.push(format!("disabled {} connections", self.edges_disabled));
        }
        if done.is_empty() { "opened windows".into() } else { done.join("; ") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Nodes;
    use crate::config_patching::PatchSets;

    /// A graph of a Spike Detector feeding a Spike Viewer, the viewer's window open.
    pub(super) fn detector_and_viewer() -> (Graph<Nodes>, Layout, NodeId, NodeId) {
        let mut graph = Graph::<Nodes>::default();
        let detector = graph.add(Nodes::create(crate::NodeType::SpikeDetector), [0.0, 0.0]);
        let viewer = graph.add(Nodes::create(crate::NodeType::SpikeViewer), [300.0, 0.0]);
        let port = |node, role| PortAddress { node, role, port_idx: 0 };
        graph.connect(port(detector, PortRole::DataStreamOut), port(viewer, PortRole::DataStreamIn)).unwrap();
        let mut layout = Layout::default();
        layout.open(viewer, None);
        (graph, layout, detector, viewer)
    }

    #[test]
    fn one_made_from_a_graph_builds_it_again_and_then_is_done() {
        let (graph, layout, _, viewer) = detector_and_viewer();
        let action = QuickAction::from_graph("Spikes", &graph, &layout, &[]);
        assert_eq!(action.roles.len(), 2);
        assert_eq!(action.edges.len(), 1);
        let spot = layout.spot(Pane::Node(viewer)).unwrap();
        assert_eq!(
            action.role(viewer).unwrap().rule.if_window_closed,
            IfWindowClosed::Open(Placement::Exact(Exact::of(spot))),
            "where it is"
        );
        assert!(action.run(&QuickState { graph: &graph, layout: &layout }).is_none(), "nothing to do");

        let empty = Graph::default();
        let change = action.run(&QuickState { graph: &empty, layout: &Layout::default() }).unwrap();
        assert_eq!(change.summary, "added Spike Detector, Spike Viewer; connected 1");
        assert_eq!(change.graph.edges().len(), 1);
        let new_viewer = change.graph.iter().find(|(_, e)| e.label == "Spike Viewer").unwrap().0;
        assert!(change.layout.open_windows().contains(&new_viewer));
        assert_eq!(change.layout.spot(Pane::Node(new_viewer)), Some(spot), "where it was");
        let positions: Vec<[f32; 2]> = change.graph.iter().map(|(_, e)| e.pos).collect();
        assert_eq!(positions, vec![[0.0, 0.0], [300.0, 0.0]], "where they were, into an empty graph");
    }

    #[test]
    fn a_node_disabled_in_the_graph_is_disabled_if_found_and_its_window_closed_if_it_was() {
        let (mut graph, layout, detector, viewer) = detector_and_viewer();
        for id in [detector, viewer] {
            graph.get_mut(id).unwrap().disabled = true;
        }
        let action = QuickAction::from_graph("Spikes", &graph, &layout, &[]);
        let rule = |id| action.role(id).unwrap().rule.clone();
        assert_eq!(rule(detector).if_found.enable_or_disable, EnableOrDisable::Disable);
        assert_eq!(rule(detector).if_window_open, IfWindowOpen::Close, "its window closed in the graph");
        assert_eq!(rule(viewer).if_found.enable_or_disable, EnableOrDisable::Disable);
        assert_eq!(rule(viewer).if_window_open, IfWindowOpen::DoNothing, "its window open in the graph");
        // Enabled, as it is by default, nothing's done to it if found.
        let enabled = QuickAction::from_graph("Spikes", &detector_and_viewer().0, &layout, &[]);
        assert_eq!(enabled.role(detector).unwrap().rule.if_found, IfFound::default());
    }

    #[test]
    fn windows_open_left_to_right_whatever_order_the_roles_are_in() {
        let mut graph = Graph::<Nodes>::default();
        let right = graph.add(Nodes::create(crate::NodeType::SpikeViewer), [500.0, 0.0]);
        let left = graph.add(Nodes::create(crate::NodeType::SpikeViewer), [0.0, 0.0]);
        let mut action = QuickAction::from_graph("Viewers", &graph, &Layout::default(), &[]);
        for role in &mut action.roles {
            role.rule.if_window_closed = IfWindowClosed::Open(Placement::Default);
        }
        let change = action.run(&QuickState { graph: &Graph::default(), layout: &Layout::default() }).unwrap();
        let label = |role| &action.role(role).unwrap().label;
        let window = |role| {
            let id = change.graph.iter().find(|(_, e)| e.label == *label(role)).unwrap().0;
            change.layout.spot(Pane::Node(id)).unwrap().rect
        };
        // The left one first: a column beside home; then the right one, below it.
        assert!(window(left)[1] < 0.01 && window(right)[1] > 0.5, "{:?} {:?}", window(left), window(right));
    }

    #[test]
    fn home_is_closed_or_opened_where_it_was() {
        let (graph, layout, _, viewer) = detector_and_viewer();
        let mut action = QuickAction::from_graph("Home", &graph, &layout, &[viewer]);
        action.roles[0].rule = Rule { if_not_found: IfNotFound::DoNothing, ..Rule::default() };
        action.home.if_window_open = IfWindowOpen::Close;
        let closed = action.run(&QuickState { graph: &graph, layout: &layout }).expect("offered, home being open");
        assert!(!closed.layout.is_shown(Pane::Home));
        assert!(action.run(&QuickState { graph: &graph, layout: &closed.layout }).is_none(), "closed already");
        action.home = Home { if_window_closed: IfHomeClosed::Open, ..Home::default() };
        let opened = action.run(&QuickState { graph: &graph, layout: &closed.layout }).unwrap();
        assert!(opened.layout.is_shown(Pane::Home));
        assert_eq!(opened.layout.group_of(Pane::Home), layout.group_of(Pane::Home), "where it was");
        // Kept in the file only when it does something.
        let patches = PatchSets::default();
        assert!(action.to_text(&patches).contains(r#""if_window_closed": "open""#));
        assert_eq!(QuickAction::<Nodes>::parse(&action.to_text(&patches), &patches).unwrap().home, action.home);
    }

    #[test]
    fn one_that_only_opens_windows_is_offered_while_they_are_closed() {
        let (graph, _, _, viewer) = detector_and_viewer();
        let mut action = QuickAction::from_graph("Show the spikes", &graph, &Layout::default(), &[viewer]);
        action.roles[0].rule.if_not_found = IfNotFound::DontOffer;
        action.roles[0].rule.if_window_closed = IfWindowClosed::Open(Placement::Default);
        assert!(!action.changes_graph());
        let closed = Layout::default();
        let change = action.run(&QuickState { graph: &graph, layout: &closed }).expect("offered");
        assert_eq!(change.summary, "opened windows");
        assert!(action.run(&QuickState { graph: &graph, layout: &change.layout }).is_none(), "open already");
        let without = Graph::default();
        assert!(action.run(&QuickState { graph: &without, layout: &closed }).is_none(), "no viewer to show");
    }

    #[test]
    fn as_a_graph_and_back_it_is_the_same() {
        let (graph, layout, detector, viewer) = detector_and_viewer();
        let mut action = QuickAction::from_graph("Spikes", &graph, &layout, &[]);
        action.roles[0].rule.if_not_found = IfNotFound::DontOffer;
        action.edges[0].rule = EdgeRule { if_occupied: IfOccupied::Swap, ..EdgeRule::default() };
        let (as_graph, modes) = action.graph();
        assert!(as_graph.get(detector).is_some_and(|e| e.label == "Spike Detector"), "with the roles' ids");
        assert_eq!(as_graph.edges().len(), 1);
        assert_eq!(
            modes,
            vec![(as_graph.edges()[0], EdgeRule { if_occupied: IfOccupied::Swap, ..EdgeRule::default() })]
        );
        let rules: BTreeMap<NodeId, Rule> = action.roles.iter().map(|r| (r.id, r.rule.clone())).collect();
        let mut again = action.clone();
        again.set_graph(&as_graph, &rules, &modes);
        let patches = PatchSets::default();
        assert_eq!(again.to_text(&patches), action.to_text(&patches));
        // Without the viewer, its window goes too.
        let mut fewer = as_graph.clone();
        fewer.remove(viewer);
        again.set_graph(&fewer, &rules, &modes);
        assert!(again.edges.is_empty() && again.roles.len() == 1);
    }

    #[test]
    fn edges_are_connected_if_free_or_replacing_what_is_there() {
        let (graph, layout, detector, viewer) = detector_and_viewer();
        let mut other = graph.clone();
        let second = other.add(Nodes::create(crate::NodeType::SpikeDetector), [0.0, 200.0]);
        // A quick action of the second detector feeding the viewer.
        let mut action = QuickAction::from_graph("Second", &other, &layout, &[second, viewer]);
        let edge = RoleEdge {
            from: SavedPort { node: second, role: PortRole::DataStreamOut, port: "spikes".into() },
            to: SavedPort { node: viewer, role: PortRole::DataStreamIn, port: "spikes".into() },
            rule: EdgeRule::default(),
        };
        action.edges = vec![edge.clone()];
        action.roles[0].rule.matching.label = Some(" 2$".into());
        let state = QuickState { graph: &other, layout: &layout };
        assert!(action.run(&state).is_none(), "the viewer's input isn't free");
        action.edges[0].rule = EdgeRule { if_occupied: IfOccupied::Swap, ..EdgeRule::default() };
        let replaced = action.run(&state).unwrap().graph;
        let feeding = |g: &Graph<Nodes>| g.edges().iter().find(|e| e.to.node == viewer).map(|e| e.from.node);
        assert_eq!(feeding(&replaced), Some(second));
        assert_eq!(feeding(&graph), Some(detector));
    }

    #[test]
    fn an_edge_that_does_nothing_plays_no_part() {
        let (graph, layout, _, _) = detector_and_viewer();
        let mut action = QuickAction::from_graph("Spikes", &graph, &layout, &[]);
        let empty = QuickState { graph: &Graph::default(), layout: &Layout::default() };
        action.edges[0].rule = EdgeRule::NOTHING;
        assert_eq!(action.run(&empty).unwrap().summary, "added Spike Detector, Spike Viewer", "not connected");
        // With nothing done to the nodes either, nothing's changed.
        action.roles.iter_mut().for_each(|r| r.rule.if_not_found = IfNotFound::DoNothing);
        assert!(!action.changes_graph());
    }

    #[test]
    fn of_several_that_fit_the_left_most_is_found() {
        let mut graph = Graph::<Nodes>::default();
        let right = graph.add(Nodes::create(crate::NodeType::SpikeDetector), [400.0, 0.0]);
        let left = graph.add(Nodes::create(crate::NodeType::SpikeDetector), [0.0, 300.0]);
        let mut action = QuickAction::from_graph("Spikes", &graph, &Layout::default(), &[right]);
        let found =
            |action: &QuickAction<Nodes>, graph: &Graph<Nodes>| action.find(graph).unwrap().get(&right).copied();
        assert_eq!(found(&action, &graph), Some(left));
        graph.get_mut(right).unwrap().label = "Spikes (tetrode 2)".into();
        action.roles[0].rule.matching.label = Some("tetrode \\d".into());
        assert_eq!(found(&action, &graph), Some(right), "only the one whose label matches");
        action.roles[0].rule.matching.label = Some("(".into());
        assert_eq!(found(&action, &graph), None, "a pattern that can't be read matches nothing");
        action.roles[0].rule.matching.label = Some(String::new());
        assert_eq!(found(&action, &graph), None, "nor does an empty one");
    }

    #[test]
    fn roles_with_one_candidate_are_paired_first_and_the_rest_left_to_right() {
        let mut graph = Graph::<Nodes>::default();
        let filter = || Nodes::create(crate::NodeType::BandPassFilter);
        let lfp = graph.add(filter(), [0.0, 0.0]);
        let spikes = graph.add(filter(), [300.0, 0.0]);
        let other = graph.add(filter(), [600.0, 0.0]);
        graph.get_mut(lfp).unwrap().label = "LFP".into();
        let mut action = QuickAction::from_graph("Filters", &graph, &Layout::default(), &[]);
        // In the quick action, the roles are listed the other way round from where they're placed.
        action.roles.reverse();
        for (role, x) in action.roles.iter_mut().zip([0.0, 300.0, 600.0]) {
            role.pos = [x, 0.0];
        }
        let (first, second, third) = (action.roles[0].id, action.roles[1].id, action.roles[2].id);
        let found = action.find(&graph).unwrap();
        assert_eq!((found[&first], found[&second], found[&third]), (lfp, spikes, other), "left to right");
        // The left-most role would take the LFP filter, but only the right-most role can.
        action.roles[2].rule.matching.label = Some("^LFP$".into());
        let found = action.find(&graph).unwrap();
        assert_eq!((found[&first], found[&second], found[&third]), (spikes, other, lfp));
    }

    #[test]
    fn edges_connected_already_can_be_enabled_or_disabled() {
        let (graph, layout, _, _) = detector_and_viewer();
        let mut action = QuickAction::from_graph("Spikes", &graph, &layout, &[]);
        action.edges[0].rule.if_connected = EnableOrDisable::Disable;
        let change = action.run(&QuickState { graph: &graph, layout: &layout }).unwrap();
        assert!(change.graph.is_edge_disabled(&change.graph.edges()[0]));
        assert_eq!(change.summary, "disabled 1 connections");
        assert!(action.run(&QuickState { graph: &change.graph, layout: &layout }).is_none(), "disabled already");
        action.edges[0].rule.if_connected = EnableOrDisable::Enable;
        assert!(action.run(&QuickState { graph: &change.graph, layout: &layout }).is_some());
    }

    #[test]
    fn a_window_opened_by_group_shape_goes_in_that_group() {
        let (graph, _, detector, viewer) = detector_and_viewer();
        // Home on the left, a third of the width, and the viewer's window on its right: as tall as home, but larger.
        let mut layout = Layout::default();
        layout.open(viewer, None);
        let mut action = QuickAction::from_graph("Detector", &graph, &Layout::default(), &[detector]);
        action.roles[0].rule.if_not_found = IfNotFound::DoNothing;
        assert_ne!(
            layout.largest_group(&[]),
            layout.tallest_group(&[]),
            "the tallest, of two as tall, is the narrower"
        );
        let by = |shape| ByShape { shape, at: Position::Front };
        let group = |layout: &Layout| layout.group_of(Pane::Node(detector));
        for (shape, expected) in
            [(Shape::Largest, layout.largest_group(&[])), (Shape::Tallest, layout.tallest_group(&[]))]
        {
            action.roles[0].rule.if_window_closed = IfWindowClosed::Open(Placement::ByGroupShape(by(shape)));
            let change = action.run(&QuickState { graph: &graph, layout: &layout }).unwrap();
            assert_eq!(group(&change.layout), expected, "{shape:?}");
            assert!(change.layout.is_shown(Pane::Node(detector)), "at the front");
        }
    }
}

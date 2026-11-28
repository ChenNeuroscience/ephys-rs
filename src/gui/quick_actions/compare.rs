//! The quick action editor compares the quick action with the open graph, and adds what's in the open graph and not the
//! quick action, with this.

use std::collections::{BTreeMap, HashSet};

use crate::engine::{Edge, Graph, NodeId, NodesEnum, PortAddress, PortRole};
use crate::layout::Layout;
use crate::quick_action::Rule;

/// How a quick action compares with the open graph (see `Comparison::of`).
pub(super) struct Comparison {
    extra_nodes: Vec<NodeId>,
    extra_edges: Vec<Edge>,
    /// Connections in the graph that can't be added (see `Comparison::of`).
    incompatible: usize,
    missing_nodes: usize,
    missing_edges: usize,
}

impl Comparison {
    /// How the quick action (`ours`, its graph) compares with `graph`, given the node `found` for each role: the nodes and connections
    /// in the graph that aren't in the quick action, and how many of the quick action's aren't in the graph. A
    /// connection in the graph into an end that takes just one, that the quick action connects otherwise, is
    /// incompatible: the quick action has its own for that end, so it can't be added (until that's deleted).
    pub fn of<N: NodesEnum>(ours: &Graph<N>, graph: &Graph<N>, found: &BTreeMap<NodeId, NodeId>) -> Comparison {
        let in_graph = |edge: &Edge| {
            let (from, to) = (found.get(&edge.from.node)?, found.get(&edge.to.node)?);
            let from = PortAddress { node: *from, ..edge.from };
            Some(Edge { from, to: PortAddress { node: *to, ..edge.to } })
        };
        let mapped: Vec<Option<Edge>> = ours.edges().iter().map(in_graph).collect();
        let matched: HashSet<NodeId> = found.values().copied().collect();
        let role_of: BTreeMap<NodeId, NodeId> = found.iter().map(|(role, node)| (*node, *role)).collect();
        let taken = |edge: &Edge| {
            let single = if edge.to.role == PortRole::DataStreamIn { edge.to } else { edge.from };
            role_of.get(&single.node).is_some_and(|role| {
                let single = PortAddress { node: *role, ..single };
                ours.edges().iter().any(|edge| edge.from == single || edge.to == single)
            })
        };
        Comparison {
            extra_nodes: graph.ids().filter(|id| !matched.contains(id)).collect(),
            extra_edges: (graph.edges().iter())
                .filter(|edge| !mapped.contains(&Some(**edge)) && !taken(edge))
                .copied()
                .collect(),
            incompatible: graph.edges().iter().filter(|edge| !mapped.contains(&Some(**edge)) && taken(edge)).count(),
            missing_nodes: ours.ids().filter(|id| !found.contains_key(id)).count(),
            missing_edges: mapped.iter().filter(|edge| edge.is_none_or(|edge| !graph.edges().contains(&edge))).count(),
        }
    }

    /// The nodes and connections in `graph` that aren't in the quick action (see `of`) are added to it (`ours`, its
    /// graph, with each node's rule in `rules`) with this,
    /// each node as `QuickAction::from_graph` makes it. As a quick action adds nodes (see `QuickAction::place`), each
    /// goes where it is in the graph relative to a node it's connected to that's in the quick action already (one it
    /// takes data from, preferably; then one it gives data to), and those that are go first; one connected to none goes
    /// where it is relative to the nodes found, on average. Where that's taken, it's moved clear, keeping where it is
    /// across (see `quick_action::clear`).
    pub fn add<N: NodesEnum>(
        &self,
        ours: &mut Graph<N>,
        rules: &mut BTreeMap<NodeId, Rule>,
        graph: &Graph<N>,
        layout: &Layout,
        found: &BTreeMap<NodeId, NodeId>,
    ) {
        let offsets: Vec<[f32; 2]> = (found.iter())
            .filter_map(|(role, node)| {
                let (mine, theirs) = (ours.get(*role)?.pos, graph.get(*node)?.pos);
                Some([mine[0] - theirs[0], mine[1] - theirs[1]])
            })
            .collect();
        let mean = |i: usize| offsets.iter().map(|o| o[i]).sum::<f32>() / offsets.len().max(1) as f32;
        let offset = [mean(0), mean(1)];
        // Each node of the graph's, as the quick action's.
        let mut as_ours: BTreeMap<NodeId, NodeId> = found.iter().map(|(role, node)| (*node, *role)).collect();
        let mut missing = self.extra_nodes.clone();
        while !missing.is_empty() {
            // The node in the quick action already that one's placed by, as the graph's and the quick action's: one it
            // takes data from, then one it gives data to.
            let anchor = |node: NodeId, as_ours: &BTreeMap<NodeId, NodeId>| {
                let edges = graph.edges();
                let upstream = edges.iter().filter(|e| e.to.node == node).map(|e| e.from.node);
                let downstream = edges.iter().filter(|e| e.from.node == node).map(|e| e.to.node);
                upstream.chain(downstream).find_map(|theirs| Some((theirs, *as_ours.get(&theirs)?)))
            };
            let next = missing.iter().position(|node| anchor(*node, &as_ours).is_some()).unwrap_or(0);
            let node = missing.remove(next);
            let Some(entry) = graph.get(node) else { continue };
            let placed_by = anchor(node, &as_ours).and_then(|(theirs, mine)| {
                let (theirs, mine) = (graph.get(theirs)?.pos, ours.get(mine)?.pos);
                Some(([mine[0] - theirs[0], mine[1] - theirs[1]], mine[1]))
            });
            let (by, anchor_top) = placed_by.map_or((offset, None), |(by, top)| (by, Some(top)));
            let id = ours.add(entry.node.clone(), [entry.pos[0] + by[0], entry.pos[1] + by[1]]);
            if let Some(added) = ours.get_mut(id) {
                added.label = entry.label.clone();
                added.show_in_basic_override = entry.show_in_basic_override;
            }
            rules.insert(id, Rule::of(graph, layout, node));
            crate::quick_action::clear(ours, id, anchor_top);
            as_ours.insert(node, id);
        }
        for edge in &self.extra_edges {
            let (Some(&from), Some(&to)) = (as_ours.get(&edge.from.node), as_ours.get(&edge.to.node)) else { continue };
            let from = PortAddress { node: from, ..edge.from };
            let _ = ours.connect(from, PortAddress { node: to, ..edge.to });
        }
    }

    /// Whether the graph has nodes or connections the quick action doesn't.
    pub fn has_extra(&self) -> bool {
        !self.extra_nodes.is_empty() || !self.extra_edges.is_empty()
    }

    /// The comparison, in words: "Not in the quick action: 2 nodes, 3 connections, 1 incompatible. Not in the open
    /// graph: 1 node.", or that it matches.
    pub fn said(&self) -> String {
        let count = |n: usize, one: &str, many: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {many}")),
        };
        let say = |not_in: &str, nodes: usize, edges: usize, incompatible: usize| {
            // "Incompatible" says what of, unless it follows the connections.
            let incompatible = match edges {
                0 => count(incompatible, "incompatible connection", "incompatible connections"),
                _ => count(incompatible, "incompatible", "incompatible"),
            };
            let parts: Vec<String> =
                [count(nodes, "node", "nodes"), count(edges, "connection", "connections"), incompatible]
                    .into_iter()
                    .flatten()
                    .collect();
            (!parts.is_empty()).then(|| format!("Not in {not_in}: {}.", parts.join(", ")))
        };
        let parts: Vec<String> = [
            say("the quick action", self.extra_nodes.len(), self.extra_edges.len(), self.incompatible),
            say("the open graph", self.missing_nodes, self.missing_edges, 0),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() { "Matches the open graph.".to_string() } else { parts.join(" ") }
    }
}

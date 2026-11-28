//! Where the nodes a quick action adds go on the canvas: where they are in the quick action relative to one they're
//! connected to that's in the graph already (see `QuickAction::place`), moved clear of the rest if that's taken (see
//! `clear`).

use std::collections::BTreeMap;

use eframe::egui;

use super::{QuickAction, Role};
use crate::engine::{Graph, NodeId, NodesEnum};

impl<N: NodesEnum> QuickAction<N> {
    /// The top-left of the quick action's nodes.
    pub(super) fn origin(&self) -> [f32; 2] {
        let min = |i: usize| self.roles.iter().map(|r| r.pos[i]).fold(f32::INFINITY, f32::min);
        if self.roles.is_empty() { [0.0, 0.0] } else { [min(0), min(1)] }
    }

    /// The roles `id` takes data from, by the quick action's edges.
    pub(super) fn upstream(&self, id: NodeId) -> Vec<NodeId> {
        self.edges.iter().filter(|e| e.to.node == id).map(|e| e.from.node).collect()
    }

    /// The roles `id` gives data to, by the quick action's edges.
    pub(super) fn downstream(&self, id: NodeId) -> Vec<NodeId> {
        self.edges.iter().filter(|e| e.from.node == id).map(|e| e.to.node).collect()
    }

    /// Where a role added goes: where it is in the quick action relative to another role, in the graph already (found
    /// or added), at the same distance from it in the graph. That's one it takes data from, if any is in the graph;
    /// otherwise one it gives data to; otherwise the nearest in the quick action. Of several it's connected to, it's
    /// the nearest across in the quick action, then the nearest up or down. With none of the roles in the graph, it's
    /// where it is in the quick action, into an empty graph, or otherwise below the graph, where it is relative to the
    /// quick action's top-left.
    ///
    /// This also gives the top of the node it's placed relative to, if any, which says which way it's moved if where
    /// it goes is taken (see `clear`).
    pub(super) fn place(
        &self,
        role: &Role<N>,
        graph: &Graph<N>,
        found: &BTreeMap<NodeId, NodeId>,
        empty: bool,
        origin: [f32; 2],
    ) -> ([f32; 2], Option<f32>) {
        let in_graph = |others: Vec<NodeId>| -> Vec<(NodeId, [f32; 2])> {
            (others.into_iter()).filter_map(|other| Some((other, graph.get(*found.get(&other)?)?.pos))).collect()
        };
        // Of several, the nearest across in the quick action, then the nearest up or down.
        let apart = |other: NodeId| {
            let at = self.role(other).map_or([f32::INFINITY; 2], |r| r.pos);
            ((at[0] - role.pos[0]).abs(), (at[1] - role.pos[1]).abs())
        };
        let first = |others: Vec<(NodeId, [f32; 2])>| {
            others.into_iter().min_by(|(a, _), (b, _)| {
                let (a, b) = (apart(*a), apart(*b));
                a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
            })
        };
        let distance = |other: &Role<N>| (other.pos[0] - role.pos[0]).hypot(other.pos[1] - role.pos[1]);
        let nearest = || {
            let placed = self.roles.iter().filter(|r| r.id != role.id && found.contains_key(&r.id));
            let other = placed.min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
            in_graph(vec![other.id]).pop()
        };
        let anchor = (first(in_graph(self.upstream(role.id))))
            .or_else(|| first(in_graph(self.downstream(role.id))))
            .or_else(nearest)
            .and_then(|(other, at)| Some((self.role(other)?.pos, at)));
        match anchor {
            Some((in_action, at)) => {
                let offset = [role.pos[0] - in_action[0], role.pos[1] - in_action[1]];
                ([at[0] + offset[0], at[1] + offset[1]], Some(at[1]))
            }
            None if empty => (role.pos, None),
            None => {
                let rects = rects(graph);
                let left = rects.iter().map(|(_, r)| r.left()).fold(f32::INFINITY, f32::min);
                let bottom = rects.iter().map(|(_, r)| r.bottom() + 60.0).fold(f32::NEG_INFINITY, f32::max);
                ([left + role.pos[0] - origin[0], bottom + role.pos[1] - origin[1]], None)
            }
        }
    }
}

/// The room each node of `graph` takes on the canvas (see `canvas::node_size`).
fn rects<N: NodesEnum>(graph: &Graph<N>) -> Vec<(NodeId, egui::Rect)> {
    let resolved = graph.resolve();
    (graph.iter())
        .filter_map(|(id, entry)| {
            let size = crate::gui::canvas::node_size(resolved.get(&id)?);
            Some((id, egui::Rect::from_min_size(egui::Pos2::from(entry.pos), size)))
        })
        .collect()
}

/// A node added where another is, overlapping it, is moved up or down to a gap among those it's level with across,
/// with this much room around each of them.
const MARGIN: f32 = 40.0;

/// A node added is moved clear of the rest with this, if it overlaps any, keeping where it is across: to the gap
/// nearest where it is, going back towards the node it's placed relative to (whose top is `anchor`) without passing
/// it, or failing that, the gap nearest that node, on either side of it (see `slot`).
pub(crate) fn clear<N: NodesEnum>(graph: &mut Graph<N>, id: NodeId, anchor: Option<f32>) {
    let rects = rects(graph);
    let Some(mine) = rects.iter().find(|(other, _)| *other == id).map(|(_, r)| *r) else { return };
    let others: Vec<egui::Rect> = rects.iter().filter(|(other, _)| *other != id).map(|(_, r)| *r).collect();
    // Touching isn't overlapping.
    if !others.iter().any(|other| other.intersects(mine.shrink(0.5))) {
        return;
    }
    // The tops it can't have: within the margin of a node it's level with across (within the margin too).
    let blocked: Vec<(f32, f32)> = (others.iter())
        .filter(|other| other.right() + MARGIN > mine.left() && other.left() - MARGIN < mine.right())
        .map(|other| (other.top() - MARGIN - mine.height(), other.bottom() + MARGIN))
        .collect();
    let top = slot(mine.top(), anchor, blocked);
    if let Some(entry) = graph.get_mut(id) {
        entry.pos = [mine.left(), top];
    }
}

/// The top a node added goes at: `want`, if that's free of `blocked` (each the tops between two it can't have), or
/// otherwise the nearest free from `want` back towards `anchor` (the top of the node it's placed relative to) on the
/// same side of it (below it, if level), or failing that the free top nearest the anchor's, on either side of it.
/// Without an anchor, it goes down.
fn slot(want: f32, anchor: Option<f32>, mut blocked: Vec<(f32, f32)>) -> f32 {
    blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (from, to) in blocked {
        match merged.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    let Some(&(above, below)) = merged.iter().find(|(from, to)| want > *from && want < *to) else { return want };
    let Some(anchor) = anchor else { return below };
    let under = want >= anchor;
    if under && above >= anchor {
        above
    } else if !under && below <= anchor {
        below
    } else if anchor - above <= below - anchor {
        // No room between them, so the anchor's top is taken too, by the same nodes: whichever end of what's taken is
        // nearer it.
        above
    } else {
        below
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Nodes;
    use crate::quick_action::tests::detector_and_viewer;
    use crate::quick_action::{Layout, QuickState};

    #[test]
    fn one_added_goes_as_it_is_from_what_it_is_connected_to_further_up_or_down_if_that_is_taken() {
        let (graph, layout, _, _) = detector_and_viewer();
        let mut action = QuickAction::from_graph("Spikes", &graph, &layout, &[]);
        // Where the viewer's added, with a filter at `blocked`, if any, and the room the filter takes.
        let added_at = |action: &QuickAction<Nodes>, blocked: Option<[f32; 2]>| {
            let mut graph = Graph::<Nodes>::default();
            graph.add(Nodes::create(crate::NodeType::SpikeDetector), [1000.0, 500.0]);
            let filter = blocked.map(|at| graph.add(Nodes::create(crate::NodeType::BandPassFilter), at));
            let change = action.run(&QuickState { graph: &graph, layout: &Layout::default() }).unwrap();
            let viewer = change.graph.iter().find(|(_, e)| e.label == "Spike Viewer").unwrap().0;
            let rects = rects(&change.graph);
            let rect = |id| rects.iter().find(|(other, _)| *other == id).map(|(_, r)| *r).unwrap();
            (rect(viewer), filter.map(rect))
        };
        assert_eq!(added_at(&action, None).0.min, egui::pos2(1300.0, 500.0), "as it is from the detector");
        let (viewer, filter) = added_at(&action, Some([1300.0, 500.0]));
        assert_eq!(viewer.min, egui::pos2(1300.0, filter.unwrap().bottom() + MARGIN), "level with it: down, clear");
        // Above the detector (at 500), with a filter (80 tall) where it'd go: back down towards the detector, below the
        // filter, where there's room for it (110 tall) above the detector's top...
        action.roles[1].pos = [300.0, -200.0];
        let (viewer, filter) = added_at(&action, Some([1300.0, 300.0]));
        assert_eq!(viewer.left(), 1300.0);
        assert_eq!(viewer.top(), filter.unwrap().bottom() + MARGIN, "above it: back towards it, clear");
        // ...and, where there isn't, as near the detector as there's room: here, below the filter, just below the
        // detector's top.
        let (viewer, filter) = added_at(&action, Some([1300.0, 400.0]));
        assert_eq!(viewer.top(), filter.unwrap().bottom() + MARGIN, "no room above it: the nearest it, clear");
        // Placed by what it gives data to, when nothing it takes data from is there.
        let mut viewer_only = Graph::<Nodes>::default();
        viewer_only.add(Nodes::create(crate::NodeType::SpikeViewer), [0.0, 0.0]);
        let change = action.run(&QuickState { graph: &viewer_only, layout: &Layout::default() }).unwrap();
        let detector = change.graph.iter().find(|(_, e)| e.label == "Spike Detector").map(|(_, e)| e.pos);
        assert_eq!(detector, Some([-300.0, 200.0]));
    }

    #[test]
    fn a_node_where_another_is_goes_to_the_nearest_gap_back_towards_what_it_is_placed_by() {
        // Tops between 100 and 200 are taken, and between 250 and 400.
        let blocked = || vec![(250.0, 400.0), (100.0, 200.0)];
        assert_eq!(slot(50.0, Some(0.0), blocked()), 50.0, "free");
        assert_eq!(slot(300.0, Some(0.0), blocked()), 250.0, "back towards it, below it");
        assert_eq!(slot(300.0, Some(260.0), blocked()), 250.0, "no room between: the nearest it, above it");
        assert_eq!(slot(150.0, Some(500.0), blocked()), 200.0, "back towards it, above it");
        assert_eq!(slot(150.0, Some(180.0), blocked()), 200.0, "no room between: the nearest it, below it");
        assert_eq!(slot(150.0, None, blocked()), 200.0, "with nothing it's placed by, down");
        // Gaps that overlap are one.
        assert_eq!(slot(300.0, Some(0.0), vec![(150.0, 260.0), (250.0, 400.0)]), 150.0);
    }
}

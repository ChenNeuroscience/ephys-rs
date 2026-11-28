//! A quick action can open windows exactly where they were when it was made (`Spot`): the layout's cut to fit them, and
//! what was there before put in the groups its tabs move least to. The layout (`crate::layout`) knows nothing of this but
//! the placeholder (`Pane::Empty`) a group left empty has meanwhile, which the next window placed replaces.

use eframe::egui::{Pos2, Rect, pos2};
use egui_tiles::{Container, Linear, LinearDir, Tile, TileId, Tiles, Tree};
use serde::{Deserialize, Serialize};

use crate::layout::{Layout, MIN_PANE, Pane, TYPICAL};

impl Layout {
    /// A quick action keeps where a window is with this (see `Spot`): only a pane docked and showing has a spot.
    pub fn spot(&self, pane: Pane) -> Option<Spot> {
        let tile = self.tile(pane)?;
        let group = self.group_of(pane)?;
        let rects = self.rects();
        let (whole, rect) = (*rects.get(&self.tree.root?)?, *rects.get(&group)?);
        if !self.tree.tiles.is_visible(tile) {
            return None;
        }
        let x = |at: f32| (at - whole.left()) / whole.width();
        let y = |at: f32| (at - whole.top()) / whole.height();
        let front = self.tab_in_front(group) == Some(tile);
        Some(Spot { rect: [x(rect.left()), y(rect.top()), x(rect.right()), y(rect.bottom())], front })
    }

    /// A quick action puts windows opened for the first time where they were (each `Spot`) with this, before it opens
    /// any others. The layout is cut into groups with each spot one of them, along lines across the whole of what's
    /// cut, as rows and columns are; the rest of the room left is in groups of its own (empty, at first). Each pane
    /// docked before goes in the group its tab moves least to (taking each group's tabs to start at its top left, as
    /// its first does), as it was (in front, or behind, or hidden).
    ///
    /// Spots are as wide and as tall as the layout is now: lines closer than `MIN_PANE` (or a sixth of the layout,
    /// whichever is less) are taken to be one line, so a spot from a larger window leaves no slivers. A window whose
    /// spot is one already placed (another window's, before it, of the same group) is a tab of its group; one whose
    /// spot overlaps another's, or can't be cut out with those before it, isn't placed. This gives the panes not
    /// placed.
    ///
    /// The groups left empty are filled first by windows opened after (see `place`), and those still empty are closed
    /// (see `close_empty`), so none is ever drawn.
    pub fn place_exactly(&mut self, wanted: &[(Pane, Spot)]) -> Vec<Pane> {
        if wanted.is_empty() {
            return Vec::new();
        }
        let before = self.rects();
        let whole = (self.tree.root.and_then(|root| before.get(&root).copied()))
            .unwrap_or(Rect::from_min_size(Pos2::ZERO, TYPICAL));
        let lines = |across: bool| {
            let (from, to) = span(&whole, across);
            let at: Vec<f32> = (wanted.iter())
                .flat_map(|(_, spot)| {
                    let [left, top, right, bottom] = spot.rect;
                    if across { [left, right] } else { [top, bottom] }
                })
                .map(|f| from + f.clamp(0.0, 1.0) * (to - from))
                .collect();
            snap(&at, from, to, MIN_PANE.min((to - from) / 6.0))
        };
        let (xs, ys) = (lines(true), lines(false));

        // The spots, each one group, in order, with the windows placed there.
        let mut spots: Vec<(Rect, Vec<(Pane, bool)>)> = Vec::new();
        let mut unplaced = Vec::new();
        for (i, (pane, spot)) in wanted.iter().enumerate() {
            let rect = Rect::from_min_max(pos2(xs[2 * i], ys[2 * i]), pos2(xs[2 * i + 1], ys[2 * i + 1]));
            if let Some((_, panes)) = spots.iter_mut().find(|(other, _)| *other == rect) {
                panes.push((*pane, spot.front));
                continue;
            }
            let clashes = spots.iter().any(|(other, _)| other.intersect(rect).is_positive());
            let rects: Vec<Rect> = spots.iter().map(|(r, _)| *r).chain([rect]).collect();
            if !rect.is_positive() || clashes || cut(whole, &rects, (0..rects.len()).collect()).is_none() {
                unplaced.push(*pane);
                continue;
            }
            spots.push((rect, vec![(*pane, spot.front)]));
        }
        let rects: Vec<Rect> = spots.iter().map(|(r, _)| *r).collect();
        let Some(cuts) = cut(whole, &rects, (0..rects.len()).collect()) else { return unplaced };

        // The panes there before, each in the group its tab moves least to, with whether it's showing and in front.
        let groups = cuts.groups();
        let placing: Vec<Pane> = spots.iter().flat_map(|(_, panes)| panes.iter().map(|(pane, _)| *pane)).collect();
        let mut adopted: Vec<Vec<(Pane, bool)>> = vec![Vec::new(); groups.len()];
        let mut fronts = Vec::new();
        for (pane, shown) in self.panes_in_order() {
            if placing.contains(&pane) || pane == Pane::Empty {
                continue;
            }
            let group = self.group_of(pane);
            // How far its tab moves, by where the groups' tabs start (of two as near, the first); not showing (in a
            // group hidden), it goes in the largest.
            let best = match group.and_then(|g| before.get(&g)) {
                Some(old) => {
                    let moved = |rect: &Rect| rect.left_top().distance(old.left_top());
                    groups.iter().enumerate().min_by(|a, b| moved(a.1).total_cmp(&moved(b.1)))
                }
                None => groups.iter().enumerate().rev().max_by(|a, b| a.1.area().total_cmp(&b.1.area())),
            }
            .map_or(0, |(i, _)| i);
            if shown && group.is_some_and(|g| self.tab_in_front(g) == self.tile(pane)) {
                fronts.push(pane);
            }
            adopted[best].push((pane, shown));
        }

        let mut tiles = Tiles::default();
        let root = cuts.build(&mut tiles, &spots, &adopted, &fronts, &mut 0);
        self.tree = Tree::new(self.tree.id(), root, tiles);
        unplaced
    }

    /// The tab in front of `group`, if it's a group of tabs.
    fn tab_in_front(&self, group: TileId) -> Option<TileId> {
        match self.tree.tiles.get(group) {
            Some(Tile::Container(Container::Tabs(tabs))) => tabs.active,
            _ => None,
        }
    }

    /// The groups of tabs left with nothing in them, of those `place_exactly` makes, are closed with this, as though
    /// by hand: those with panes hidden in them are hidden, the rest taken out. Their room goes to the groups beside
    /// them.
    pub fn close_empty(&mut self) {
        let empty: Vec<TileId> = (self.tree.tiles.iter())
            .filter_map(|(tile, t)| matches!(t, Tile::Pane(Pane::Empty)).then_some(*tile))
            .collect();
        for tile in empty {
            let group = self.tree.tiles.parent_of(tile);
            self.tree.remove_recursively(tile);
            let Some(group) = group else { continue };
            let tiles = &self.tree.tiles;
            let Some(Tile::Container(Container::Tabs(tabs))) = tiles.get(group) else { continue };
            let showing = tabs.children.iter().copied().find(|c| tiles.is_visible(*c));
            let lost_front = !tabs.active.is_some_and(|front| tabs.children.contains(&front));
            if tabs.children.is_empty() {
                self.tree.remove_recursively(group);
            } else if let Some(next) = showing {
                if let Some(Tile::Container(Container::Tabs(tabs))) = self.tree.tiles.get_mut(group)
                    && lost_front
                {
                    tabs.set_active(next);
                }
            } else {
                self.tree.tiles.set_visible(group, false);
            }
        }
    }
}

/// A quick action keeps where a window is as this (see `Layout::spot`): the rectangle of its group, as fractions of
/// the width and height of the docked panes' area (left, top, right, bottom), so it's the same in a window of another
/// size; and whether its tab's in front.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Spot {
    pub rect: [f32; 4],
    pub front: bool,
}

/// A rectangle's extent across (left to right) or down (top to bottom).
fn span(rect: &Rect, across: bool) -> (f32, f32) {
    if across { (rect.left(), rect.right()) } else { (rect.top(), rect.bottom()) }
}

/// Placing panes exactly takes lines closer than `tolerance` to be one with this: each of `values` goes to the first
/// of those near it, or to `from` or `to` (the edges) if they're among them.
fn snap(values: &[f32], from: f32, to: f32, tolerance: f32) -> Vec<f32> {
    let values: Vec<f32> = values.iter().map(|v| v.clamp(from, to)).collect();
    let mut sorted: Vec<f32> = values.iter().copied().chain([from, to]).collect();
    sorted.sort_by(f32::total_cmp);
    // Each run of lines near the first of it, as (first, last).
    let mut runs: Vec<(f32, f32)> = Vec::new();
    for value in sorted {
        match runs.last_mut() {
            Some(run) if value - run.0 < tolerance => run.1 = value,
            _ => runs.push((value, value)),
        }
    }
    let line = |(first, last): (f32, f32)| {
        if first <= from {
            from
        } else if last >= to {
            to
        } else {
            first
        }
    };
    values.iter().map(|v| runs.iter().find(|r| *v >= r.0 && *v <= r.1).map_or(*v, |r| line(*r))).collect()
}

/// Placing panes exactly cuts the layout into this: groups (each the spot of one of the rectangles cut out, by index,
/// or room left over), in rows and columns.
enum Cut {
    Group(Option<usize>, Rect),
    Row(Vec<(f32, Cut)>),
    Column(Vec<(f32, Cut)>),
}

/// The cut of `region` with each of `rects` (those of them `inside` it) a group, along lines across the whole of
/// `region` that cross none of them (first left to right, failing that top to bottom, and so on within each part), if
/// there's one.
fn cut(region: Rect, rects: &[Rect], inside: Vec<usize>) -> Option<Cut> {
    match inside.as_slice() {
        [] => return Some(Cut::Group(None, region)),
        [only] if rects[*only] == region => return Some(Cut::Group(Some(*only), region)),
        _ => {}
    }
    for across in [true, false] {
        let (from, to) = span(&region, across);
        let mut lines: Vec<f32> = (inside.iter())
            .flat_map(|i| <[f32; 2]>::from(span(&rects[*i], across)))
            .filter(|line| *line > from && *line < to)
            .filter(|line| {
                inside.iter().all(|i| !(span(&rects[*i], across).0 < *line && span(&rects[*i], across).1 > *line))
            })
            .collect();
        lines.sort_by(f32::total_cmp);
        lines.dedup();
        if lines.is_empty() {
            continue;
        }
        let edges: Vec<f32> = [from].into_iter().chain(lines).chain([to]).collect();
        let mut parts = Vec::new();
        for pair in edges.windows(2) {
            let part = if across {
                Rect::from_min_max(pos2(pair[0], region.top()), pos2(pair[1], region.bottom()))
            } else {
                Rect::from_min_max(pos2(region.left(), pair[0]), pos2(region.right(), pair[1]))
            };
            let within: Vec<usize> = (inside.iter().copied())
                .filter(|i| span(&rects[*i], across).0 >= pair[0] && span(&rects[*i], across).1 <= pair[1])
                .collect();
            parts.push(((pair[1] - pair[0]) / (to - from), cut(part, rects, within)?));
        }
        return Some(if across { Cut::Row(parts) } else { Cut::Column(parts) });
    }
    None
}

impl Cut {
    /// The groups' rectangles, in order.
    fn groups(&self) -> Vec<Rect> {
        match self {
            Cut::Group(_, rect) => vec![*rect],
            Cut::Row(parts) | Cut::Column(parts) => parts.iter().flat_map(|(_, part)| part.groups()).collect(),
        }
    }

    /// The cut, put in `tiles`, returning its top tile: each group with the windows placed in its spot (of `spots`),
    /// those at the front first and those at the back last, and between them the panes `adopted` into it (by group,
    /// in order, from `next`, each with whether it's showing). In front is the first window placed there that should
    /// be, or of the panes in `fronts`, or failing that the first showing. A group with nothing showing has a
    /// placeholder (`Pane::Empty`).
    fn build(
        &self,
        tiles: &mut Tiles<Pane>,
        spots: &[(Rect, Vec<(Pane, bool)>)],
        adopted: &[Vec<(Pane, bool)>],
        fronts: &[Pane],
        next: &mut usize,
    ) -> TileId {
        match self {
            Cut::Group(spot, _) => {
                let placed = spot.map_or(&[][..], |i| &spots[i].1[..]);
                let others = &adopted[*next];
                *next += 1;
                // Windows placed at the front go before the panes there already, and those at the back after them.
                let mut children = Vec::new();
                let mut front = None;
                let mut first_placed = None;
                let mut place = |tiles: &mut Tiles<Pane>, children: &mut Vec<TileId>, at_front: bool| {
                    for (pane, in_front) in placed.iter().filter(|(_, in_front)| *in_front == at_front) {
                        let tile = tiles.insert_pane(*pane);
                        first_placed = first_placed.or(Some(tile));
                        if *in_front && front.is_none() {
                            front = Some(tile);
                        }
                        children.push(tile);
                    }
                };
                place(tiles, &mut children, true);
                let mut showing = !placed.is_empty();
                let mut first_other = None;
                let mut other_front = None;
                for (pane, shown) in others {
                    let tile = tiles.insert_pane(*pane);
                    if *shown {
                        showing = true;
                        first_other = first_other.or(Some(tile));
                    } else {
                        tiles.set_visible(tile, false);
                    }
                    if fronts.contains(pane) && other_front.is_none() {
                        other_front = Some(tile);
                    }
                    children.push(tile);
                }
                place(tiles, &mut children, false);
                if !showing {
                    children.push(tiles.insert_pane(Pane::Empty));
                }
                let front = front.or(other_front).or(first_other).or(first_placed);
                let mut group = egui_tiles::Tabs::new(children);
                if let Some(front) = front {
                    group.set_active(front);
                }
                tiles.insert_container(group)
            }
            Cut::Row(parts) | Cut::Column(parts) => {
                let dir = if matches!(self, Cut::Row(_)) { LinearDir::Horizontal } else { LinearDir::Vertical };
                let children: Vec<(TileId, f32)> = parts
                    .iter()
                    .map(|(share, part)| (part.build(tiles, spots, adopted, fronts, next), *share))
                    .collect();
                let mut linear = Linear::new(dir, children.iter().map(|c| c.0).collect());
                for (child, share) in children {
                    linear.shares.set_share(child, share);
                }
                tiles.insert_container(linear)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::NodeId;

    fn node(n: u64) -> Pane {
        Pane::Node(NodeId(n))
    }

    fn spot(rect: [f32; 4], front: bool) -> Spot {
        Spot { rect, front }
    }

    fn at(layout: &Layout, n: u64) -> [f32; 4] {
        let rect = layout.spot(node(n)).unwrap().rect;
        rect.map(|f| (f * 1000.0).round() / 1000.0)
    }

    #[test]
    fn windows_placed_exactly_go_where_they_were_and_what_was_there_where_its_tab_moves_least() {
        let third = 1.0 / 3.0;
        let (left, top, bottom) =
            ([0.0, 0.0, third, 1.0], [third, 0.0, 1.0, 2.0 * third], [third, 2.0 * third, 1.0, 1.0]);
        let mut layout = Layout::default();
        let wanted = [
            (node(1), spot(top, true)),
            (node(2), spot(bottom, true)),
            (node(3), spot(bottom, false)),
            (node(4), spot(left, true)),
        ];
        assert!(layout.place_exactly(&wanted).is_empty());
        layout.close_empty();
        let round = |rect: [f32; 4]| rect.map(|f| (f * 1000.0).round() / 1000.0);
        assert_eq!([at(&layout, 1), at(&layout, 2), at(&layout, 4)], [top, bottom, left].map(round));
        assert_eq!(layout.group_of(node(3)), layout.group_of(node(2)), "the same spot, a tab of its group");
        assert_eq!(layout.tab_group(node(3)).map(|g| g.1), Some(false), "behind");
        // Home, which filled the layout, its tab at the top left, goes behind the window whose group's there: the left.
        assert_eq!(layout.tab_group(Pane::Home), Some((layout.group_of(node(4)).unwrap(), false)));
    }

    #[test]
    fn room_left_over_is_filled_by_windows_opened_after_and_what_is_still_empty_is_closed() {
        let mut layout = Layout::default();
        // A window in the middle, and one overlapping it, which isn't placed.
        let wanted = [(node(1), spot([0.25, 0.25, 0.75, 0.75], true)), (node(2), spot([0.5, 0.5, 1.0, 1.0], true))];
        assert_eq!(layout.place_exactly(&wanted), vec![node(2)]);
        assert_eq!(at(&layout, 1), [0.25, 0.25, 0.75, 0.75]);
        // Home goes where its tab moves least (the room on the left, from the top left), so the largest left empty is
        // on the right, and the next window opened goes there.
        layout.open(NodeId(3), None);
        assert_eq!(at(&layout, 3), [0.75, 0.0, 1.0, 1.0]);
        assert!(layout.spot(Pane::Home).is_some_and(|s| s.rect[2] <= 0.25 + 1e-3));
        // The room above and below the first is closed, so it has the whole height.
        layout.close_empty();
        assert!(layout.panes_in_order().iter().all(|(pane, _)| *pane != Pane::Empty));
        assert_eq!(at(&layout, 1), [0.25, 0.0, 0.75, 1.0]);
    }

    #[test]
    fn lines_close_together_are_one_so_there_are_no_slivers() {
        let mut layout = Layout::default();
        let wanted = [(node(1), spot([0.0, 0.0, 0.34, 1.0], true)), (node(2), spot([0.33, 0.02, 1.0, 1.0], true))];
        assert!(layout.place_exactly(&wanted).is_empty(), "overlapping only a little, so not at all");
        layout.close_empty();
        assert_eq!(at(&layout, 1)[2], at(&layout, 2)[0]);
        assert_eq!(at(&layout, 2)[1], 0.0, "to the top");
    }
}

//! Where a quick action opens a node's window: the inspector's choices, and the sketches of the panes in their help.

use eframe::egui::{self, RichText};

use crate::gui::help::{info_icon, info_icon_with};
use crate::quick_action::{ByShape, Exact, IfWindowClosed, IfWindowOpen, Placement, Position, Shape};
use crate::theme::Colours;

use super::editor::DO_NOTHING;
use super::widgets::*;

/// A value the quick action keeps that comes from the graph, as the inspector chooses it: as `saved` in the quick
/// action's file (none for a new one), as `live` in the open graph, and the value last chosen, `remembered` while
/// another choice is (so choosing "Do nothing", then this again, gets it back).
pub(super) struct Sources<'a, T> {
    pub saved: Option<T>,
    pub live: Option<T>,
    pub remembered: &'a mut Option<T>,
}

/// A node's window, if open, is left as it is or closed; if not, left as it is or opened, going (the first time)
/// where `Placement` says: for one, exactly where a window is (see `Sources`: the node's, as saved, or the window of
/// the node found for it, as it is now).
pub(super) fn window_ui(
    ui: &mut egui::Ui,
    if_open: &mut IfWindowOpen,
    if_closed: &mut IfWindowClosed,
    spots: Sources<Exact>,
    colours: &Colours,
) {
    if_else(ui, colours, |ui| {
        section(ui, "If the node's window is open", colours, |ui| {
            radio(ui, if_open, IfWindowOpen::DoNothing, DO_NOTHING);
            radio(ui, if_open, IfWindowOpen::Close, "Close it");
        });
        section(ui, "Else, if the node's window isn't open", colours, |ui| {
            let opening = matches!(if_closed, IfWindowClosed::Open(_));
            radio(ui, if_closed, IfWindowClosed::DoNothing, DO_NOTHING);
            let open = ui.horizontal(|ui| {
                let open = ui.radio(opening, "Open it");
                info_icon(
                    ui,
                    "A window that has been open before reopens where it was. The choices below are for the first time \
                     it opens. Windows are placed in three passes, one for each choice below, in order, each going \
                     left to right (and top to bottom) through the nodes.",
                );
                open
            });
            leaf(open.response.rect);
            if open.inner.clicked() && !opening {
                *if_closed = IfWindowClosed::Open(Placement::Default);
            }
            let IfWindowClosed::Open(placement) = if_closed else { return };
            nested(ui, open.inner.rect, colours, |ui| placement_ui(ui, placement, spots, colours));
        });
    });
}

/// Where a window opened for the first time goes: each choice, in the order of the passes that place them (see
/// `QuickAction::run`), with sketches of it in its ⓘ, and under the one chosen, what it needs (by group shape, which
/// shape, and at the front or the back). A specific location is as saved, or as the window of the node found for this
/// one is now (see `Sources`), so it's offered only with one of those, or one chosen before.
fn placement_ui(ui: &mut egui::Ui, placement: &mut Placement, spots: Sources<Exact>, colours: &Colours) {
    if let Placement::Exact(exact) = placement {
        *spots.remembered = Some(*exact);
    }
    let mut chosen = match placement {
        Placement::Exact(exact) => Some(exact),
        _ => None,
    };
    let offered = (*spots.remembered).or(spots.saved).or(spots.live);
    let shown = chosen.as_deref().copied().or(offered);
    let row = ui.horizontal(|ui| {
        let button = ui
            .add_enabled_ui(shown.is_some(), |ui| ui.radio(chosen.is_some(), "Specific location"))
            .inner
            .on_disabled_hover_text(NO_SPECIFIC_LOCATION);
        if let Some(exact) = chosen.as_deref_mut()
            && let Some(other) = source(ui, &*exact, spots.saved.as_ref(), spots.live.as_ref(), colours)
        {
            *exact = other;
        }
        let mark = chosen.as_deref().map(|exact| Mark::of(exact, spots.saved.as_ref(), spots.live.as_ref()));
        info_icon_with(ui, |ui| specific_location_help(ui, shown, mark, colours));
        button
    });
    leaf(row.response.rect);
    if row.inner.clicked()
        && !matches!(placement, Placement::Exact(_))
        && let Some(exact) = offered
    {
        *placement = Placement::Exact(exact);
    }

    let row = ui.horizontal(|ui| {
        let button = ui.radio(matches!(placement, Placement::Default), "Use default location");
        info_icon_with(ui, |ui| default_location_help(ui, colours));
        button
    });
    leaf(row.response.rect);
    if row.inner.clicked() {
        *placement = Placement::Default;
    }

    let row = ui.horizontal(|ui| {
        let button = ui.radio(matches!(placement, Placement::ByGroupShape(_)), "By group shape");
        info_icon_with(ui, |ui| group_shape_help(ui, colours));
        button
    });
    leaf(row.response.rect);
    if row.inner.clicked() && !matches!(placement, Placement::ByGroupShape(_)) {
        *placement = Placement::ByGroupShape(ByShape { shape: Shape::Largest, at: Position::Front });
    }
    if let Placement::ByGroupShape(by) = placement {
        nested(ui, row.inner.rect, colours, |ui| {
            section(ui, "Group", colours, |ui| {
                radio(ui, &mut by.shape, Shape::Largest, "Largest");
                radio(ui, &mut by.shape, Shape::Widest, "Widest");
                radio(ui, &mut by.shape, Shape::Tallest, "Tallest");
            });
            section(ui, "Tab", colours, |ui| {
                radio(ui, &mut by.at, Position::Front, "At the front");
                radio(ui, &mut by.at, Position::Back, "At the back");
            });
        });
    }
}

// Sketches of the panes, for the window choices' help: each group of tabs a rectangle, as fractions of the panes'
// area, as `Spot` has it.

const THIRD: f32 = 1.0 / 3.0;
const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const LEFT: [f32; 4] = [0.0, 0.0, THIRD, 1.0];
const RIGHT: [f32; 4] = [THIRD, 0.0, 1.0, 1.0];
const TOP_RIGHT: [f32; 4] = [THIRD, 0.0, 1.0, 2.0 * THIRD];
const BOTTOM_RIGHT: [f32; 4] = [THIRD, 2.0 * THIRD, 1.0, 1.0];
/// Groups whose largest, widest and tallest are different ones (the third, the first and the second).
const SHAPES: [[f32; 4]; 4] =
    [[0.0, 0.0, 1.0, 0.25], [0.0, 0.25, 0.35, 1.0], [0.35, 0.25, 1.0, 0.8], [0.35, 0.8, 1.0, 1.0]];

/// A sketch's size.
const SKETCH: egui::Vec2 = egui::vec2(72.0, 45.0);

/// The room between two sketches, before and after, for the arrow.
const ARROW: f32 = 24.0;

/// The help's sketches are centred in this width.
const SKETCHES: f32 = 260.0;

/// Where the window goes in a sketch: into the group with this index, as a new group of its own or (`joins`) as a tab
/// beside what's there.
#[derive(Clone, Copy)]
struct Into {
    group: usize,
    joins: bool,
}

/// A sketch of the panes, in `whole`: each of `groups` a rectangle with a tab at its top left, and the window going
/// `into` one of them in the accent colour (filled, as a group of its own, or as a second tab).
fn paint_sketch(
    painter: &egui::Painter,
    whole: egui::Rect,
    groups: &[[f32; 4]],
    into: Option<Into>,
    colours: &Colours,
) {
    let at = |x: f32, y: f32| whole.min + egui::vec2(x * whole.width(), y * whole.height());
    let tab = |rect: egui::Rect, nth: f32| {
        egui::Rect::from_min_size(rect.min + egui::vec2(2.0 + nth * 11.0, 2.0), egui::vec2(9.0, 3.0))
    };
    // The panes' whole area, for groups that don't fill it.
    painter.rect_stroke(whole, 1.5, egui::Stroke::new(1.0, colours.divider), egui::StrokeKind::Inside);
    for (i, group) in groups.iter().enumerate() {
        let rect = egui::Rect::from_min_max(at(group[0], group[1]), at(group[2], group[3])).shrink(1.0);
        let target = into.filter(|into| into.group == i);
        let new_group = target.is_some_and(|into| !into.joins);
        let fill = if new_group { colours.accent.gamma_multiply(0.35) } else { colours.surface_raised };
        let edge = if target.is_some() { colours.accent } else { colours.border };
        painter.rect_filled(rect, 1.5, fill);
        painter.rect_stroke(rect, 1.5, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        painter.rect_filled(tab(rect, 0.0), 0.5, if new_group { colours.accent } else { colours.border });
        if target.is_some_and(|into| into.joins) {
            painter.rect_filled(tab(rect, 1.0), 0.5, colours.accent);
        }
    }
}

/// A caption, and under it, centred, a sketch of the panes `before` (if any), an arrow, and the panes `after`, the
/// window gone `into` one of them.
fn captioned(
    ui: &mut egui::Ui,
    caption: &str,
    before: Option<&[[f32; 4]]>,
    after: &[[f32; 4]],
    into: Option<Into>,
    colours: &Colours,
) {
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(caption).weak());
        let width = if before.is_some() { SKETCH.x * 2.0 + ARROW } else { SKETCH.x };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, SKETCH.y), egui::Sense::hover());
        let painter = ui.painter();
        let last = egui::Rect::from_min_size(rect.right_top() - egui::vec2(SKETCH.x, 0.0), SKETCH);
        if let Some(before) = before {
            paint_sketch(painter, egui::Rect::from_min_size(rect.min, SKETCH), before, None, colours);
            let stroke = egui::Stroke::new(1.0, ui.visuals().weak_text_color());
            let from = egui::pos2(rect.left() + SKETCH.x + 5.0, rect.center().y);
            painter.arrow(from, egui::vec2(ARROW - 10.0, 0.0), stroke);
        }
        paint_sketch(painter, last, after, into, colours);
    });
}

/// The help's sketches, one under another, in a width of their own to be centred in.
fn sketches(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.set_min_width(SKETCHES);
    ui.set_max_width(SKETCHES);
    ui.spacing_mut().item_spacing.y = 4.0;
    add(ui);
}

/// Beside "Use default location": examples of where that is (see `Layout::place`).
fn default_location_help(ui: &mut egui::Ui, colours: &Colours) {
    sketches(ui, |ui| {
        let three = [LEFT, TOP_RIGHT, BOTTOM_RIGHT];
        let new = |group| Some(Into { group, joins: false });
        captioned(ui, "One group: new group to the right", Some(&[WHOLE]), &[LEFT, RIGHT], new(1), colours);
        captioned(ui, "Two: new group below the right one", Some(&[LEFT, RIGHT]), &three, new(2), colours);
        let largest = Some(Into { group: 1, joins: true });
        captioned(ui, "Three or more: new tab in the largest group", Some(&three), &three, largest, colours);
    });
}

/// Beside "By group shape": an example of each shape.
fn group_shape_help(ui: &mut egui::Ui, colours: &Colours) {
    sketches(ui, |ui| {
        for (caption, group) in [
            ("New tab in the largest group", 2),
            ("New tab in the widest group", 0),
            ("New tab in the tallest group", 1),
        ] {
            captioned(ui, caption, None, &SHAPES, Some(Into { group, joins: true }), colours);
        }
    });
}

/// Beside "Specific location": where the window's group is, if it's known, and if the location chosen (`mark`) can
/// adopt the open graph's setting, that it can.
fn specific_location_help(ui: &mut egui::Ui, shown: Option<Exact>, mark: Option<Mark>, colours: &Colours) {
    sketches(ui, |ui| {
        let Some(shown) = shown else {
            ui.vertical_centered(|ui| ui.label(RichText::new(NO_SPECIFIC_LOCATION).weak()));
            return;
        };
        let caption = "Create group in this location";
        captioned(ui, caption, None, &[shown.rect], Some(Into { group: 0, joins: false }), colours);
        adopt_help(ui, mark.as_slice(), colours);
    });
}

/// Beside "Specific location", when it can't be chosen.
const NO_SPECIFIC_LOCATION: &str =
    "Saved with the quick action, or taken from the node matched in the open graph, while its window is docked";

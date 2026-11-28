//! The quick action editor's inspector is drawn with these: its tab bar, the bar under it, and its sections, drawn
//! as a tree.

use eframe::egui::{self};

use crate::gui::help::info_icon;
use crate::theme::Colours;

/// Under its tab bar, what the inspector shows scrolls, if it's taller or wider than the room left.
pub(super) fn scrolled(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    // Both ways: a long name, as in a connection's "Else, swap to …", widens the content past the pane.
    let width = ui.available_width();
    egui::ScrollArea::both().id_salt("inspector").auto_shrink([false, false]).show(ui, |ui| {
        // The pane's width for what fills or wraps, as scrolling sideways leaves it unbounded.
        ui.set_max_width(width);
        egui::Frame::new().inner_margin(egui::Margin { left: 10, right: 12, top: 6, bottom: 10 }).show(ui, add);
    });
}

/// A pane's tab bar, as the app's docked panes have (egui_tiles' look, which the app keeps): on the bar's colour, the
/// `tabs` (each a title, and whether it can be closed), the one at `active` at the front. This returns a tab clicked,
/// or closed.
pub(super) fn tab_bar(ui: &mut egui::Ui, tabs: &[(egui::WidgetText, bool)], active: usize) -> Option<TabEvent> {
    let visuals = ui.visuals().clone();
    let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), TAB_BAR), egui::Sense::hover());
    ui.painter().rect_filled(bar, 0.0, tab_bar_colour(&visuals));
    let line = egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color);
    let mut event = None;
    let mut x = bar.left();
    let mut front = None;
    for (index, (title, closable)) in tabs.iter().enumerate() {
        let name = title.text().to_string();
        let galley = title.clone().into_galley(ui, Some(egui::TextWrapMode::Truncate), 180.0, egui::TextStyle::Button);
        // Room for a close button, as a docked pane's tab has, 4 points after the title.
        let close_room = if *closable { 4.0 + CLOSE } else { 0.0 };
        let tab = egui::Rect::from_min_size(
            egui::pos2(x, bar.top()),
            egui::vec2(galley.size().x + 16.0 + close_room, bar.height()),
        );
        x = tab.right();
        let id = ui.scope_id().with(("tab", index));
        let response = ui.interact(tab, id, egui::Sense::click());
        let is_active = index == active;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, is_active, &name));
        let painter = ui.painter();
        if is_active {
            painter.rect_filled(tab, 0.0, visuals.panel_fill);
            let outline = egui::Stroke::new(1.0, visuals.widgets.active.bg_fill);
            painter.line_segment([tab.left_bottom(), tab.left_top()], outline);
            painter.line_segment([tab.left_top(), tab.right_top()], outline);
            painter.line_segment([tab.right_top(), tab.right_bottom()], outline);
            front = Some(tab);
        }
        let ink =
            if is_active { visuals.widgets.active.text_color() } else { visuals.widgets.noninteractive.text_color() };
        let at = egui::pos2(tab.left() + 8.0, tab.center().y - galley.size().y / 2.0);
        painter.galley(at, galley, ink);
        if response.clicked() {
            event = Some(TabEvent::Clicked(index));
        }
        // The close button, a cross, as egui_tiles draws a docked pane's.
        if *closable {
            let button = egui::Align2::RIGHT_CENTER
                .align_size_within_rect(egui::Vec2::splat(CLOSE), tab.shrink2(egui::vec2(8.0, 0.0)));
            let response = ui.interact(button, id.with("close"), egui::Sense::click());
            let label = format!("Close {name}");
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
            let look = ui.style().interact(&response);
            let cross = button.shrink(2.0).expand(look.expansion);
            ui.painter().line_segment([cross.left_top(), cross.right_bottom()], look.fg_stroke);
            ui.painter().line_segment([cross.right_top(), cross.left_bottom()], look.fg_stroke);
            if response.clicked() {
                event = Some(TabEvent::Closed);
            }
        }
    }
    // The line under the bar, broken by the tab at the front.
    match front {
        Some(tab) => {
            ui.painter().hline(bar.left()..=tab.left(), bar.bottom() - 0.5, line);
            ui.painter().hline(tab.right()..=bar.right(), bar.bottom() - 0.5, line);
        }
        None => {
            ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, line);
        }
    }
    event
}

/// A tab bar's tab clicked (by index), or its closable tab closed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TabEvent {
    Clicked(usize),
    Closed,
}

/// A tab's close button is this big, as a docked pane's is.
const CLOSE: f32 = 12.0;

/// The colour of a tab bar, as egui_tiles has it for the app's docked panes.
fn tab_bar_colour(visuals: &egui::Visuals) -> egui::Color32 {
    if visuals.dark_mode {
        visuals.extreme_bg_color
    } else {
        (egui::Rgba::from(visuals.panel_fill) * egui::Rgba::from_gray(0.8)).into()
    }
}

/// A tab bar's this tall, as the docked panes' are.
const TAB_BAR: f32 = 24.0;

/// Under the inspector's tab bar, what it shows of a connection, or of several nodes, before its options: inset, with
/// a line under it, as a node's window has under its heading.
pub(super) fn under_bar<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let shown = egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    let rect = shown.response.rect;
    let line = egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
    ui.painter().hline(rect.x_range(), rect.bottom(), line);
    shown.inner
}

// The inspector's sections are drawn as a tree: each section's line runs from its title down to its last row, with a
// stub out to each row, and a dot where a section within it branches off. Rows say where they are (`leaf`) to the
// section they're in, kept on this stack while it's drawn.
thread_local! {
    static TREE: std::cell::RefCell<Vec<Vec<(egui::Rect, bool)>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A row of a section (an option, say) says where it is with this, for its stub from the section's line.
pub(super) fn leaf(rect: egui::Rect) {
    branch_at(rect, false);
}

fn branch_at(rect: egui::Rect, heading: bool) {
    TREE.with(|tree| {
        if let Some(rows) = tree.borrow_mut().last_mut() {
            rows.push((rect, heading));
        }
    });
}

/// What `add` adds, indented, and the rows (and sections' titles, marked) it says are in it.
fn rows<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> (egui::Rect, Vec<(egui::Rect, bool)>, R) {
    TREE.with(|tree| tree.borrow_mut().push(Vec::new()));
    let inner = ui.horizontal_top(|ui| {
        ui.add_space(14.0);
        ui.vertical(add).inner
    });
    let rows = TREE.with(|tree| tree.borrow_mut().pop()).unwrap_or_default();
    (inner.response.rect, rows, inner.inner)
}

/// A section's line, at `x`, from `top` to its last row (or, with none, the bottom of what's in it), a stub to each
/// row, and a dot where a section branches off.
fn paint_tree(ui: &egui::Ui, x: f32, top: f32, area: egui::Rect, rows: &[(egui::Rect, bool)], colours: &Colours) {
    let colour = colours.text_secondary.gamma_multiply(0.5);
    let stroke = egui::Stroke::new(1.5, colour);
    let painter = ui.painter();
    // The line ends at its last row, even with more nested under that row (which has a line of its own).
    let bottom = rows.last().map_or(area.bottom() - 4.0, |(rect, _)| rect.center().y);
    painter.line_segment([egui::pos2(x, top), egui::pos2(x, bottom)], stroke);
    for (rect, heading) in rows {
        let y = rect.center().y;
        painter.line_segment([egui::pos2(x, y), egui::pos2(rect.left() - 3.0, y)], stroke);
        if *heading {
            painter.circle_filled(egui::pos2(x, y), 3.0, colour);
        }
    }
}

/// A section of the inspector: its title, in bold, and under it what's in it, indented, in the tree (see `TREE`).
pub(super) fn section<R>(ui: &mut egui::Ui, title: &str, colours: &Colours, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    section_with_info(ui, title, None, colours, add)
}

/// A section (see `section`) with an ⓘ beside its title, for what isn't plain from what's in it.
pub(super) fn section_with_info<R>(
    ui: &mut egui::Ui,
    title: &str,
    info: Option<&str>,
    colours: &Colours,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.add_space(4.0);
    let heading = match info {
        Some(info) => {
            ui.horizontal(|ui| {
                let heading = bold(ui, title, colours.text_primary);
                info_icon(ui, info);
                heading
            })
            .inner
        }
        None => bold(ui, title, colours.text_primary),
    };
    branch_at(heading, true);
    let (area, rows, inner) = rows(ui, add);
    paint_tree(ui, heading.left() + 4.5, heading.bottom() + 1.0, area, &rows, colours);
    inner
}

/// What follows from an option (the settings to apply, once applying them's chosen, say), indented under it, its
/// rows joined to a line down from the option's button.
pub(super) fn nested<R>(
    ui: &mut egui::Ui,
    option: egui::Rect,
    colours: &Colours,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let (area, rows, inner) = rows(ui, add);
    let x = option.left() + ui.spacing().icon_width / 2.0;
    paint_tree(ui, x, option.bottom(), area, &rows, colours);
    inner
}

/// Sections that are one choice (if this, do one thing; else, if that, another) branch off one line down the left,
/// from the first to the last.
pub(super) fn if_else(ui: &mut egui::Ui, colours: &Colours, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    let (area, rows, ()) = rows(ui, add);
    let top = rows.first().map_or(area.top(), |(rect, _)| rect.center().y);
    paint_tree(ui, area.left() + 4.5, top, area, &rows, colours);
}

/// The app's fonts have no bold, so a title's drawn twice, a fraction of a pixel apart, to look it.
pub(super) fn bold(ui: &mut egui::Ui, text: &str, colour: egui::Color32) -> egui::Rect {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, colour);
    let (rect, response) = ui.allocate_exact_size(galley.size() + egui::vec2(0.6, 0.0), egui::Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().galley(rect.min, galley.clone(), colour);
    ui.painter().galley(rect.min + egui::vec2(0.6, 0.0), galley, colour);
    rect
}

/// A choice in the inspector, as a row of its section (see `leaf`).
pub(super) fn radio<T: PartialEq>(ui: &mut egui::Ui, current: &mut T, choice: T, text: &str) -> egui::Rect {
    let rect = ui.radio_value(current, choice, text).rect;
    leaf(rect);
    rect
}

/// The source marks are drawn this big.
const SOURCE: f32 = 12.0;

/// The marks for where a value comes from, in `rect`: an orange square outline for as saved in the quick action, a
/// green dot for as in the open graph (the graph open in the app, which the editor calls that, and only that), one
/// inside the other for both, and a faint dash for neither.
fn paint_source(painter: &egui::Painter, rect: egui::Rect, saved: bool, live: bool, colours: &Colours) {
    let square = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(SOURCE - 2.0));
    if saved {
        painter.rect_stroke(square, 1.0, egui::Stroke::new(1.5, colours.warning), egui::StrokeKind::Inside);
    }
    if live {
        painter.circle_filled(rect.center(), if saved { 2.5 } else { 3.5 }, colours.success);
    }
    if !saved && !live {
        let y = rect.center().y;
        painter.hline(square.x_range().shrink(2.0), y, egui::Stroke::new(1.0, colours.text_secondary));
    }
}

/// Beside a value the quick action keeps that comes from the graph (a node's settings, where its window is, the base
/// directory's mode), where `chosen` comes from: as `saved` in the quick action's file (none for a new one), as `live`
/// in the open graph, both, or neither (see `paint_source`). Hovered, it gives the key to both marks; clicked, it
/// switches to the other of the two, if there is one, which this gives.
pub(super) fn source<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    chosen: &T,
    saved: Option<&T>,
    live: Option<&T>,
    colours: &Colours,
) -> Option<T> {
    let mark = Mark::of(chosen, saved, live);
    let (is_saved, is_live) = (mark.saved, mark.live);
    let other = match (is_saved, is_live) {
        (true, _) => live.filter(|live| *live != chosen),
        (false, true) => saved,
        (false, false) => saved.or(live),
    };
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(SOURCE + 2.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Saved or in the open graph"));
    paint_source(ui.painter(), rect, is_saved, is_live, colours);
    // What's to know: what clicking adopts from the open graph, or why there's nothing to adopt. (That clicking it
    // again goes back to as saved is left to be found.)
    let switch = match (other.is_some(), saved == other) {
        (true, false) => Some("Click to adopt the open graph's setting"),
        (true, true) => None,
        (false, _) if is_saved && is_live => Some("The open graph matches the saved quick action"),
        (false, _) if is_live => Some("Not saved in the quick action yet"),
        (false, _) => Some("Not in the open graph"),
    };
    let response = response.on_hover_ui(|ui| {
        for (saved, live, text) in
            [(true, false, "As saved in the quick action"), (false, true, "As in the open graph")]
        {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(SOURCE + 2.0), egui::Sense::hover());
                paint_source(ui.painter(), rect, saved, live, colours);
                ui.label(text);
            });
        }
        if let Some(switch) = switch {
            ui.label(egui::RichText::new(switch).weak());
        }
    });
    if response.hovered() && other.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked().then_some(other).flatten().cloned()
}

/// Where a value the quick action keeps comes from (see `source`): as saved, as in the open graph, and whether the
/// open graph has one to adopt (one, and not this).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Mark {
    pub saved: bool,
    pub live: bool,
    pub adoptable: bool,
}

impl Mark {
    pub fn of<T: PartialEq>(chosen: &T, saved: Option<&T>, live: Option<&T>) -> Mark {
        let is_live = live == Some(chosen);
        Mark { saved: saved == Some(chosen), live: is_live, adoptable: live.is_some() && !is_live }
    }
}

/// In a choice's help, for the values it keeps that come from the graph (`marks`): if the open graph has any to adopt,
/// that they can't be edited here, but those marks (as they're drawn beside them) can be clicked to adopt them.
pub(super) fn adopt_help(ui: &mut egui::Ui, marks: &[Mark], colours: &Colours) {
    let adoptable: Vec<&Mark> = marks.iter().filter(|mark| mark.adoptable).collect();
    if adoptable.is_empty() {
        return;
    }
    let setting = if adoptable.len() == 1 { "setting" } else { "settings" };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(format!("The {setting} can't be edited here, but click"));
        for mark in adoptable {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(SOURCE + 2.0), egui::Sense::hover());
            paint_source(ui.painter(), rect, mark.saved, mark.live, colours);
        }
        ui.label(format!("to adopt the open graph's {setting}."));
    });
}

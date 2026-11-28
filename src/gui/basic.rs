//! The basic view, the home pane's first mode, for people who'd rather not work with the graph: the program's version
//! as a title, with a link to the About window; while the graph's empty, the recent files, and otherwise the components
//! shown in it (viewers, unless set otherwise: see `NodeEntry::shown_in_basic`), large, to open their windows (beside
//! it); and the quick actions that apply to the graph, in grey (blue is for processing), with a link to manage them in
//! advanced mode (or when there are none, with one to build a graph in advanced mode instead). Disabled components are
//! faded, as on the graph. The graph is in a pane of its own in advanced mode (the toolbar's graph button).

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{self, Color32, CornerRadius, Rect, RichText, Sense, Stroke};

use super::Event;
use super::actions::Action;
use super::icons::Icon;
use super::quick_actions::Entry;
use super::style;
use crate::engine::{Category, EdgeTypesEnum, Graph, NodeId, NodesEnum, Resolved};
use crate::theme::Colours;

/// The theme's picture is at most this big, in points, and at most this much of the pane's width or height.
const IMAGE_SIZE: f32 = 360.0;
const IMAGE_SHARE: f32 = 0.7;

/// The picture's left out while the cards cover this much of it, or more.
const IMAGE_MOST_COVERED: f32 = 0.2;

/// The theme's picture goes in the `pane`'s bottom-right corner, in the place kept for it (`behind`, kept before the
/// cards were drawn, so it's behind them), unless the `cards` cover too much of it.
fn corner_image(ui: &egui::Ui, png: &'static [u8], pane: Rect, cards: &[Rect], behind: egui::layers::ShapeIdx) {
    // Each theme's picture is a texture of its own, named by where it is.
    let name = format!("home image {:p}", png.as_ptr());
    let Some(texture) = super::dialog::texture(ui.ctx(), &name, png) else { return };
    let side = IMAGE_SIZE.min(pane.width() * IMAGE_SHARE).min(pane.height() * IMAGE_SHARE);
    let aspect = texture.aspect_ratio();
    let rect = Rect::from_min_max(pane.max - egui::vec2(side * aspect, side), pane.max);
    // The cards don't overlap each other, so what they cover adds up.
    let covered: f32 =
        cards.iter().map(|card| card.intersect(rect)).filter(|r| r.is_positive()).map(|r| r.area()).sum();
    if covered >= IMAGE_MOST_COVERED * rect.area() {
        return;
    }
    let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    ui.painter().set(behind, egui::Shape::image(texture.id(), rect, uv, Color32::WHITE));
}

/// The cards are at most this wide.
const WIDTH: f32 = 560.0;
/// A disabled component's card is this opaque: as faded as a disabled node on the graph.
const DISABLED_OPACITY: f32 = 0.35;

#[allow(clippy::too_many_arguments)]
pub fn show<N: NodesEnum>(
    ui: &mut egui::Ui,
    graph: &Graph<N>,
    resolved: &Resolved<N::Edges>,
    colours: &Colours,
    quick_actions: &[Entry<N>],
    // Those offered, by index (see `App::offered`).
    offered: &[usize],
    open_windows: &HashSet<NodeId>,
    recent: &[PathBuf],
    locked: bool,
    // In advanced mode, the quick actions can be managed from here, and the graph's in a pane of its own.
    advanced: bool,
    // The theme's picture, for the pane's corner (see `Theme::home_image`).
    image: Option<&'static [u8]>,
    events: &mut Vec<Event>,
) {
    // The picture's drawn behind the cards, once it's known where they are.
    let behind = ui.painter().add(egui::Shape::Noop);
    let pane = ui.max_rect();
    let mut cards = Vec::new();
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 16)).show(ui, |ui| {
            ui.set_max_width(WIDTH.min(ui.available_width()));
            ui.label(RichText::new(crate::full_version()).size(26.0).color(colours.text_primary));
            if ui.link(RichText::new("About").size(12.0)).clicked() {
                events.push(Event::Perform(Action::About, None));
            }
            ui.add_space(18.0);
            let empty = graph.iter().next().is_none();
            if empty && !recent.is_empty() {
                ui.label(RichText::new("Recent files").size(22.0).color(colours.text_primary));
                ui.add_space(8.0);
                for (index, path) in recent.iter().enumerate() {
                    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(14.0), Sense::hover());
                        Icon::New.paint(ui.painter(), rect, colours.text_secondary, true);
                        let link = ui.link(name).on_hover_text(path.display().to_string());
                        if link.clicked() {
                            events.push(Event::Perform(Action::OpenRecent(index), None));
                        }
                    });
                }
                ui.add_space(18.0);
            }
            if !empty {
                ui.label(RichText::new("Components").size(22.0).color(colours.text_primary));
                ui.add_space(8.0);
                let mut views: Vec<(NodeId, &str, Category)> = graph
                    .iter()
                    .filter(|(_, e)| e.shown_in_basic())
                    .map(|(id, e)| (id, e.label.as_str(), e.node.info().category))
                    .collect();
                views.sort_by_key(|(id, label, _)| (graph.get(*id).map(|e| e.pos[1] as i64), *label));
                if views.is_empty() {
                    ui.label(
                        RichText::new("None yet: add some with a quick action below.").color(colours.text_secondary),
                    );
                }
                for (id, label, category) in views {
                    let open = open_windows.contains(&id);
                    let detail = resolved.get(&id).map(|state| {
                        let connected: Vec<String> = state
                            .inputs
                            .iter()
                            .zip(&state.input_streams)
                            .filter_map(|(input, stream)| {
                                let summary = EdgeTypesEnum::summary(stream.as_ref()?);
                                Some(if summary.is_empty() {
                                    input.name().to_string()
                                } else {
                                    format!("{}: {summary}", input.name())
                                })
                            })
                            .collect();
                        if !connected.is_empty() {
                            return Some(connected.join(" · "));
                        }
                        // A source has nothing to connect: what it gives is what's worth saying.
                        let outputs = state.outputs.iter().filter_map(|output| {
                            let summary = EdgeTypesEnum::summary(output.stream().as_ref()?);
                            Some(format!("{}: {summary}", output.name()))
                        });
                        state.inputs.is_empty().then(|| outputs.collect::<Vec<_>>().join(" · "))
                    });
                    let disabled = graph.get(id).is_some_and(|e| e.disabled);
                    let (detail, detail_colour) = match detail.flatten() {
                        _ if disabled => ("Disabled".to_owned(), colours.text_secondary),
                        Some(detail) => (detail, colours.text_secondary),
                        None => ("Nothing connected yet".to_owned(), colours.warning),
                    };
                    let colour = style::category_colour(category);
                    // Faded, as on the graph.
                    let card = ui
                        .scope(|ui| {
                            if disabled {
                                ui.multiply_opacity(DISABLED_OPACITY);
                            }
                            card(ui, colours, colour, label, &detail, detail_colour)
                        })
                        .inner;
                    cards.push(card.rect);
                    let tip = if open { "Its window's open" } else { "Open its window beside this view" };
                    let card = card.on_hover_text(format!("{tip} (right-click to hide this node from here)"));
                    if card.clicked() {
                        events.push(Event::OpenWindow(id, Some(crate::layout::Pane::Home)));
                    }
                    card.context_menu(|ui| {
                        if ui.button("Hide from the basic view").clicked() {
                            events.push(Event::ShowInBasic(id, false));
                        }
                    });
                    ui.add_space(6.0);
                }

                ui.add_space(18.0);
            }
            ui.label(RichText::new("Quick actions").size(22.0).color(colours.text_primary));
            // In advanced mode, or with none to offer, they can be managed (made, changed, imported) from here.
            let none = quick_actions.is_empty();
            if (advanced || none) && ui.link(RichText::new("Manage quick actions").size(12.0)).clicked() {
                events.push(Event::ManageQuickActions);
            }
            ui.add_space(8.0);
            if none {
                ui.label(RichText::new("There are no quick actions yet.").color(colours.text_secondary));
                if advanced {
                    let text = "Use the graph tab to build the graph, and configure it.";
                    ui.label(RichText::new(text).color(colours.text_secondary));
                } else if ui.link("Build a graph from scratch, in advanced mode").clicked() {
                    events.push(Event::Perform(Action::Advanced, None));
                }
                return;
            }
            let offered: Vec<(usize, &Entry<N>)> =
                offered.iter().filter_map(|&i| Some((i, quick_actions.get(i)?))).collect();
            if offered.is_empty() {
                ui.label(RichText::new("Nothing to add: the graph does all of these.").color(colours.text_secondary));
            }
            for (index, Entry { action, .. }) in offered {
                ui.add_enabled_ui(!locked, |ui| {
                    let card = card(
                        ui,
                        colours,
                        colours.text_secondary,
                        &action.name,
                        &action.description,
                        colours.text_secondary,
                    );
                    cards.push(card.rect);
                    if card.on_disabled_hover_text("Not while recording").clicked() {
                        events.push(Event::QuickAction(index));
                    }
                });
                ui.add_space(6.0);
            }
        });
    });
    if let Some(png) = image {
        corner_image(ui, png, pane, &cards, behind);
    }
}

/// The basic view shows each component as a large, clickable card: a stripe of `colour` at the left, a title and a line
/// of detail.
fn card(
    ui: &mut egui::Ui,
    colours: &Colours,
    colour: Color32,
    title: &str,
    detail: &str,
    detail_colour: Color32,
) -> egui::Response {
    let enabled = ui.is_enabled();
    let width = ui.available_width();
    let response = egui::Frame::new()
        .fill(colours.surface_raised)
        .stroke(Stroke::new(1.0, colours.border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin { left: 18, right: 14, top: 12, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(width - 34.0);
            let ink = if enabled { colours.text_primary } else { colours.text_disabled };
            ui.label(RichText::new(title).size(17.0).color(ink));
            ui.label(RichText::new(detail).size(12.0).color(detail_colour));
        })
        .response;
    let response = ui.interact(response.rect, response.id.with("card"), Sense::click());
    let painter = ui.painter();
    let stripe = egui::Rect::from_min_size(response.rect.min, egui::vec2(5.0, response.rect.height()));
    painter.rect_filled(stripe, CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, colour);
    if response.hovered() && enabled {
        painter.rect_stroke(response.rect, 6.0, Stroke::new(1.5, colours.accent), egui::StrokeKind::Inside);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, title));
    response
}

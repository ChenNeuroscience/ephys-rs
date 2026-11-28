//! The quick action editor: a quick action's nodes and edges on a canvas, and beside it, the inspector.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

use eframe::egui::{self, RichText};

use crate::annotation::{Annotations, AnnotationsEnum};
use crate::base_directory::BaseDirectories;
use crate::engine::{Edge, Graph, NodeId, NodesEnum};
use crate::gui::canvas::{Canvas, Selection};
use crate::gui::dialog;
use crate::gui::help::{info_icon, info_icon_with, regex_cheat_sheet};
use crate::gui::icons::Icon;
use crate::gui::style;
use crate::gui::toolbar;
use crate::layout::{Layout, Pane};
use crate::quick_action::{
    ANY_LABEL, ApplyBaseDirectory, EdgeRule, EnableOrDisable, Exact, IfFree, IfHomeClosed, IfNotFound, IfOccupied,
    IfWindowClosed, IfWindowOpen, Placement, QuickAction, Rule, Settings,
};
use crate::theme::Colours;

use super::compare::Comparison;
use super::placement::{Sources, window_ui};
use super::widgets::*;

/// While a quick action's being changed, the app keeps it here: the quick action, with its nodes and edges as a graph
/// of their own, on a canvas, each node's rule and each edge's mode beside it.
pub struct Editor<N> {
    /// The quick action, but for its nodes and edges (see `action`).
    action: QuickAction<N>,
    /// The quick action as saved in its file, for what's kept in it as saved (see `widgets::source`): none for a new
    /// one, which hasn't been saved.
    saved: Option<QuickAction<N>>,
    /// The base directory mode last chosen, and where each node's window was last chosen to go exactly, kept while
    /// another choice is made (see `placement::Sources`).
    remembered_mode: Option<String>,
    remembered_spots: BTreeMap<NodeId, Exact>,
    /// The file it's saved to: none for a new one.
    pub file: Option<PathBuf>,
    graph: Graph<N>,
    rules: BTreeMap<NodeId, Rule>,
    edge_rules: Vec<(Edge, EdgeRule)>,
    canvas: Canvas,
    selection: Selection,
    /// The inspector's "Quick action" tab's in front, with something selected (whose tab's behind it).
    on_quick_action_tab: bool,
    /// What was selected last frame, so something newly selected brings its tab to the front.
    last_selected: (BTreeSet<NodeId>, Option<Edge>),
    /// The inspector's width, once its divider's been dragged (until then, a third of the editor's).
    inspector_width: Option<f32>,
    /// Where the inspector's divider was last drawn, for tests to drag it.
    #[cfg(test)]
    divider: egui::Pos2,
}

/// Each frame, the editor says what came of it.
pub enum Outcome {
    Open,
    Cancelled,
    Save,
}

/// The editor's canvas draws, under each node, what the quick action does with it (coloured for what happens if it isn't
/// found), and each edge in a colour for its mode. Its menus change them, or delete what they're on (with `deleting`,
/// done once the canvas is drawn).
struct Marks<'a> {
    rules: &'a mut BTreeMap<NodeId, Rule>,
    edge_rules: &'a mut Vec<(Edge, EdgeRule)>,
    deleting: Deleting,
    /// How many settings each node has, for saying how many of them are applied.
    setting_counts: BTreeMap<NodeId, usize>,
    colours: &'a Colours,
}

impl crate::gui::canvas::Extras for Marks<'_> {
    fn app_graph(&self) -> bool {
        false
    }

    fn rewiring(&self) -> bool {
        false
    }

    fn node_badge(&self, id: NodeId) -> Option<(String, egui::Color32)> {
        let rule = self.rules.get(&id).cloned().unwrap_or_default();
        let colour = match rule.if_not_found {
            IfNotFound::DontOffer => self.colours.accent,
            IfNotFound::Create => self.colours.success,
            IfNotFound::DoNothing => self.colours.text_secondary,
        };
        // In the inspector's words, leaving out what does nothing (but for what happens if it isn't found).
        let mut lines = Vec::new();
        let mut if_found = Vec::new();
        match rule.if_found.enable_or_disable {
            EnableOrDisable::Enable => if_found.push("enable".to_string()),
            EnableOrDisable::Disable => if_found.push("disable".to_string()),
            EnableOrDisable::DoNothing => {}
        }
        if let Settings::Apply(names) = &rule.if_found.settings
            && !names.is_empty()
        {
            let of = self.setting_counts.get(&id).copied().unwrap_or(names.len());
            if_found.push(format!("apply {}/{of} settings", names.len()));
        }
        if !if_found.is_empty() {
            lines.push(format!("If found: {}", if_found.join(", ")));
        }
        let otherwise = match rule.if_not_found {
            IfNotFound::Create => "create the node",
            IfNotFound::DontOffer => "don't offer the quick action",
            IfNotFound::DoNothing => "do nothing",
        };
        // "Else" follows an "If found"; on its own, it says its case.
        let case = if lines.is_empty() { "If not found" } else { "Else" };
        lines.push(format!("{case}: {otherwise}"));
        let mut window = Vec::new();
        if rule.if_window_open == IfWindowOpen::Close {
            window.push("close it if open");
        }
        if rule.if_window_closed != IfWindowClosed::DoNothing {
            window.push("open it if not");
        }
        if !window.is_empty() {
            lines.push(format!("Window: {}", window.join(", ")));
        }
        Some((lines.join("\n"), colour))
    }

    fn edge_colour(&self, edge: &Edge) -> Option<egui::Color32> {
        let rule = edge_rule(self.edge_rules, *edge);
        if rule.if_occupied == IfOccupied::Swap { Some(self.colours.warning) } else { None }
    }

    fn node_menu(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let rule = self.rules.entry(id).or_default();
        ui.weak("If not found");
        for choice in IfNotFound::ALL {
            ui.radio_value(&mut rule.if_not_found, choice, choice.choice());
        }
        ui.separator();
        if ui.button("Delete from the quick action").clicked() {
            self.deleting.nodes.push(id);
            ui.close();
        }
    }

    fn edge_menu(&mut self, ui: &mut egui::Ui, edge: Edge) {
        let mut rule = edge_rule(self.edge_rules, edge);
        ui.radio_value(&mut rule.if_free, IfFree::DoNothing, "If free: do nothing");
        ui.radio_value(&mut rule.if_free, IfFree::Connect, "If free: connect");
        ui.separator();
        ui.radio_value(&mut rule.if_occupied, IfOccupied::DoNothing, "If occupied: do nothing");
        ui.radio_value(&mut rule.if_occupied, IfOccupied::Swap, "If occupied: swap");
        set_edge_rule(self.edge_rules, edge, rule);
        ui.separator();
        if ui.button("Delete from the quick action").clicked() {
            self.deleting.edges.push(edge);
            ui.close();
        }
    }
}

/// What's to be deleted from the quick action: nodes (with their connections), and connections.
#[derive(Default)]
struct Deleting {
    nodes: Vec<NodeId>,
    edges: Vec<Edge>,
}

fn edge_rule(rules: &[(Edge, EdgeRule)], edge: Edge) -> EdgeRule {
    rules.iter().find(|(e, _)| *e == edge).map_or(EdgeRule::default(), |(_, rule)| *rule)
}

fn set_edge_rule(rules: &mut Vec<(Edge, EdgeRule)>, edge: Edge, rule: EdgeRule) {
    rules.retain(|(e, _)| *e != edge);
    if rule != EdgeRule::default() {
        rules.push((edge, rule));
    }
}

/// The inspector, beside the canvas, is a third of the editor's width, and can be dragged as wide as half of it, or as
/// narrow as this.
const INSPECTOR: f32 = 330.0;

/// The editor's title bar links to the user guide's help on quick actions, as the repository has it.
const HELP: &str =
    "https://github.com/ChenNeuroscience/ephys-rs/blob/main/docs/user/basic-mode.md#your-own-quick-actions";

/// The inspector's divider can be grabbed this far either side of it.
const GRAB: f32 = 4.0;

impl<N: NodesEnum> Editor<N> {
    pub fn new(action: QuickAction<N>, file: Option<PathBuf>, colours: &'static Colours) -> Self {
        let (graph, edge_rules) = action.graph();
        let rules = action.roles.iter().map(|r| (r.id, r.rule.clone())).collect();
        let mut canvas = Canvas::new(colours);
        canvas.legend_open = false;
        canvas.id_salt = Some(egui::Id::unique("quick action canvas"));
        Editor {
            saved: file.is_some().then(|| action.clone()),
            action,
            remembered_mode: None,
            remembered_spots: BTreeMap::new(),
            file,
            graph,
            rules,
            edge_rules,
            canvas,
            selection: Selection::default(),
            on_quick_action_tab: false,
            inspector_width: None,
            #[cfg(test)]
            divider: egui::Pos2::ZERO,
            last_selected: Default::default(),
        }
    }

    /// The quick action as it is now.
    pub fn action(&self) -> QuickAction<N> {
        let mut action = self.action.clone();
        action.set_graph(&self.graph, &self.rules, &self.edge_rules);
        action
    }

    #[cfg(test)]
    pub fn name(&self) -> &str {
        &self.action.name
    }

    /// Tests find a node of the quick action by its label with this.
    #[cfg(test)]
    pub fn role_named(&self, label: &str) -> NodeId {
        self.graph.iter().find(|(_, e)| e.label == label).map(|(id, _)| id).unwrap()
    }

    /// Tests drag the inspector's divider from here.
    #[cfg(test)]
    pub fn divider(&self) -> egui::Pos2 {
        self.divider
    }

    /// Tests see how wide the inspector is with this, once its divider's been dragged.
    #[cfg(test)]
    pub fn inspector_width(&self) -> Option<f32> {
        self.inspector_width
    }

    /// Tests rename a node of the quick action with this.
    #[cfg(test)]
    pub fn relabel(&mut self, id: NodeId, label: &str) {
        if let Some(entry) = self.graph.get_mut(id) {
            entry.label = label.to_string();
        }
    }

    /// Tests select a node of the quick action with this.
    #[cfg(test)]
    pub fn select(&mut self, id: NodeId) {
        self.selection.only(id);
    }

    /// Tests select several nodes of the quick action with this.
    #[cfg(test)]
    pub fn select_all_of(&mut self, ids: &[NodeId]) {
        self.selection.clear();
        self.selection.nodes.extend(ids);
    }

    /// Tests check whether the quick action has a node with this.
    #[cfg(test)]
    pub fn has(&self, id: NodeId) -> bool {
        self.graph.contains(id)
    }

    /// Tests select an edge of the quick action, into `to`, with this.
    #[cfg(test)]
    pub fn select_edge_into(&mut self, to: NodeId) {
        self.selection.clear();
        self.selection.edge = self.graph.edges().iter().find(|e| e.to.node == to).copied();
    }

    /// The editor takes most of the app's window, as a modal: the canvas on the left, and on the right, what's
    /// selected (a node, an edge) or, with nothing selected, the quick action itself. `graph` is the app's, which
    /// the quick action would be done on.
    pub fn show<A: AnnotationsEnum>(
        &mut self,
        ctx: &egui::Context,
        graph: &Graph<N>,
        layout: &Layout,
        base_directories: &BaseDirectories,
        colours: &'static Colours,
    ) -> Outcome {
        let mut outcome = Outcome::Open;
        // Delete (or Backspace), while nothing's being typed, deletes what's selected.
        let delete = |i: &mut egui::InputState| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)
        };
        if !ctx.egui_wants_keyboard_input() && ctx.input_mut(delete) {
            let nodes: Vec<NodeId> = self.selection.nodes.iter().copied().collect();
            let edges: Vec<Edge> = self.selection.edge.into_iter().collect();
            self.delete(&nodes, &edges);
        }
        let found = self.action().find(graph);
        let screen = ctx.content_rect();
        let width = (screen.width() * 0.92).max(700.0);
        // Room for the title bar and the footer, which are about this tall together.
        let height = (screen.height() * 0.92 - 162.0).max(300.0);
        let named = !self.action.name.trim().is_empty();
        // A quick action not saved yet is new.
        let title = if self.file.is_some() { "Edit Quick Action" } else { "New Quick Action" };
        let body = |ui: &mut egui::Ui| {
            let size = egui::vec2(ui.available_width(), height);
            ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.set_height(height);
                // The canvas, a divider and the inspector fill the width exactly (any wider, and the dialog grows
                // past its title bar and footer), edge to edge, so nothing's spaced between them.
                let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 0.0);
                let widest = (size.x / 2.0).max(INSPECTOR);
                let inspector = self.inspector_width.unwrap_or(size.x / 3.0).clamp(INSPECTOR, widest);
                let canvas_size = egui::vec2(size.x - inspector - 1.0, height);
                ui.allocate_ui(canvas_size, |ui| {
                    ui.set_min_size(canvas_size);
                    ui.set_max_size(canvas_size);
                    self.canvas_ui::<A>(ui, colours);
                });
                // The divider, as the dialog has above and below its body, dragged to make the inspector wider or
                // narrower.
                let (divider, _) = ui.allocate_exact_size(egui::vec2(1.0, height), egui::Sense::hover());
                let grab = divider.expand2(egui::vec2(GRAB, 0.0));
                #[cfg(test)]
                {
                    self.divider = divider.center();
                }
                let dragged = ui.interact(grab, ui.scope_id().with("inspector divider"), egui::Sense::drag());
                let dragging = dragged.hovered() || dragged.dragged();
                if dragging {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if dragged.dragged() {
                    let width = (inspector - dragged.drag_delta().x).clamp(INSPECTOR, widest);
                    self.inspector_width = Some(width);
                }
                let line = if dragging { colours.accent } else { colours.divider };
                ui.painter().vline(divider.center().x, divider.y_range(), (1.0, line));
                let inner = egui::vec2(inspector, height);
                egui::Frame::new().fill(ui.visuals().panel_fill).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = spacing;
                    ui.set_min_size(inner);
                    ui.set_max_size(inner);
                    ui.vertical(|ui| self.inspector(ui, graph, layout, &found, base_directories, colours));
                });
            });
        };
        let footer = |ui: &mut egui::Ui| {
            let (save, cancel) = dialog::at_right(ui, |ui| {
                let save = ui.add_enabled(named, egui::Button::new("Save")).clicked();
                (save, ui.button("Cancel").clicked())
            });
            if save {
                outcome = Outcome::Save;
            } else if cancel {
                outcome = Outcome::Cancelled;
            }
        };
        let closed = dialog::show_edge_to_edge(ctx, title, HELP, width, colours, body, footer);
        if closed && matches!(outcome, Outcome::Open) {
            outcome = Outcome::Cancelled;
        }
        outcome
    }

    fn canvas_ui<A: AnnotationsEnum>(&mut self, ui: &mut egui::Ui, colours: &Colours) {
        let resolved = self.graph.resolve();
        let mut annotations = Annotations::<A>::default();
        let mut events = Vec::new();
        let setting_counts = (self.graph.iter())
            .map(|(id, entry)| {
                let settings = serde_json::to_value(&entry.node).ok().and_then(|v| v.get("settings").cloned());
                (id, settings.as_ref().and_then(|s| s.as_object()).map_or(0, |o| o.len()))
            })
            .collect();
        let deleting = Deleting::default();
        let mut marks =
            Marks { rules: &mut self.rules, edge_rules: &mut self.edge_rules, deleting, setting_counts, colours };
        self.canvas.show(
            ui,
            &mut self.graph,
            &mut annotations,
            &resolved,
            &mut self.selection,
            &HashSet::new(),
            &mut events,
            &mut marks,
        );
        let deleting = marks.deleting;
        self.delete(&deleting.nodes, &deleting.edges);
    }

    /// Deleting takes nodes (with their connections) and connections out of the quick action.
    fn delete(&mut self, nodes: &[NodeId], edges: &[Edge]) {
        if nodes.is_empty() && edges.is_empty() {
            return;
        }
        for edge in edges {
            self.graph.disconnect(*edge);
        }
        for id in nodes {
            self.graph.remove(*id);
            self.rules.remove(id);
        }
        let graph = &self.graph;
        self.edge_rules.retain(|(edge, _)| graph.edges().contains(edge));
        self.selection.clear();
    }

    fn inspector(
        &mut self,
        ui: &mut egui::Ui,
        graph: &Graph<N>,
        layout: &Layout,
        found: &Result<BTreeMap<NodeId, NodeId>, String>,
        base_directories: &BaseDirectories,
        colours: &Colours,
    ) {
        // Something newly selected brings its tab to the front.
        let selected = (self.selection.nodes.clone(), self.selection.edge);
        if selected != self.last_selected {
            self.last_selected = selected;
            self.on_quick_action_tab = false;
        }
        let what = self.selected();
        let showing = what.is_some() && !self.on_quick_action_tab;
        let mut tabs = vec![(egui::WidgetText::from("Quick action"), false)];
        if let Some(what) = &what {
            tabs.push((what.clone(), true));
        }
        let tab = tab_bar(ui, &tabs, usize::from(showing));
        match tab {
            Some(TabEvent::Clicked(index)) => self.on_quick_action_tab = index == 0,
            Some(TabEvent::Closed) => {
                self.selection.clear();
                return;
            }
            None => {}
        }
        if let Some(what) = what.as_ref().filter(|_| !self.on_quick_action_tab) {
            // The delete button, at the top of the pane, as a node's window has its buttons.
            let what = what.text().trim().to_string();
            let clicked = egui::Frame::new()
                .inner_margin(egui::Margin { left: 10, right: 10, top: 6, bottom: 0 })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let tip = format!("Delete {what} from the quick action");
                            toolbar::small_icon_button(ui, Icon::Delete, &format!("Delete {what}"), &tip).clicked()
                        })
                        .inner
                    })
                    .inner
                })
                .inner;
            if clicked {
                let nodes: Vec<NodeId> = self.selection.nodes.iter().copied().collect();
                let edges: Vec<Edge> = self.selection.edge.into_iter().collect();
                self.delete(&nodes, &edges);
                return;
            }
        }
        if !self.on_quick_action_tab {
            if let Some(edge) = self.selection.edge {
                return self.edge_inspector(ui, edge, colours);
            }
            if let Some(id) = self.selection.single() {
                return self.node_inspector(ui, id, graph, layout, found, colours);
            }
            if self.selection.nodes.len() > 1 {
                return self.nodes_inspector(ui, colours);
            }
        }
        self.action_inspector(ui, graph, layout, found, base_directories, colours);
    }

    /// What's selected, as its tab's title: a node, several, or a connection.
    fn selected(&self) -> Option<egui::WidgetText> {
        if self.selection.edge.is_some() {
            return Some("Connection".into());
        }
        if let Some(id) = self.selection.single() {
            let entry = self.graph.get(id)?;
            let colour = style::category_colour(entry.node.info().category);
            return Some(crate::gui::docking::tab_title(&entry.label, colour));
        }
        let count = self.selection.nodes.len();
        (count > 1).then(|| format!("{count} nodes").into())
    }

    /// Several nodes selected: a box of them, left to right, each as its bar.
    fn nodes_inspector(&mut self, ui: &mut egui::Ui, colours: &Colours) {
        let mut nodes: Vec<(NodeId, String, egui::Color32, [f32; 2])> = (self.selection.nodes.iter())
            .filter_map(|id| {
                let entry = self.graph.get(*id)?;
                let colour = style::category_colour(entry.node.info().category);
                Some((*id, entry.label.clone(), colour, entry.pos))
            })
            .collect();
        nodes.sort_by(|a, b| a.3[0].total_cmp(&b.3[0]).then(a.3[1].total_cmp(&b.3[1])));
        under_bar(ui, |ui| {
            for (_, label, colour, _) in &nodes {
                egui::Frame::new()
                    .fill(colours.surface_raised)
                    .stroke(egui::Stroke::new(1.0, colours.border))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(crate::gui::docking::tab_title(label, *colour));
                    });
                ui.add_space(2.0);
            }
        });
    }

    /// A connection's inspector: its two ends, as a title, and what's done to it in each case.
    fn edge_inspector(&mut self, ui: &mut egui::Ui, edge: Edge, colours: &Colours) {
        let end = |port: crate::engine::PortAddress| {
            let entry = self.graph.get(port.node);
            let label = entry.map_or_else(|| "?".to_string(), |e| e.label.clone());
            let colour = entry.map_or(colours.text_secondary, |e| style::category_colour(e.node.info().category));
            let ids = entry.map(|e| e.node.port_ids(port.role)).unwrap_or_default();
            let port = ids.get(port.port_idx).copied().unwrap_or("?").replace('_', " ");
            (label, colour, port)
        };
        let (from, to) = (end(edge.from), end(edge.to));
        let resolved = self.graph.resolve();
        let mut rule = edge_rule(&self.edge_rules, edge);
        let paint = |painter: &egui::Painter, start, finish| {
            crate::gui::canvas::paint_edge(painter, start, finish, &edge, &resolved, colours);
        };
        connection_diagram(ui, &from, &to, colours, paint);
        // The end that takes just the one edge: a data stream's input, or the reading end of a value.
        let single = if edge.to.role == crate::engine::PortRole::DataStreamIn { &to } else { &from };
        let port = format!("{}'s {}", single.0, single.2);
        let others_kept = format!("Any other connections out of {}'s {} are left as they are.", from.0, from.2);
        scrolled(ui, |ui| {
            if_else(ui, colours, |ui| {
                section(ui, "If they're connected already", colours, |ui| {
                    section(ui, "Enabled/disabled", colours, |ui| {
                        enable_or_disable(ui, &mut rule.if_connected);
                    });
                });
                section_with_info(ui, &format!("Else, if {port} is free"), Some(&others_kept), colours, |ui| {
                    radio(ui, &mut rule.if_free, IfFree::DoNothing, DO_NOTHING);
                    radio(ui, &mut rule.if_free, IfFree::Connect, &format!("Connect {}", from.0));
                });
                let title = format!("Else, if {port} is occupied");
                section_with_info(ui, &title, Some(&others_kept), colours, |ui| {
                    radio(ui, &mut rule.if_occupied, IfOccupied::DoNothing, DO_NOTHING);
                    radio(ui, &mut rule.if_occupied, IfOccupied::Swap, &format!("Swap to {}", from.0));
                });
            });
        });
        set_edge_rule(&mut self.edge_rules, edge, rule);
    }

    fn node_inspector(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        graph: &Graph<N>,
        layout: &Layout,
        found: &Result<BTreeMap<NodeId, NodeId>, String>,
        colours: &Colours,
    ) {
        // As saved: the node's settings, and where its window goes exactly, if it does, in the quick action's file.
        let saved = self.saved.as_ref().and_then(|saved| saved.role(id));
        let saved_node = saved.map(|role| role.node.clone());
        let saved_spot = saved.and_then(|role| match role.rule.if_window_closed {
            IfWindowClosed::Open(Placement::Exact(exact)) => Some(exact),
            _ => None,
        });
        // As in the open graph: the node found for this one, and where its window is, if it's docked and showing.
        let found_id = found.as_ref().ok().and_then(|f| f.get(&id).copied());
        let live_spot = found_id.and_then(|other| layout.spot(Pane::Node(other))).map(Exact::of);
        let Some(entry) = self.graph.get_mut(id) else { return };
        let rule = self.rules.entry(id).or_default();
        let remembered = self.remembered_spots.get(&id).copied();
        let mut remembered_spot = remembered;
        let info = entry.node.info();
        scrolled(ui, |ui| {
            let found_as = found.as_ref().ok().and_then(|f| f.get(&id).copied()).and_then(|other| graph.get(other));
            let disambiguation = "Nodes with only one possible match are paired first; the rest pair up left to right.";
            section_with_info(ui, "Find a node that matches", Some(disambiguation), colours, |ui| {
                leaf(ui.label(format!("Type: {}", info.name)).rect);
                let mut pattern = rule.matching.label.clone().unwrap_or_else(|| ANY_LABEL.to_string());
                let row = ui.horizontal(|ui| {
                    let label = ui.label("Label pattern");
                    // Room after the box for the ⓘ.
                    let width = (ui.available_width() - 24.0).max(60.0);
                    let edit = egui::TextEdit::singleline(&mut pattern).desired_width(width);
                    let edited = ui.add(edit).labelled_by(label.id);
                    info_icon_with(ui, regex_cheat_sheet);
                    edited.changed()
                });
                leaf(row.response.rect);
                if row.inner {
                    rule.matching.label = (pattern != ANY_LABEL).then(|| pattern.clone());
                }
                let problem = match regex::Regex::new(&pattern) {
                    _ if pattern.is_empty() => Some("Empty, it matches nothing: .* matches any label".to_string()),
                    Err(e) => {
                        Some(format!("Not a valid pattern: {}", e.to_string().lines().last().unwrap_or("").trim()))
                    }
                    Ok(_) => None,
                };
                if let Some(problem) = problem {
                    leaf(ui.label(RichText::new(problem).small().color(colours.error)).rect);
                }
            });

            if_else(ui, colours, |ui| {
                section(ui, "If a matching node is found", colours, |ui| {
                    section(ui, "Enabled/disabled", colours, |ui| {
                        enable_or_disable(ui, &mut rule.if_found.enable_or_disable);
                    });
                    let settings = serde_json::to_value(&entry.node).ok().and_then(|v| v.get("settings").cloned());
                    let keys: Vec<String> = (settings.as_ref().and_then(|s| s.as_object()))
                        .map(|o| o.keys().cloned().collect())
                        .unwrap_or_default();
                    if keys.is_empty() {
                        return;
                    }
                    section(ui, "Settings", colours, |ui| {
                        let settings = &mut rule.if_found.settings;
                        let mut apply = matches!(settings, Settings::Apply(_));
                        // Each setting applied, as saved and as in the open graph (see `widgets::source`).
                        let live_node = found_as.map(|e| &e.node);
                        let values = |node: &N, key: &str| {
                            let of = |node: Option<&N>| node.and_then(|node| setting(node, key));
                            (setting(node, key), of(saved_node.as_ref()), of(live_node))
                        };
                        let marks: Vec<Mark> = (settings.applied().iter())
                            .filter_map(|key| {
                                let (chosen, saved, live) = values(&entry.node, key);
                                Some(Mark::of(&chosen?, saved.as_ref(), live.as_ref()))
                            })
                            .collect();
                        radio(ui, &mut apply, false, DO_NOTHING);
                        let apply_row = ui.horizontal(|ui| {
                            let row = ui.radio_value(&mut apply, true, "Apply settings");
                            info_icon_with(ui, |ui| {
                                ui.set_max_width(320.0);
                                ui.label(APPLYING);
                                adopt_help(ui, &marks, colours);
                            });
                            row.rect
                        });
                        leaf(apply_row.response.rect);
                        let apply_row = apply_row.inner;
                        if !apply {
                            *settings = Settings::DoNothing;
                            return;
                        }
                        if *settings == Settings::DoNothing {
                            *settings = Settings::Apply(Vec::new());
                        }
                        let Settings::Apply(names) = settings else { return };
                        nested(ui, apply_row, colours, |ui| {
                            for key in &keys {
                                let mut on = names.contains(key);
                                let row = ui.horizontal(|ui| {
                                    let changed = ui.checkbox(&mut on, key.replace('_', " ")).changed();
                                    // Applied, where its value comes from.
                                    if let (true, (Some(chosen), saved, live)) = (on, values(&entry.node, key))
                                        && let Some(other) = source(ui, &chosen, saved.as_ref(), live.as_ref(), colours)
                                    {
                                        set_setting(&mut entry.node, key, other);
                                    }
                                    changed
                                });
                                leaf(row.response.rect);
                                if row.inner {
                                    names.retain(|k| k != key);
                                    if on {
                                        names.push(key.clone());
                                    }
                                }
                            }
                        });
                    });
                });

                section(ui, "Else, if no matching node is found", colours, |ui| {
                    for choice in IfNotFound::ALL {
                        let row = ui.horizontal(|ui| {
                            ui.radio_value(&mut rule.if_not_found, choice, choice.choice());
                            // Created, the node has all its settings, as the quick action has them.
                            if choice == IfNotFound::Create && rule.if_not_found == choice {
                                settings_source(ui, &mut entry.node, saved_node.as_ref(), found_as, colours);
                            }
                        });
                        leaf(row.response.rect);
                    }
                });
            });

            let spots = Sources { saved: saved_spot, live: live_spot, remembered: &mut remembered_spot };
            window_ui(ui, &mut rule.if_window_open, &mut rule.if_window_closed, spots, colours);
        });
        if remembered_spot != remembered
            && let Some(spot) = remembered_spot
        {
            self.remembered_spots.insert(id, spot);
        }
    }

    fn action_inspector(
        &mut self,
        ui: &mut egui::Ui,
        graph: &Graph<N>,
        layout: &Layout,
        found: &Result<BTreeMap<NodeId, NodeId>, String>,
        base_directories: &BaseDirectories,
        colours: &Colours,
    ) {
        let compared = found.as_ref().map(|found| Comparison::of(&self.graph, graph, found));
        let mut adding = false;
        scrolled(ui, |ui| {
            let action = &mut self.action;
            let name = ui.label("Name");
            // Both the pane's width.
            let width = ui.available_width();
            ui.add(egui::TextEdit::singleline(&mut action.name).desired_width(width)).labelled_by(name.id);
            let description = ui.label("Description");
            let edit = egui::TextEdit::multiline(&mut action.description).desired_rows(3).desired_width(width);
            ui.add(edit).labelled_by(description.id);

            // Compared with the open graph: a line, not a tree, and a button to add what's in the open graph and not
            // here.
            ui.add_space(4.0);
            bold(ui, "Compared with the open graph", colours.text_primary);
            let said = match &compared {
                Err(label) => format!("Can't match the open graph: {label} isn't in it."),
                Ok(compared) => compared.said(),
            };
            ui.label(RichText::new(said).weak());
            if compared.as_ref().is_ok_and(|compared| compared.has_extra()) {
                adding = ui.button("Add to quick action").clicked();
            }

            // Home, as a node's window (but where it opens: it's always where it was).
            let home = &mut self.action.home;
            // The pair that's one choice (if open, else if not) branches off home's own line.
            section(ui, "Home", colours, |ui| {
                section(ui, "If home is open", colours, |ui| {
                    radio(ui, &mut home.if_window_open, IfWindowOpen::DoNothing, DO_NOTHING);
                    radio(ui, &mut home.if_window_open, IfWindowOpen::Close, "Close it");
                });
                section(ui, "Else, if home isn't open", colours, |ui| {
                    radio(ui, &mut home.if_window_closed, IfHomeClosed::DoNothing, DO_NOTHING);
                    let row = ui.horizontal(|ui| {
                        ui.radio_value(&mut home.if_window_closed, IfHomeClosed::Open, "Open it");
                        info_icon(ui, "Home always keeps its place in the layout, so it opens where it was.");
                    });
                    leaf(row.response.rect);
                });
            });

            section(ui, "Base directory", colours, |ui| {
                // As settings are applied: the mode's as saved, or as the app has it now, which can't be changed here.
                let saved = self.saved.as_ref().and_then(|saved| saved.base_directory.as_ref()).map(|b| b.mode.clone());
                let live = base_directories.mode().map(str::to_string);
                let current = &mut self.action.base_directory;
                let row = ui.horizontal(|ui| ui.radio(current.is_none(), DO_NOTHING).clicked());
                leaf(row.response.rect);
                if row.inner && current.is_some() {
                    self.remembered_mode = current.take().map(|apply| apply.mode);
                }
                let offered = self.remembered_mode.clone().or(saved.clone()).or(live.clone());
                let row = ui.horizontal(|ui| {
                    let enabled = current.is_some() || offered.is_some();
                    let clicked = ui.add_enabled(enabled, egui::RadioButton::new(current.is_some(), "Apply mode"));
                    let mark = current.as_ref().map(|apply| Mark::of(&apply.mode, saved.as_ref(), live.as_ref()));
                    info_icon_with(ui, |ui| {
                        ui.set_max_width(320.0);
                        ui.label(APPLYING_MODE);
                        adopt_help(ui, mark.as_slice(), colours);
                    });
                    clicked.clicked()
                });
                leaf(row.response.rect);
                if row.inner && current.is_none() {
                    *current = offered.map(|mode| ApplyBaseDirectory { mode });
                }
                if let Some(chosen) = current {
                    nested(ui, row.response.rect, colours, |ui| {
                        let row = ui.horizontal(|ui| {
                            ui.label(RichText::new(&chosen.mode).weak());
                            if let Some(other) = source(ui, &chosen.mode, saved.as_ref(), live.as_ref(), colours) {
                                chosen.mode = other;
                            }
                        });
                        leaf(row.response.rect);
                    });
                }
            });
        });
        if adding && let (Ok(found), Ok(compared)) = (found, &compared) {
            compared.add(&mut self.graph, &mut self.rules, graph, layout, found);
        }
    }
}

/// Enabling or disabling, as a node or a connection found has it: doing nothing, enabling, or disabling.
fn enable_or_disable(ui: &mut egui::Ui, choice: &mut EnableOrDisable) {
    radio(ui, choice, EnableOrDisable::DoNothing, DO_NOTHING);
    radio(ui, choice, EnableOrDisable::Enable, "Enable");
    radio(ui, choice, EnableOrDisable::Disable, "Disable");
}

/// Beside "Apply mode": what's applied, and what's left alone.
const APPLYING_MODE: &str =
    "The mode is applied by name: its directory and anything else chosen for it are left as they are.";

/// Beside "Apply settings": what's applied.
const APPLYING: &str = "The settings ticked are applied, with the values the quick action has for them.";

/// The value of `node`'s setting named `key`, if it has one.
fn setting<N: NodesEnum>(node: &N, key: &str) -> Option<serde_json::Value> {
    serde_json::to_value(node).ok()?.get("settings")?.get(key).cloned()
}

/// `node` with its setting named `key` set to `value`, if that can be read.
fn set_setting<N: NodesEnum>(node: &mut N, key: &str, value: serde_json::Value) {
    let Ok(mut json) = serde_json::to_value(&*node) else { return };
    if let Some(settings) = json.get_mut("settings").and_then(|s| s.as_object_mut()) {
        settings.insert(key.to_string(), value);
    }
    if let Ok(changed) = serde_json::from_value(json) {
        *node = changed;
    }
}

/// Beside a choice that uses the node's settings, where they come from (see `widgets::source`): as `saved` in the quick
/// action, or as the node found for it (`found_as`) has them now. Switched, the node takes the other's settings.
fn settings_source<N: NodesEnum>(
    ui: &mut egui::Ui,
    node: &mut N,
    saved: Option<&N>,
    found_as: Option<&crate::engine::NodeEntry<N>>,
    colours: &Colours,
) {
    let settings = |node: &N| serde_json::to_value(node).ok().and_then(|v| v.get("settings").cloned());
    let (saved_settings, live_settings) = (saved.and_then(settings), found_as.and_then(|e| settings(&e.node)));
    let Some(chosen) = settings(node) else { return };
    if let Some(other) = source(ui, &chosen, saved_settings.as_ref(), live_settings.as_ref(), colours) {
        let from = if saved_settings.as_ref() == Some(&other) { saved } else { found_as.map(|e| &e.node) };
        if let Some(from) = from {
            *node = from.clone();
        }
    }
}

/// The editor says "do nothing" the same way everywhere, as the first option: to the node found, when none is
/// found, to a window, to a connection, and to the base directory.
pub(super) const DO_NOTHING: &str = "Do nothing";

/// A connection's title, in a box: its two ends, one above the other, each drawn as a node is (a bar in the node's
/// colour, with its label), with its port on its right edge, named beside it; and between the ports, outside the
/// nodes, the connection (drawn by `paint`, given the ports' places), as the canvas draws it.
fn connection_diagram(
    ui: &mut egui::Ui,
    from: &(String, egui::Color32, String),
    to: &(String, egui::Color32, String),
    colours: &Colours,
    paint: impl FnOnce(&egui::Painter, egui::Pos2, egui::Pos2),
) {
    // Room at the right of the nodes for the wire, looping out from one port to the other.
    const LOOP: f32 = 40.0;
    under_bar(ui, |ui| {
        // The nodes as wide as the narrowest inspector has room for, however wide it's dragged: wider, they look
        // stretched.
        let width = ui.available_width().min(INSPECTOR - 20.0) - LOOP;
        let node = |ui: &mut egui::Ui, (label, colour, port): &(String, egui::Color32, String)| {
            let frame = egui::Frame::new()
                .fill(colours.surface_raised)
                .stroke(egui::Stroke::new(1.0, colours.border))
                .corner_radius(4.0)
                .inner_margin(egui::Margin { left: 8, right: 12, top: 5, bottom: 5 });
            let shown = frame.show(ui, |ui| {
                ui.set_width(width - 20.0);
                // The port first, at the right, so a long name is cut short before the port (and shown whole on
                // hover) rather than running into it.
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(port).color(colours.text_primary));
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(crate::gui::docking::tab_title(label, *colour)).truncate());
                        });
                    });
                });
            });
            let rect = shown.response.rect;
            egui::pos2(rect.right(), rect.center().y)
        };
        let from = node(ui, from);
        ui.add_space(8.0);
        let to = node(ui, to);
        paint(ui.painter(), from, to);
    });
}

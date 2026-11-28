//! The app's main window has menus and a toolbar, then a dockable layout of panes (the graph canvas, node windows, and
//! the developer tools), then a status bar. Double-clicking a node opens its window: its own view, if it has one,
//! otherwise its settings (`node_window`). Node windows open docked, and can float.

mod about;
mod actions;
mod arrange;
mod basic;
pub(crate) mod canvas;
mod create_menu;
mod dev_tools;
mod dialog;
mod disk_space;
mod docking;
mod frame_times;
pub mod gpu;
mod help;
mod icons;
#[cfg(target_os = "macos")]
mod mac_menu;
mod node_tools;
pub mod node_window;
mod paste_settings;
mod preferences;
mod quick_actions;
mod shortcuts;
mod style;
mod toolbar;
mod user_decisions;

/// Components draw with pieces of the GUI, gathered here, so their windows look of a piece with it.
pub mod widgets {
    pub use super::help::{help_link, info_icon, regex_cheat_sheet, with_help};
    pub use super::icons::Icon;
    pub use super::icons::eye;
    pub use super::toolbar::{small_icon_button, small_toggle_button, toolbar_button};
}

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Id, Key, Modifiers, Pos2, RichText, ViewportCommand};
use serde::{Deserialize, Serialize};

use crate::Components;
use crate::annotation::{Annotation, AnnotationId, AnnotationTypeEnum, Annotations, AnnotationsEnum};
use crate::base_directory::{BaseDirectories, BaseDirectoryType, Place};
use crate::commands::{Commands, Sent};
use crate::config_patching::{self, PatchSets, Versions};
use crate::engine::{
    self, CommandsEnum, Graph, NodeId, NodeTypeEnum, NodesEnum, PortAddress, Resolved, Runner, Snapshot, Stats,
};
use crate::layout::{Layout, Mode, Pane};
use crate::theme::{Colours, Theme};
use actions::Action;
use canvas::{Canvas, NODE_WIDTH, Selection, Tool};
use create_menu::CreateMenu;
use docking::Panes;

/// While running, the nodes have new data all the time, so the app tries to draw a frame every 20 ms (50 a second):
/// about one a pass, and not every frame the display could show, which on a 120 Hz display is more than twice as often.
const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(20);
/// A program runs the app built from `C`'s components with this, opening the file at `path` (or an empty graph).
///
/// With `--version` as the first argument, the program says its version and stops.
pub fn run<C: Components>(path: Option<PathBuf>) -> eframe::Result {
    crate::set_full_version(C::version());
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", crate::full_version());
        return Ok(());
    }
    crate::console::init(true);
    crate::crash::install();
    crate::crash::start_session();
    crate::crash::test_if_asked();
    let mut app = App::<C::Nodes, C::Annotations>::new(C::THEMES)
        .with_config_patches(C::CONFIG_PATCHES)
        .with_quick_action_folder(eframe::storage_dir("ephys-rs").map(|d| d.join("quick_actions")))
        .with_base_directories(C::BASE_DIRECTORIES)
        .with_about(C::ABOUT, C::SOURCE);
    app.last_crash = crate::crash::take_latest();
    if let Some(report) = &app.last_crash {
        log::warn!("The last time ephys-rs ran, it crashed: a report is in {}", report.display());
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png")).expect("valid icon");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ephys-rs")
            .with_inner_size([1400.0, 850.0])
            .with_icon(icon),
        ..Default::default()
    };
    let result = eframe::run_native(
        "ephys-rs",
        options,
        Box::new(|cc| {
            let mut app = app;
            if let Some(render_state) = &cc.wgpu_render_state {
                gpu::install(&cc.egui_ctx, render_state);
            }
            let saved: Option<String> = cc.storage.and_then(|s| eframe::get_value(s, THEME_KEY));
            if let Some(index) = saved.and_then(|name| app.themes.iter().position(|t| t.name == name)) {
                app.theme = index;
            }
            app.themes[app.theme].apply(&cc.egui_ctx);
            let mut saved: Option<serde_json::Value> =
                cc.storage.and_then(|s| eframe::get_value(s, BASE_DIRECTORY_KEY));
            let versions: Versions = cc.storage.and_then(|s| eframe::get_value(s, VERSIONS_KEY)).unwrap_or_default();
            if let Some(saved) = saved.as_mut() {
                app.config_patches.apply_to_base_directory(&versions, saved);
            }
            app.base_directories = BaseDirectories::new(app.base_directories.types(), saved.as_ref());
            app.recent = cc.storage.and_then(|s| eframe::get_value(s, RECENT_KEY)).unwrap_or_default();
            app.preferences = cc.storage.and_then(|s| eframe::get_value(s, PREFERENCES_KEY)).unwrap_or_default();
            app.hidden = app.preferences.hidden.clone();
            if let Some(storage) = cc.storage {
                for global in <C::Nodes as NodesEnum>::global_settings_types() {
                    global.load(storage);
                }
            }
            // After the preferences: what a file has comes first.
            if let Some(path) = path {
                app.open_path(path);
            }
            // For images in annotations.
            egui_extras::install_image_loaders(&cc.egui_ctx);
            #[cfg(target_os = "macos")]
            {
                let checkable = |a| app.checked(a).is_some();
                let annotation_names = <C::Annotations as AnnotationsEnum>::Type::ALL.iter().map(|t| t.info().name);
                let annotation_names = annotation_names.collect();
                let hidden = &app.hidden.annotations;
                app.mac_menu =
                    mac_menu::MacMenu::install(&cc.egui_ctx, &checkable, annotation_names, hidden, C::THEMES);
            }
            Ok(Box::new(app))
        }),
    );
    // Writers finishing their files, say.
    crate::background::wait();
    crate::crash::end_session();
    result
}

/// The app keeps the theme (by name) among its preferences (which eframe saves, separately from graph files) under this
/// key.
const THEME_KEY: &str = "theme";
/// The app keeps the base directories with its preferences under this key (see `BaseDirectories::save`).
const BASE_DIRECTORY_KEY: &str = "base directory";
/// The app keeps the recent files with its preferences under this key.
const RECENT_KEY: &str = "recent files";
/// The app keeps which versions saved the rest of its preferences under this key (see `crate::config_patching`).
const VERSIONS_KEY: &str = "versions";
/// The app keeps its preferences (Settings…) under this key.
const PREFERENCES_KEY: &str = "preferences";

/// A file holds a graph and its annotations.
type Saved<N, A> = (Arc<Graph<N>>, Arc<Annotations<A>>);

/// Panes ask the app for things with these events, which the app handles once the panes are drawn.
pub enum Event {
    /// A pane asks to open the menu for adding a node, maybe connected to a port.
    OpenMenu {
        screen: Pos2,
        scene: Pos2,
        from: Option<PortAddress>,
    },
    /// A pane asks to open a node's window (see `Layout::toggle`), or close it: from the pane, if it's done from one.
    ToggleWindow(NodeId, Option<Pane>),
    /// A pane asks to open a node's window (see `Layout::open`), or bring it to the front if it's open: from the pane,
    /// if it's done from one.
    OpenWindow(NodeId, Option<Pane>),
    FloatWindow(NodeId),
    Duplicate(NodeId),
    Disconnect(NodeId),
    Delete(NodeId),
    DeleteAnnotation(AnnotationId),
    Status(String),
    /// The basic view asks to do the quick action of this index.
    QuickAction(usize),
    /// The basic view asks to open Settings › Quick actions.
    ManageQuickActions,
    /// The graph's toolbar asks to do an action, with where a menu it opens goes.
    Perform(Action, Option<Pos2>),
    /// A pane asks to list a node in the basic view, or not.
    ShowInBasic(NodeId, bool),
    /// A pane asks to disable a node (or enable it), and the rest of the selection if it's in it.
    SetDisabled(NodeId, bool),
    SetEdgeDisabled(engine::Edge, bool),
    DeleteEdge(engine::Edge),
    /// A pane asks to copy these nodes' settings.
    CopySettings(Vec<NodeId>),
    /// A pane asks to paste settings from the clipboard: straight onto a node, if given and there's one node's settings
    /// there; otherwise through the window, to review them.
    PasteSettings(Option<NodeId>),
}

/// A file holds the graph, its annotations, the window layout, and the base directories, read as this.
#[derive(Deserialize)]
#[serde(bound = "N: NodesEnum, A: AnnotationsEnum")]
struct SaveFile<N, A> {
    graph: Graph<N>,
    #[serde(default)]
    annotations: Annotations<A>,
    #[serde(default)]
    layout: Option<Layout>,
    #[serde(default)]
    base_directory: Option<serde_json::Value>,
}

/// The app saves a file as this: `SaveFile`, borrowed rather than copied.
#[derive(Serialize)]
#[serde(bound = "N: NodesEnum, A: AnnotationsEnum")]
struct SaveFileRef<'a, N, A> {
    /// The versions that saved the file (see `crate::config_patching`).
    versions: Versions,
    graph: &'a Graph<N>,
    annotations: &'a Annotations<A>,
    layout: &'a Layout,
    base_directory: &'a serde_json::Value,
}

/// The app saves the settings beside a recording in `place` that starts at `start`, at this path: named with the base
/// directory's prefix, if it has one (beside a writer's files with it, or the folder it writes them in), otherwise
/// after when the recording started.
fn settings_path(place: &Place, start: &chrono::DateTime<chrono::Local>) -> PathBuf {
    let name = place.prefix.clone().unwrap_or_else(|| start.format("%Y-%m-%d_%H%M%S").to_string());
    place.directory.join(format!("{name}{SETTINGS_EXTENSION}"))
}

/// The settings saved with a recording are named with this.
const SETTINGS_EXTENSION: &str = ".ephys-rs.json";

/// The status bar can show a message.
struct Status {
    message: String,
    /// The status bar stops showing the message at this time (egui seconds).
    until: f64,
    /// A message is news of something done, or a problem; this says which.
    ok: bool,
}

/// The app holds the graph being edited, its history and file, the run, if it's running, and everything on screen.
pub struct App<N: NodesEnum, A: AnnotationsEnum> {
    /// The file being edited, if it's been saved.
    path: Option<PathBuf>,
    /// What's in the file, if any: anything else has unsaved changes.
    saved: Option<Saved<N, A>>,
    /// The base directories as they are in the file (they aren't part of the graph's versions), if it's been saved or
    /// opened.
    saved_base_directory: Option<serde_json::Value>,
    /// The files last opened or saved, latest first, which the app keeps with its preferences.
    recent: Vec<PathBuf>,
    /// The app's preferences (Settings…).
    preferences: preferences::Preferences,
    /// What's been hidden since the app started (see `preferences::Hidden`) isn't offered, till it starts again.
    hidden: preferences::Hidden,
    /// The Settings window, while it's open.
    settings: Option<preferences::SettingsWindow>,
    /// There was last mouse or keyboard input at this time, which says when to stop what's unattended (see
    /// `preferences`).
    last_input: Instant,
    /// Tests add this to how long it's been since then.
    #[cfg(test)]
    idle_extra: std::time::Duration,
    /// Tests can show the run's stats as this, rather than as they are, for screenshots that don't change; and with
    /// them, the acquisition clock at zero.
    #[cfg(test)]
    shown_stats: Option<engine::Stats>,
    /// As of the last time round, this is what's unattended; the app draws it as a warning, while it's one.
    unattended: preferences::Unattended,
    /// The app keeps each node's state on the GUI's side (see `Node::UiState`) while the graph has the node.
    ui_states: UiStates<N>,
    /// What's been stopped for being unattended, until someone's seen that it has.
    stopped_unattended: Vec<preferences::Stopped>,
    /// Someone has said to close despite unsaved changes.
    closing: bool,
    /// The themes to choose from, and the one in use.
    themes: &'static [Theme],
    theme: usize,
    /// The add-node menu opens here when it's opened from the toolbar.
    add_anchor: Option<Pos2>,
    #[cfg(target_os = "macos")]
    mac_menu: Option<mac_menu::MacMenu>,
    graph: Graph<N>,
    annotations: Annotations<A>,
    layout: Layout,
    canvas: Canvas,
    selection: Selection,
    menu: Option<CreateMenu>,
    /// The window for pasting settings, while it's open.
    paste: Option<paste_settings::PasteSettings<N>>,
    /// A message the status bar shows, till its time's up.
    status: Option<Status>,
    history: History<N, A>,
    /// The latest snapshot, baked from the current history item and the run (see `bake`).
    snapshot: Snapshot<N>,
    /// The app's baked this many snapshots so far, which numbers them.
    versions: u64,
    /// While running, the run started (Play pressed) at this time, by the monotonic clock.
    started: Option<std::time::Instant>,
    /// While recording, the recording.
    recording: Option<Arc<engine::Recording>>,
    /// While the graph's running, the runner.
    runner: Option<Runner<N>>,
    /// Once a run's stopped, what it shared (see `LastRun`).
    last_run: Option<LastRun<N>>,
    /// Commands on their way (see `crate::commands`). They're the app's, not the run's, as they can come after a run.
    commands: Arc<Commands>,
    /// Once the recording's taken effect (its first pass), the acquisition clock then.
    recording_since: Option<f64>,
    dev_tools: dev_tools::DevTools,
    /// The basic view offers these quick actions (those not hidden: see `Preferences::hidden_quick_actions`).
    quick_actions: quick_actions::QuickActions<N>,
    /// While a quick action's being changed, the editor.
    quick_action_editor: Option<quick_actions::Editor<N>>,
    /// The status bar counts the errors and warnings since the console was cleared.
    problems: (u64, u64),
    /// The About window, while it's open (see `Components::ABOUT`, and `SOURCE`).
    about: Option<about::About>,
    /// The keyboard shortcuts' help, while it's open.
    shortcuts: Option<shortcuts::ShortcutsHelp>,
    about_text: &'static str,
    source: &'static str,
    /// Recordings go in the base directory in use, which has a section of the toolbar.
    base_directories: BaseDirectories,
    /// The app patches what it reads with these (see `crate::config_patching`).
    config_patches: PatchSets,
    /// The toolbar shows how full the disk the base directory is on is, from this.
    disk_space: disk_space::DiskSpace,
    /// Runs start with this many workers.
    workers: usize,
    /// The dev tools show how long each part of the GUI's taking, frame by frame, from this.
    frame_times: frame_times::FrameTimes,
    last_cpu: Option<f32>,
    /// The dev tools' chart marks what changes from the snapshot the run last took.
    ran: Option<engine::Snapshot<N>>,
    /// If the program crashed the last time it ran, the app says where the report is, then forgets it.
    last_crash: Option<PathBuf>,
    /// If the app has called on every node since `logic` last ran (see `tick_nodes`), this is set.
    ticked_since_logic: bool,
    /// The app asks what to do about nodes with something to decide, while the run's holding a snapshot for it (see
    /// `notice_decisions`).
    asking: Option<user_decisions::Asking<N>>,
    /// Nodes someone's chosen to leave as they are, with what each said, which the app doesn't ask about again while
    /// running (see `user_decisions::LeftAlone`).
    left_alone: user_decisions::LeftAlone,
}

impl<N: NodesEnum, A: AnnotationsEnum> App<N, A> {
    /// The app starts with an empty graph. `themes` mustn't be empty. A file's opened afterwards (`open_path`), once
    /// the config patches are set (`with_config_patches`), so it's patched.
    pub fn new(themes: &'static [Theme]) -> Self {
        let annotations = Annotations::default();
        let graph = Graph::default();
        let history = History::new(&graph, &annotations);
        // Of the history item's own graph, so it isn't baked again (see `bake_edits`).
        let snapshot = Snapshot::bake(0, history.current.graph.clone(), None, None);
        App {
            path: None,
            saved: None,
            saved_base_directory: None,
            recent: Vec::new(),
            preferences: Default::default(),
            hidden: Default::default(),
            settings: None,
            last_input: Instant::now(),
            #[cfg(test)]
            idle_extra: std::time::Duration::ZERO,
            #[cfg(test)]
            shown_stats: None,
            unattended: preferences::Unattended::Fine,
            ui_states: UiStates::default(),
            stopped_unattended: Vec::new(),
            closing: false,
            themes,
            theme: 0,
            add_anchor: None,
            #[cfg(target_os = "macos")]
            mac_menu: None,
            history,
            snapshot,
            versions: 0,
            started: None,
            recording: None,
            graph,
            annotations,
            layout: Layout::default(),
            canvas: Canvas::new(&themes[0].colours),
            selection: Selection::default(),
            menu: None,
            paste: None,
            status: None,
            runner: None,
            last_run: None,
            commands: Arc::default(),
            recording_since: None,
            dev_tools: dev_tools::DevTools::default(),
            workers: engine::default_workers(),
            frame_times: Default::default(),
            last_cpu: None,
            ran: None,
            last_crash: None,
            asking: None,
            left_alone: Vec::new(),
            ticked_since_logic: true,
            quick_actions: Default::default(),
            quick_action_editor: None,
            problems: (0, 0),
            about: None,
            shortcuts: None,
            about_text: "",
            source: "",
            base_directories: BaseDirectories::new(&[], None),
            config_patches: PatchSets::default(),
            disk_space: Default::default(),
        }
    }

    /// The app opens the file at `path` with this, or if there isn't one there, makes it the file to save to.
    fn open_path(&mut self, path: PathBuf) {
        if !path.exists() {
            // A new file, once saved.
            self.path = Some(path);
        } else if let Err(e) = self.load(&path) {
            let message = format!("Couldn't open {}: {e}", path.display());
            self.status = Some(Status { message, until: f64::INFINITY, ok: false });
        }
    }

    fn colours(&self) -> &'static Colours {
        let themes: &'static [Theme] = self.themes;
        &themes[self.theme].colours
    }

    /// The latest snapshot the app's baked.
    pub fn snapshot(&self) -> Snapshot<N> {
        self.snapshot.clone()
    }

    /// The app bakes a new snapshot (see `Snapshot`) from the current history item and the run with this.
    fn bake(&mut self) {
        self.versions += 1;
        let graph = self.history.current.graph.clone();
        self.snapshot = Snapshot::bake(self.versions, graph, self.started, self.recording.clone());
    }

    /// The app bakes again if the graph's changed: edited, undone or redone (taken into the history), or another
    /// opened.
    fn bake_edits(&mut self) {
        if !Arc::ptr_eq(&self.history.current.graph, &self.snapshot.graph) {
            self.bake();
        }
    }

    /// The app reports a problem in the status bar with this.
    fn set_status(&mut self, ctx: &egui::Context, message: impl Into<String>) {
        self.status = Some(Status { message: message.into(), until: ctx.input(|i| i.time) + 5.0, ok: false });
    }

    /// The app reports something done in the status bar with this.
    fn set_done(&mut self, ctx: &egui::Context, message: impl Into<String>) {
        self.status = Some(Status { message: message.into(), until: ctx.input(|i| i.time) + 5.0, ok: true });
    }

    /// Closing or opening another file asks first if there's anything to lose. An empty graph has nothing, whatever's
    /// in the file (which stays as it is).
    fn unsaved(&self) -> bool {
        let (graph, annotations) = (&self.history.current.graph, &self.history.current.annotations);
        if graph.iter().next().is_none() && annotations.iter().next().is_none() {
            return false;
        }
        let base_directory = self.saved_base_directory.as_ref();
        self.saved.as_ref().is_none_or(|saved| *saved.0 != **graph || *saved.1 != **annotations)
            || base_directory.is_some_and(|saved| *saved != self.base_directories.save())
    }

    /// The app puts `path` at the top of the recent files with this.
    fn remember(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        self.recent.retain(|recent| *recent != path);
        self.recent.insert(0, path);
        self.recent.truncate(self.preferences.recent_files());
    }

    fn file_name(&self) -> String {
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        name.unwrap_or_else(|| "Untitled".into())
    }

    fn file_dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new().add_filter("ephys-rs graph", &["json"]);
        match self.path.as_deref().and_then(Path::parent) {
            Some(dir) => dialog.set_directory(dir),
            None => dialog,
        }
    }

    /// Opening a file replaces everything with the file at `path`, and undo starts afresh.
    fn load(&mut self, path: &Path) -> Result<(), String> {
        let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut value: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        let versions: Versions = value
            .get("versions")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        self.config_patches.apply_to_project(&versions, &mut value);
        let file: SaveFile<N, A> = serde_json::from_value(value).map_err(|e| e.to_string())?;
        // The mode stays as it is, opening a file (it starts basic, each time the app does), and with it, whether
        // there's a graph pane.
        let mode = self.layout.mode;
        self.layout = file.layout.unwrap_or_default();
        self.layout.set_mode(mode);
        self.history = History::new(&file.graph, &file.annotations);
        self.last_run = None;
        self.graph = file.graph;
        self.annotations = file.annotations;
        if let Some(saved) = &file.base_directory {
            self.base_directories = BaseDirectories::new(self.base_directories.types(), Some(saved));
        }
        self.selection.clear();
        self.menu = None;
        self.canvas.frame_all();
        self.path = Some(path.to_owned());
        self.mark_saved();
        self.remember(path);
        Ok(())
    }

    /// Once saved, what there is now is what's in the file.
    fn mark_saved(&mut self) {
        let current = &self.history.current;
        self.saved = Some((current.graph.clone(), current.annotations.clone()));
        self.saved_base_directory = Some(self.base_directories.save());
    }

    /// File › Save saves to the current file, or asks where if there isn't one. This returns whether it saved.
    fn save(&mut self, ctx: &egui::Context) -> bool {
        match self.path.clone() {
            Some(path) => self.save_to(ctx, path),
            None => self.save_as(ctx),
        }
    }

    fn save_as(&mut self, ctx: &egui::Context) -> bool {
        let dialog = self.file_dialog().set_file_name(format!("{}.json", self.file_name().trim_end_matches(".json")));
        match dialog.save_file() {
            Some(path) => self.save_to(ctx, path),
            None => false,
        }
    }

    /// The app writes this to a file.
    fn save_file<'a>(&'a self, base_directory: &'a serde_json::Value) -> SaveFileRef<'a, N, A> {
        let (graph, annotations, layout, versions) =
            (&self.graph, &self.annotations, &self.layout, self.config_patches.versions());
        SaveFileRef { versions, graph, annotations, layout, base_directory }
    }

    /// As a recording starts, the app saves the graph (as File › Save would, but without changing which file is open)
    /// beside it, in `place` at `start` (see `settings_path`), so what recorded it is kept with it. It does this on a
    /// thread of its own, so a slow disk doesn't hold up the GUI.
    fn save_with_recording(&self, place: &Place, start: &chrono::DateTime<chrono::Local>) {
        let path = settings_path(place, start);
        let base_directory = self.base_directories.save();
        let file = self.save_file(&base_directory);
        let json = match serde_json::to_string_pretty(&file) {
            Ok(json) => json,
            Err(e) => return log::error!("Couldn't save the settings with the recording: {e}"),
        };
        let write = move || {
            let written =
                path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, json));
            match written {
                Ok(()) => log::info!("Saved the settings with the recording, in {}", path.display()),
                Err(e) => log::error!("Couldn't save the settings with the recording, in {}: {e}", path.display()),
            }
        };
        match std::thread::Builder::new().name("saving settings with a recording".into()).spawn(write) {
            Ok(thread) => crate::background::finish_later(thread),
            Err(e) => log::error!("Couldn't save the settings with the recording: {e}"),
        }
    }

    fn save_to(&mut self, ctx: &egui::Context, path: PathBuf) -> bool {
        // Make sure the latest edits are in the history item being marked as saved.
        self.history.commit(&self.graph, &self.annotations);
        let base_directory = self.base_directories.save();
        let file = self.save_file(&base_directory);
        let result = serde_json::to_string_pretty(&file)
            .map_err(|e| e.to_string())
            .and_then(|json| std::fs::write(&path, json).map_err(|e| e.to_string()));
        match result {
            Ok(()) => {
                self.set_done(ctx, format!("Saved {}", path.display()));
                self.remember(&path);
                self.path = Some(path);
                self.mark_saved();
                true
            }
            Err(e) => {
                self.set_status(ctx, format!("Couldn't save {}: {e}", path.display()));
                false
            }
        }
    }

    /// If there are unsaved changes, the app asks whether to save them first, with this, which returns whether to carry
    /// on.
    fn confirm_discard(&mut self, ctx: &egui::Context, before: &str) -> bool {
        self.history.commit(&self.graph, &self.annotations);
        if !self.unsaved() {
            return true;
        }
        let answer = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("Unsaved changes")
            .set_description(format!("Save the changes to {} before {before}?", self.file_name()))
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show();
        match answer {
            rfd::MessageDialogResult::Yes => self.save(ctx),
            rfd::MessageDialogResult::No => true,
            _ => false,
        }
    }

    fn new_file(&mut self, ctx: &egui::Context) {
        if !self.confirm_discard(ctx, "starting a new graph") {
            return;
        }
        self.graph = Graph::default();
        self.annotations = Annotations::default();
        self.history = History::new(&self.graph, &self.annotations);
        self.selection.clear();
        self.path = None;
        self.mark_saved();
    }

    fn open_file(&mut self, ctx: &egui::Context) {
        if !self.confirm_discard(ctx, "opening another") {
            return;
        }
        if let Some(path) = self.file_dialog().pick_file()
            && let Err(e) = self.load(&path)
        {
            self.set_status(ctx, format!("Couldn't open {}: {e}", path.display()));
        }
    }

    /// The app opens one of the recent files, by index. One that can't be opened is taken off the list.
    fn open_recent(&mut self, ctx: &egui::Context, index: usize) {
        let Some(path) = self.recent.get(index).cloned() else { return };
        if !self.confirm_discard(ctx, "opening another") {
            return;
        }
        if let Err(e) = self.load(&path) {
            self.recent.retain(|recent| *recent != path);
            self.set_status(ctx, format!("Couldn't open {}: {e}", path.display()));
        }
    }

    /// Settings are locked while recording, or preparing to. This says whether they are.
    fn locked(&self) -> bool {
        self.recording.is_some()
    }

    /// A recording asked for may not yet have taken effect: its nodes preparing for it (writers opening their files),
    /// or the workers making buffers for its plan. This says whether it's preparing.
    fn is_preparing(&self) -> bool {
        self.recording.is_some() && self.recording_since.is_none()
    }

    /// This says whether the graph's recording, from the recording's first pass.
    fn is_recording(&self) -> bool {
        self.recording_since.is_some()
    }

    /// While recording, the app undoes any change to how the graph processes (a setting, an edge, a node added or
    /// removed), keeping where nodes are and what they're called.
    fn lock(&mut self, ctx: &egui::Context) {
        let recorded = &self.history.current.graph;
        if !self.locked() || engine::same_processing(&self.graph, recorded) {
            return;
        }
        let mut graph = (**recorded).clone();
        for (id, entry) in self.graph.iter() {
            if let Some(kept) = graph.get_mut(id) {
                (kept.pos, kept.label) = (entry.pos, entry.label.clone());
            }
        }
        self.graph = graph;
        self.set_status(ctx, "Settings are locked while recording");
    }

    /// Play starts running whatever's latest, including edits not yet taken into the history.
    fn play(&mut self) {
        self.history.commit(&self.graph, &self.annotations);
        self.last_run = None;
        self.started = Some(std::time::Instant::now());
        self.bake();
        let commands = self.commands.clone();
        self.runner = Some(Runner::start_with(&self.snapshot, self.workers, commands));
        self.frame_times.run_started = Some(self.frame_times.now());
        self.frame_times.run_restarted();
        self.ran = Some(self.snapshot.clone());
    }

    /// Stopping stops running, and recording, keeping what the run shared (see `LastRun`).
    fn stop_running(&mut self) {
        self.set_recording(None);
        self.last_run =
            self.runner.take().map(|runner| LastRun { shared: runner.shared(), plan: self.snapshot.plan.clone() });
        self.started = None;
        // What the nodes were asked to do with the data (an auto detect, say) stops with it.
        self.clear_transient();
        // The next run asks afresh about what was left as it is.
        self.left_alone.clear();
        self.bake();
    }

    /// Clears every node's transient state (see `Node::clear_transient_state`), as if the nodes had never been asked
    /// to do anything. This doesn't count as an edit.
    fn clear_transient(&mut self) {
        self.graph.clear_transient_state();
        self.history.clear_transient();
    }

    /// The app stops recording, or preparing to, with this.
    fn stop_recording(&mut self) {
        self.set_recording(None);
    }

    /// When no one's used the app for as long as the preferences say (whether the window's shown or not), the app
    /// stops recording, or acquisition, with this, noting what's coming, to warn of (see `unattended_ui`).
    fn stop_unattended(&mut self) {
        use preferences::{Stopping, Unattended};
        let recording = self.locked();
        let idle = self.idle();
        self.unattended = self.preferences.unattended(idle, self.runner.is_some(), recording);
        if let Unattended::Stop(stopping) = self.unattended {
            let what = unattended_what(stopping, recording);
            match stopping {
                Stopping::Recording => self.stop_recording(),
                Stopping::Acquisition => self.stop_running(),
            }
            let at = chrono::Local::now().format("%H:%M").to_string();
            let after = preferences::minutes_text((idle.as_secs() / 60) as u32);
            log::warn!("{what} stopped at {at}, after {after} without input");
            self.stopped_unattended.push(preferences::Stopped { what, at, after });
            self.unattended = Unattended::Fine;
        }
    }

    /// It's been this long since the last mouse or keyboard input.
    fn idle(&self) -> std::time::Duration {
        #[cfg(test)]
        return self.last_input.elapsed() + self.idle_extra;
        #[cfg(not(test))]
        self.last_input.elapsed()
    }

    /// The app warns of what's soon to stop for being unattended, and says what has, with this.
    fn unattended_ui(&mut self, ctx: &egui::Context) {
        let colours = self.colours();
        let mut open_settings = false;
        if let preferences::Unattended::Warning { stopping, left } = self.unattended {
            let idle_text = preferences::minutes_text((self.idle().as_secs() / 60) as u32);
            let what = unattended_what(stopping, self.locked());
            open_settings = preferences::warning(ctx, what, left, &idle_text, colours);
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        if !self.stopped_unattended.is_empty() {
            let (close, settings) = preferences::stopped(ctx, &self.stopped_unattended, colours);
            open_settings |= settings;
            if close || settings {
                self.stopped_unattended.clear();
            }
        }
        if open_settings {
            self.settings = Some(preferences::SettingsWindow { section: preferences::Section::AutoStop });
        }
    }

    /// The app shows the Settings window, while it's open, with this.
    fn settings_window(&mut self, ctx: &egui::Context) {
        let colours = self.colours();
        let Some(window) = &mut self.settings else { return };
        let global = N::global_settings_types();
        let types = preferences::Types {
            nodes: &N::Type::ALL.iter().map(|t| t.info()).collect::<Vec<_>>(),
            annotations: &A::Type::ALL.iter().map(|t| t.info()).collect::<Vec<_>>(),
            base_directories: self.base_directories.types(),
            global: &global,
        };
        let mut requests = Vec::new();
        let (actions, selected) = (&self.quick_actions, self.selection.nodes.len());
        let mut quick_actions = |ui: &mut egui::Ui, hidden: &mut std::collections::BTreeSet<String>| {
            quick_actions::manager_ui(ui, actions, hidden, selected, colours, &mut requests);
        };
        let preferences = &mut self.preferences;
        if !window.show(ctx, preferences, &mut self.recent, &types, &self.hidden, colours, &mut quick_actions) {
            self.settings = None;
        }
        for request in requests {
            self.quick_action_request(ctx, request);
        }
    }

    /// Settings › Quick actions asks for these.
    fn quick_action_request(&mut self, ctx: &egui::Context, request: quick_actions::Request) {
        use quick_actions::{Editor, Request};
        let entry = |index: usize| self.quick_actions.entries.get(index);
        match request {
            Request::New => {
                let mut ids: Vec<NodeId> = self.selection.nodes.iter().copied().collect();
                ids.sort();
                let action =
                    crate::quick_action::QuickAction::from_graph("New quick action", &self.graph, &self.layout, &ids);
                self.quick_action_editor = Some(Editor::new(action, None, self.colours()));
            }
            Request::Edit(index) => {
                if let Some(entry) = entry(index) {
                    let editor = Editor::new(entry.action.clone(), entry.file.clone(), self.colours());
                    self.quick_action_editor = Some(editor);
                }
            }
            Request::Delete(index) => {
                if let Some(file) = entry(index).and_then(|e| e.file.clone()) {
                    match std::fs::remove_file(&file) {
                        Ok(()) => log::info!("Deleted the quick action in {}", file.display()),
                        Err(e) => self.set_status(ctx, format!("Couldn't delete {}: {e}", file.display())),
                    }
                    self.quick_actions.reload(&self.config_patches);
                }
            }
            Request::Import => {
                let dialog = rfd::FileDialog::new().add_filter("Quick action", &["json"]);
                let Some(files) = dialog.set_title("Import quick actions").pick_files() else { return };
                let (imported, problems) = self.quick_actions.import(&files, &self.config_patches);
                self.quick_actions.reload(&self.config_patches);
                let plural = if imported == 1 { "" } else { "s" };
                match problems.is_empty() {
                    true => self.set_done(ctx, format!("Imported {imported} quick action{plural}")),
                    false => {
                        self.set_status(ctx, format!("Imported {imported}; couldn't import {}", problems.join("; ")))
                    }
                }
            }
            Request::OpenFolder => {
                if let Some(folder) = &self.quick_actions.folder
                    && let Err(e) = quick_actions::open_folder(folder)
                {
                    self.set_status(ctx, format!("Couldn't open {}: {e}", folder.display()));
                }
            }
        }
    }

    /// A quick action pasted (in Settings, or anywhere settings can be) opens in the editor, to be saved as one of
    /// the person's own.
    fn paste_quick_action(&mut self, ctx: &egui::Context, text: &str) {
        match crate::quick_action::QuickAction::parse(text, &self.config_patches) {
            Ok(action) => self.quick_action_editor = Some(quick_actions::Editor::new(action, None, self.colours())),
            Err(problem) => self.set_status(ctx, format!("Couldn't paste a quick action: {problem}")),
        }
    }

    /// The app shows the quick action editor, while it's open, with this.
    fn quick_action_editor(&mut self, ctx: &egui::Context) {
        let colours = self.colours();
        let Some(editor) = &mut self.quick_action_editor else { return };
        match editor.show::<A>(ctx, &self.graph, &self.layout, &self.base_directories, colours) {
            quick_actions::Outcome::Open => {}
            quick_actions::Outcome::Cancelled => self.quick_action_editor = None,
            quick_actions::Outcome::Save => {
                let action = editor.action();
                let saved = self.quick_actions.save(&action, editor.file.as_deref(), &self.config_patches);
                match saved {
                    Ok(file) => {
                        log::info!("Saved the quick action \"{}\" to {}", action.name, file.display());
                        self.quick_action_editor = None;
                        self.quick_actions.reload(&self.config_patches);
                    }
                    Err(problem) => self.set_status(ctx, problem),
                }
            }
        }
    }

    /// Record asks for a recording with this: the app bakes a snapshot recording it (planned for recording, so with its
    /// writers), whose nodes prepare for it (see `Node::prepare_for_snapshot`: writers opening their files, say) as the
    /// run's given it. The run carries on with the snapshot before until they're ready and the workers have buffers for
    /// the new plan; recording takes effect with its first pass (noticed in `keep_running`).
    fn prepare_to_record(&mut self, ctx: &egui::Context) {
        // Settings are locked while recording, so what the nodes were asked to do (an auto detect, say) stops.
        self.clear_transient();
        self.history.commit(&self.graph, &self.annotations);
        // When it's asked for, which names and dates it: now, not once the nodes are ready, which can be a while.
        let start_requested_date = chrono::Local::now();
        let base = self.base_directories.place_at(&start_requested_date);
        match &base {
            Some(base) => log::info!("Preparing to record, in {}", base),
            None => log::info!("Preparing to record"),
        }
        self.set_recording(Some(Arc::new(engine::Recording::new(base, start_requested_date))));
        ctx.request_repaint();
    }

    /// The app asks for a recording, or stops one (or cancels it, while it's preparing), with this: a new snapshot,
    /// which the run moves on to once it's ready (see `Recording`). Recording isn't an edit, so it's not undone, and
    /// doesn't count as an unsaved change.
    fn set_recording(&mut self, recording: Option<Arc<engine::Recording>>) {
        let same = match (&self.recording, &recording) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same {
            return;
        }
        let clock = self.runner.as_ref().map_or(0.0, |r| r.clock());
        match self.recording_since.take() {
            Some(since) => {
                if let Some(base) = self.base_directories.current() {
                    base.recording_stopped();
                }
                log::info!("Stopped recording after {}", clock_text(clock - since));
            }
            None if self.recording.is_some() => log::info!("Cancelled recording"),
            None => {}
        }
        self.recording = recording;
        self.bake();
    }

    /// Once the recording's taken effect (its first pass has been sent), the app counts it from then, and saves the
    /// settings with it.
    fn notice_recording(&mut self) {
        let Some(recording) = self.recording.clone().filter(|_| self.recording_since.is_none()) else { return };
        let Some(effective) = recording.effective() else { return };
        let ago = effective.at.elapsed().as_secs_f64();
        let clock = (self.runner.as_ref().map_or(0.0, |r| r.clock()) - ago).max(0.0);
        self.recording_since = Some(clock);
        if let Some(place) = recording.base_directory() {
            self.save_with_recording(place, recording.start_requested_date());
            if let Some(base) = self.base_directories.current() {
                base.recording_started(place);
            }
        }
        log::info!("Recording, from {}", clock_text(clock));
    }

    fn undo(&mut self) {
        if let Some(item) = self.history.undo() {
            self.restore(item);
        }
    }

    fn redo(&mut self) {
        if let Some(item) = self.history.redo() {
            self.restore(item);
        }
    }

    fn restore(&mut self, (graph, annotations): (Graph<N>, Annotations<A>)) {
        self.graph = graph;
        self.annotations = annotations;
        self.selection.retain_existing(&self.graph, &self.annotations);
        self.menu = None;
    }

    fn delete_selection(&mut self) {
        for id in std::mem::take(&mut self.selection.nodes) {
            self.graph.remove(id);
        }
        for id in std::mem::take(&mut self.selection.annotations) {
            self.annotations.remove(id);
        }
        if let Some(edge) = self.selection.edge.take() {
            self.graph.disconnect(edge);
        }
    }

    /// Duplicating copies the selection, and the edges between the selected nodes, a little down and to the right.
    fn duplicate_selection(&mut self) {
        let offset = |pos: [f32; 2]| [pos[0] + 30.0, pos[1] + 30.0];
        let mut copies = HashMap::new();
        for id in &self.selection.nodes {
            let Some(entry) = self.graph.get(*id) else { continue };
            let (node, pos) = (entry.node.clone(), offset(entry.pos));
            let copy = self.graph.add(node, pos);
            // A copy isn't asked to do what the original was.
            if let Some(entry) = self.graph.get_mut(copy) {
                crate::engine::clear_transient_state(entry);
            }
            copies.insert(*id, copy);
        }
        for edge in self.graph.edges().to_vec() {
            if let (Some(from), Some(to)) = (copies.get(&edge.from.node), copies.get(&edge.to.node)) {
                let mut copy = edge;
                copy.from = PortAddress { node: *from, ..edge.from };
                copy.to = PortAddress { node: *to, ..edge.to };
                let _ = self.graph.connect(copy.from, copy.to);
            }
        }
        let notes: Vec<Annotation<A>> =
            self.selection.annotations.iter().filter_map(|id| self.annotations.get(*id).cloned()).collect();
        self.selection.clear();
        self.selection.nodes.extend(copies.values());
        for note in notes {
            let id = self.annotations.add(Annotation { pos: offset(note.pos), ..note });
            self.selection.annotations.insert(id);
        }
    }

    fn select_all(&mut self) {
        self.selection.nodes = self.graph.ids().collect();
        self.selection.annotations = self.annotations.ids().collect();
    }

    /// A program gives the app `types` of base directory to choose from with this (the first in use, until another's
    /// chosen).
    pub fn with_base_directories(mut self, types: &'static [BaseDirectoryType]) -> Self {
        self.base_directories = BaseDirectories::new(types, None);
        self
    }

    /// A program has the app read what's saved through the config patches `sets` with this, in that order (see
    /// `crate::config_patching`).
    pub fn with_config_patches(mut self, sets: &'static [config_patching::PatchSet]) -> Self {
        self.config_patches = PatchSets::new(sets);
        self.quick_actions.reload(&self.config_patches);
        self
    }

    /// Tests have the basic view offer `quick_actions` (each as its file has it), without a folder, with this.
    #[cfg(test)]
    pub fn with_quick_actions(mut self, quick_actions: &'static [&'static str]) -> Self {
        self.quick_actions = quick_actions::QuickActions::from_texts(quick_actions, &self.config_patches);
        self
    }

    /// People's own quick actions are files in `folder`, which the app reads with this.
    pub fn with_quick_action_folder(mut self, folder: Option<PathBuf>) -> Self {
        self.quick_actions.folder = folder;
        self.quick_actions.reload(&self.config_patches);
        self
    }

    /// A program says what it is, in markdown, and where its source is, with this (see `Components::ABOUT`).
    pub fn with_about(mut self, text: &'static str, source: &'static str) -> Self {
        self.about_text = text;
        self.source = source;
        self
    }

    /// Acting on a node acts on the rest of the selection too, if the node's in it. This gives those nodes.
    fn selected_or(&self, id: NodeId) -> Vec<NodeId> {
        if self.selection.nodes.contains(&id) {
            let mut ids: Vec<NodeId> = self.selection.nodes.iter().copied().collect();
            ids.sort();
            ids
        } else {
            vec![id]
        }
    }

    /// The app copies nodes' settings to the clipboard with this.
    fn copy_settings(&mut self, ctx: &egui::Context, ids: &[NodeId]) {
        if ids.is_empty() {
            return;
        }
        ctx.copy_text(paste_settings::copy(&self.graph, ids, &self.config_patches));
        let what = match ids {
            [id] => self.graph.get(*id).map_or("a node".into(), |e| e.label.clone()),
            _ => format!("{} nodes", ids.len()),
        };
        self.set_done(ctx, format!("Copied the settings of {what}"));
    }

    /// Settings are pasted straight onto the node selected, if just one is; this finds it.
    fn paste_target(&self) -> Option<NodeId> {
        (self.selection.nodes.len() == 1).then(|| self.selection.nodes.iter().next().copied()).flatten()
    }

    /// Settings pasted the usual way (Ctrl/⌘ V, while nothing's being typed in) are pasted as settings, wherever the
    /// pointer is, rather than reaching the canvas as text.
    fn paste_settings_pasted(&mut self, ctx: &egui::Context) {
        let ours = |text: &str| paste_settings::is_settings(text) || crate::quick_action::is_quick_action(text);
        let pasted = |e: &egui::Event| matches!(e, egui::Event::Paste(text) if ours(text));
        let text = ctx.input_mut(|i| match i.events.iter().position(pasted).map(|at| i.events.remove(at)) {
            Some(egui::Event::Paste(text)) => Some(text),
            _ => None,
        });
        if let Some(text) = text {
            self.paste_text(ctx, &text, self.paste_target());
        }
    }

    /// The app pastes settings from the clipboard with this: straight onto `target`, if given and there's just one
    /// node's settings there; otherwise it opens the window to review them.
    fn open_paste(&mut self, ctx: &egui::Context, target: Option<NodeId>) {
        let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
        self.paste_text(ctx, &text, target);
    }

    fn paste_text(&mut self, ctx: &egui::Context, text: &str, target: Option<NodeId>) {
        if crate::quick_action::is_quick_action(text) {
            return self.paste_quick_action(ctx, text);
        }
        let paste = match paste_settings::PasteSettings::new(text, &self.graph, &self.config_patches) {
            Ok(paste) => paste,
            Err(problem) => return self.set_status(ctx, problem),
        };
        match target.and_then(|target| paste.onto(target, &self.graph)) {
            Some(Ok(pasted)) if !self.locked() => self.paste_settings(ctx, vec![pasted], Vec::new()),
            Some(Ok(_)) => self.set_status(ctx, "Settings are locked while recording"),
            Some(Err(problem)) => {
                log::warn!("Didn't paste settings: {problem}");
                self.set_status(ctx, problem);
            }
            None => self.paste = Some(paste),
        }
    }

    /// The app pastes settings onto nodes with this, logging what changed, and what was left out.
    fn paste_settings(&mut self, ctx: &egui::Context, pasted: Vec<paste_settings::Pasted<N>>, skipped: Vec<String>) {
        let count = pasted.len();
        for paste_settings::Pasted { target, node, from } in pasted {
            let Some(entry) = self.graph.get_mut(target) else { continue };
            let changes = paste_settings::changed_settings(&entry.node, &node);
            log::info!("Pasted the settings of {from} onto {}: changing {changes}", entry.label);
            entry.node = node;
        }
        for reason in &skipped {
            log::warn!("Didn't paste the settings of {reason}");
        }
        let left_out = if skipped.is_empty() { String::new() } else { format!(", leaving out {}", skipped.len()) };
        let plural = if count == 1 { "" } else { "s" };
        self.set_done(ctx, format!("Pasted settings onto {count} node{plural}{left_out} (see the console)"));
    }

    /// The app delivers the commands that have come (see `crate::commands`) with this, running or not, to each
    /// node's `Node::on_command`, and starts or stops recording as a node asks, while running. (Changes a command makes
    /// to how the graph processes are undone while recording, as any edit is: see `lock`.)
    fn deliver_commands(&mut self, ctx: &egui::Context) {
        let sent = self.commands.take();
        if sent.is_empty() {
            return;
        }
        // For a node that's just been added.
        self.ui_states.keep(&self.graph);
        let running = self.runner.is_some();
        for sent in sent {
            match sent {
                Sent::Recording(id, on) => {
                    let Some(entry) = self.graph.get(id).filter(|entry| !entry.disabled) else { continue };
                    let label = entry.label.clone();
                    if on == self.locked() || self.runner.is_none() {
                        continue;
                    }
                    let what = if on { "Recording" } else { "Stopping recording" };
                    log::info!("{what}, as {label} asked");
                    match on {
                        true => self.prepare_to_record(ctx),
                        false => self.stop_recording(),
                    }
                }
                Sent::Command(address, command) => {
                    let Ok(command) = command.downcast::<<N::Edges as engine::Edges>::Command>() else { continue };
                    let Some((to, from)) = self.graph.command_target(address) else {
                        log::info!("{address:?} isn't connected: {:?} not delivered", command.kind());
                        continue;
                    };
                    let ui_state = self.ui_states.get(&self.graph, to);
                    self.graph.command(to, from, *command, ui_state, Some(&self.commands), running);
                }
            }
        }
    }

    /// After a crash, the app says where the report is, with this, until it's dismissed.
    fn crash_window(&mut self, ctx: &egui::Context) {
        let colours = self.colours();
        let Some(report) = &self.last_crash else { return };
        let mut close = false;
        let body = |ui: &mut egui::Ui| {
            ui.label("A report of what happened, to send to whoever looks after ephys-rs, is in:");
            ui.add(egui::Label::new(egui::RichText::new(report.display().to_string()).monospace()).selectable(true));
        };
        let footer = |ui: &mut egui::Ui| {
            if ui.button("Show the report").clicked() {
                ctx.open_url(egui::OpenUrl::new_tab(crate::crash::file_url(report)));
            }
            if ui.button("Copy where it is").clicked() {
                ctx.copy_text(report.display().to_string());
            }
            close = dialog::at_right(ui, |ui| ui.button("OK").clicked());
        };
        let dismissed = dialog::show(ctx, "ephys-rs crashed last time", 560.0, colours, body, footer);
        if close || dismissed {
            self.last_crash = None;
        }
    }

    /// As the latest snapshot runs, its nodes may say something about their hardware someone should decide (see
    /// `Runner::user_decisions`). The app notices that here, to ask (see `decisions_window`).
    fn notice_decisions(&mut self) {
        let found = self.runner.as_ref().and_then(Runner::user_decisions);
        let Some((version, mut found)) = found.filter(|(version, _)| *version == self.snapshot.version) else {
            self.asking = None;
            return;
        };
        // Not what's been left as it is already.
        let left =
            |id: &NodeId, what: &String| self.left_alone.iter().any(|(node, whats)| node == id && whats.contains(what));
        found.retain(|(id, decision)| !left(id, &decision.what));
        if found.is_empty() {
            self.asking = None;
            return;
        }
        if self.asking.as_ref().is_none_or(|asking| asking.version != version) {
            log::warn!("Nodes have something to decide: asking what to do");
            self.asking = Some(user_decisions::Asking::new(version, found));
        }
    }

    /// The app asks what to do about nodes with something to decide, while it's to be decided (see
    /// `notice_decisions`). What's decided is an edit, taken into the history at once, so it's done even while settings
    /// are locked.
    fn decisions_window(&mut self, ctx: &egui::Context) {
        let colours = self.colours();
        let Some(asking) = &mut self.asking else { return };
        match asking.show(ctx, &self.graph, colours) {
            user_decisions::Outcome::Open => {}
            user_decisions::Outcome::Apply => {
                if let Some(asking) = self.asking.take() {
                    let left = asking.apply(&mut self.graph);
                    self.left_alone.extend(left);
                    self.history.commit(&self.graph, &self.annotations);
                }
            }
            user_decisions::Outcome::Stop => {
                self.asking = None;
                log::info!("Stopped, rather than decide");
                self.stop_running();
            }
        }
    }

    /// The app shows the About window with this, until it's dismissed.
    fn about_window(&mut self, ctx: &egui::Context) {
        let (text, source, colours) = (self.about_text, self.source, self.colours());
        if self.about.as_mut().is_some_and(|about| !about.show(ctx, text, source, colours)) {
            self.about = None;
        }
    }

    /// The app shows the window for pasting settings with this, while it's open, pasting them when it says to.
    fn paste_window(&mut self, ctx: &egui::Context) {
        let (colours, locked) = (self.colours(), self.locked());
        let Some(paste) = &mut self.paste else { return };
        match paste.show(ctx, &self.graph, colours, locked) {
            paste_settings::Outcome::Open => {}
            paste_settings::Outcome::Cancelled => self.paste = None,
            paste_settings::Outcome::Paste(pasted, skipped) => {
                self.paste = None;
                self.paste_settings(ctx, pasted, skipped);
            }
        }
    }

    /// The app changes mode with this: into advanced mode, bringing the graph pane to the front; out of it, closing
    /// the graph pane and bringing home to the front (see `Layout::set_mode`).
    fn show_mode(&mut self, mode: Mode) {
        self.layout.set_mode(mode);
    }

    /// The basic view offers the quick actions that apply to the graph and layout as they are; this gives them, by
    /// index.
    fn offered(&self) -> Vec<usize> {
        let state = crate::quick_action::QuickState { graph: &self.graph, layout: &self.layout };
        let hidden = &self.preferences.hidden_quick_actions;
        let entries = self.quick_actions.entries.iter().enumerate();
        let shown = entries.filter(|(_, e)| !hidden.contains(&e.action.name));
        shown.filter(|(_, e)| e.action.run(&state).is_some()).map(|(i, _)| i).collect()
    }

    /// The app does a quick action with this: it changes the graph, and opens windows, as the action says (unless it no
    /// longer applies).
    fn quick_action(&mut self, index: usize) {
        let Some(action) = self.quick_actions.entries.get(index).map(|e| &e.action) else { return };
        if self.locked() {
            return;
        }
        let state = crate::quick_action::QuickState { graph: &self.graph, layout: &self.layout };
        let Some(change) = action.run(&state) else { return };
        // A graph built from nothing is shown whole.
        let was_empty = self.graph.iter().next().is_none();
        self.graph = change.graph;
        self.layout = change.layout;
        if was_empty {
            self.canvas.frame_all();
        }
        let recording = self.recording.is_some();
        if let (Some(apply), false) = (&change.base_directory, recording) {
            self.base_directories.apply(&apply.mode);
        }
        log::info!("Quick action \"{}\": {}", action.name, change.summary);
    }

    fn perform(&mut self, ctx: &egui::Context, action: Action) {
        // What's done on the graph shows it.
        if matches!(
            action,
            Action::AddNode | Action::DrawTool(_) | Action::FrameAll | Action::ActualSize | Action::Arrange
        ) {
            self.show_mode(Mode::Advanced);
        }
        match action {
            Action::New => self.new_file(ctx),
            Action::Open => self.open_file(ctx),
            Action::OpenRecent(index) => self.open_recent(ctx, index),
            Action::Save => {
                self.save(ctx);
            }
            Action::SaveAs => {
                self.save_as(ctx);
            }
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::Duplicate => self.duplicate_selection(),
            Action::Delete => self.delete_selection(),
            Action::SelectAll => self.select_all(),
            Action::CopySettings => {
                let mut ids: Vec<NodeId> = self.selection.nodes.iter().copied().collect();
                ids.sort();
                self.copy_settings(ctx, &ids);
            }
            Action::PasteSettings => self.open_paste(ctx, self.paste_target()),
            Action::ToggleDisabled => {
                let all = self.selection.nodes.iter().all(|id| self.graph.get(*id).is_some_and(|e| e.disabled));
                for id in self.selection.nodes.clone() {
                    if let Some(entry) = self.graph.get_mut(id) {
                        entry.disabled = !all;
                    }
                }
                if let Some(edge) = self.selection.edge {
                    let disabled = self.graph.is_edge_disabled(&edge);
                    self.graph.set_edge_disabled(edge, !disabled);
                }
            }
            Action::Home => self.layout.show(Pane::Home),
            Action::Advanced => {
                let mode = if self.layout.mode == Mode::Advanced { Mode::Basic } else { Mode::Advanced };
                self.show_mode(mode);
            }
            Action::CloseHome => self.layout.hide(Pane::Home),
            Action::Arrange => {
                for (id, pos) in arrange::arrange(&self.graph) {
                    if let Some(entry) = self.graph.get_mut(id) {
                        entry.pos = pos;
                    }
                }
                self.canvas.frame_all();
            }
            Action::FrameAll => self.canvas.frame_all(),
            Action::ActualSize => self.canvas.reset_zoom(),
            Action::ResetLayout => {
                let mode = self.layout.mode;
                self.layout = Layout::default();
                self.layout.set_mode(mode);
            }
            // Goes through `confirm_close`, like closing the window.
            Action::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Action::AddNode => {
                let at = self.canvas.view_centre();
                let screen = self.add_anchor.take().unwrap_or_else(|| self.canvas.to_screen(at));
                self.menu = Some(CreateMenu::new(screen, at, None));
            }
            Action::ToggleDevTools => self.layout.toggle_dev_tools(),
            Action::Shortcuts => self.shortcuts = Some(shortcuts::ShortcutsHelp::default()),
            Action::About => self.about = Some(about::About::default()),
            Action::Settings => self.settings = Some(Default::default()),
            Action::Source => ctx.open_url(egui::OpenUrl::new_tab(self.source)),
            Action::Play => {
                if self.runner.is_some() {
                    self.stop_running();
                } else {
                    self.play();
                }
            }
            Action::Record => {
                if self.recording.is_some() {
                    self.stop_recording();
                } else {
                    if self.runner.is_none() {
                        self.play();
                    }
                    self.prepare_to_record(ctx);
                }
            }
            Action::Theme(index) => {
                self.theme = index;
                self.themes[index].apply(ctx);
            }
            Action::DrawTool(name) => {
                let Some(annotation_type) = A::Type::named(name) else { return };
                if !annotation_type.is_drawn() {
                    self.canvas.insert_chosen(annotation_type, &mut self.annotations, &mut self.selection);
                    return;
                }
                let tool = Tool::Draw(name);
                self.canvas.tool = if self.canvas.tool == tool { Tool::Select } else { tool };
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // The quick action editor is modal: the open graph behind it isn't changed by keys meant for the editor (which
        // has its own: see `quick_actions::Editor::show`).
        if self.quick_action_editor.is_some() {
            return;
        }
        let typing = ctx.egui_wants_keyboard_input() || self.menu.is_some();
        for action in Action::pressed(ctx, typing) {
            self.perform(ctx, action);
        }
        if ctx.egui_wants_keyboard_input() || self.menu.is_some() {
            return;
        }
        self.paste_settings_pasted(ctx);
        let key = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if key(Key::Enter) {
            if let Some(id) = self.selection.single() {
                self.layout.toggle(id, None);
            } else if let (Some(&id), true) = (self.selection.annotations.first(), self.selection.nodes.is_empty()) {
                self.canvas.edit_annotation(id);
            }
        }
        // Not consumed: egui's already taken the focus from what was being typed in, which goes by this to cancel.
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.selection.clear();
            self.canvas.tool = Tool::Select;
        }
        if key(Key::Tab)
            && let Some((screen, scene)) = self.canvas.pointer(ctx)
        {
            self.menu = Some(CreateMenu::new(screen, scene, None));
        }
    }

    /// Each frame, the app keeps the runner on the latest snapshot with this (see `Runner::update`).
    fn keep_running(&mut self, ctx: &egui::Context) {
        self.notice_recording();
        let plan = &self.snapshot.plan;
        self.last_run.take_if(|last| !last.plan.same_shape(plan));
        let Some(runner) = &self.runner else { return };
        let snapshot = &self.snapshot;
        let same_buffers = runner.update(snapshot);
        // Marking what changed, for the dev tools' chart.
        if let Some(before) = self.ran.take_if(|ran| ran.version != snapshot.version) {
            if let Some((label, detail)) = describe_change(&before, snapshot) {
                use frame_times::MarkKind;
                let kind = if before.recording.is_some() != snapshot.recording.is_some() {
                    MarkKind::Recording
                } else if same_buffers {
                    MarkKind::Version
                } else {
                    MarkKind::NewBuffers
                };
                let label = match kind {
                    MarkKind::Recording => label,
                    MarkKind::NewBuffers => format!("v{} new buffers", snapshot.version),
                    MarkKind::Version => format!("v{}", snapshot.version),
                };
                self.frame_times.mark(snapshot.version, kind, label, detail);
            }
            self.ran = Some(snapshot.clone());
        }
        for first in runner.first_uses() {
            self.frame_times.first_use(first.version, first.sequence, first.at);
        }
        ctx.request_repaint_after(FRAME_INTERVAL);
    }

    /// The app draws the status bar with this, which returns whether the run's stats were clicked (to open the dev
    /// tools), and whether the count of errors and warnings was (to open the console).
    fn status_bar(&self, ui: &mut egui::Ui) -> (bool, bool) {
        let now = ui.input(|i| i.time);
        let (mut clicked, mut problems_clicked) = (false, false);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(crate::full_version()).on_hover_text("The version of this build, and of ephys-rs in it");
                let colours = self.colours().chrome();
                let (errors, warnings) = self.problems;
                for (symbol, count, name, colour) in
                    [("⚠", warnings, "warning", colours.warning), ("✖", errors, "error", colours.error)]
                {
                    if count > 0 {
                        let plural = if count == 1 { "" } else { "s" };
                        let text = RichText::new(format!("{symbol} {count} {name}{plural}")).color(colour);
                        let response = ui.add(egui::Label::new(text).selectable(false).sense(egui::Sense::click()));
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let response = response.on_hover_text("So far this session: click to see them in the console");
                        problems_clicked |= response.clicked();
                    }
                }
                if let Some(runner) = &self.runner {
                    ui.separator();
                    #[cfg(test)]
                    let shown = self.shown_stats.clone().unwrap_or_else(|| runner.stats());
                    #[cfg(not(test))]
                    let shown = runner.stats();
                    let stats = ui.scope(|ui| self.run_stats(ui, &shown)).response.rect;
                    // Watched rather than made a button, so the stats keep their own tooltips.
                    if ui.rect_contains_pointer(stats) {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        clicked = ui.input(|i| i.pointer.primary_clicked());
                    }
                }
                // In what's left: anything after this layout would be past the right-hand end.
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    self.status_message(ui, now);
                });
            });
        });
        (clicked, problems_clicked)
    }

    /// The status bar says what's just happened.
    fn status_message(&self, ui: &mut egui::Ui, now: f64) {
        if let Some(status) = self.status.as_ref().filter(|status| now < status.until) {
            let colours = self.colours().chrome();
            let colour = if status.ok { colours.success } else { colours.warning };
            ui.label(RichText::new(&status.message).color(colour));
        }
    }

    /// The status bar says how the run is going: workers, passes and their timing, and memory.
    fn run_stats(&self, ui: &mut egui::Ui, stats: &Stats) {
        let colours = self.colours().chrome();
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        // Right to left.
        if stats.dropped > 0 {
            let dropped = ui.label(RichText::new(format!("{} dropped", stats.dropped)).color(colours.warning));
            dropped.on_hover_text("Passes skipped because the workers couldn't keep up");
            ui.separator();
        }
        ui.label(format!("{:.1} MB", stats.memory as f64 / 1e6)).on_hover_text("Memory for the workers' buffers");
        ui.separator();
        ui.label(format!("lag {:.1} ms", ms(stats.max_lag))).on_hover_text(
            "Longest time in the last second between a pass's data being due and the pass being processed",
        );
        ui.separator();
        ui.label(format!("pass {:.2} ms avg, {:.2} max", ms(stats.mean_time), ms(stats.max_time)))
            .on_hover_text("How long passes took to run, over the last second");
        ui.separator();
        ui.label(format!("{} passes/s", stats.passes_per_second));
        ui.separator();
        ui.label(format!("{} workers ({} busy)", stats.workers, stats.busy));
        ui.label(RichText::new("Running").color(colours.success)).on_hover_text(format!(
            "{} passes run, of {:.0} ms each",
            stats.completed,
            engine::PASS_DURATION * 1000.0
        ));
    }

    /// Node windows can float over everything else, styled like docked ones: a tab bar with the one tab, rather than a
    /// window title bar. The app draws them with this.
    fn floating_windows(
        &mut self,
        ctx: &egui::Context,
        resolved: &Resolved<N::Edges>,
        events: &mut Vec<Event>,
        ticked: &mut docking::Ticked,
    ) {
        let locked = self.locked();
        let colours = self.colours();
        let advanced = self.layout.mode == Mode::Advanced;
        let base = self.base_directories.place();
        for id in self.layout.floating() {
            let started = Instant::now();
            let Some(entry) = self.graph.get(id) else { continue };
            let size = entry.node.window_size();
            let beside = self.canvas.to_screen(egui::pos2(entry.pos[0] + NODE_WIDTH + 20.0, entry.pos[1]));
            let title = entry.label.clone();
            let colour = style::category_colour(entry.node.info().category);
            let mut clicks = docking::HeaderClicks::default();
            let response = egui::Window::new(&title)
                .id(Id::unique(("node-window", id)))
                .title_bar(false)
                .collapsible(false)
                .frame(egui::Frame::window(&ctx.global_style()).inner_margin(0).corner_radius(2))
                .default_pos(beside)
                .default_size(size)
                .resizable(true)
                .show(ctx, |ui| {
                    let shared = shared(&self.runner, &self.last_run);
                    let ui_state = self.ui_states.get(&self.graph, id);
                    clicks = docking::floating_header(ui, &title, colour);
                    egui::Frame::new().inner_margin(docking::PANE_MARGIN).show(ui, |ui| {
                        docking::node_ui(
                            ui,
                            &mut self.graph,
                            resolved,
                            colours,
                            self.runner.is_some(),
                            shared.as_deref(),
                            ui_state,
                            base.as_ref(),
                            locked,
                            advanced,
                            id,
                            events,
                            ticked,
                            Some(&self.commands),
                        );
                    });
                });
            if let Some(response) = response
                && (response.response.clicked() || response.response.drag_started())
            {
                self.selection.only(id);
            }
            if clicks.close {
                events.push(Event::ToggleWindow(id, None));
            }
            if clicks.dock {
                self.layout.dock(id, None);
            }
            // Timed as the window, as it is when docked.
            self.frame_times.add(&title, ms_since(started));
        }
    }

    fn handle(&mut self, ctx: &egui::Context, event: Event) {
        match event {
            Event::OpenMenu { screen, scene, from } => self.menu = Some(CreateMenu::new(screen, scene, from)),
            Event::ToggleWindow(id, from) => self.layout.toggle(id, from),
            Event::OpenWindow(id, from) => self.layout.open(id, from),
            Event::FloatWindow(id) => self.layout.float(id),
            Event::Duplicate(id) => {
                if !self.selection.nodes.contains(&id) {
                    self.selection.only(id);
                }
                self.duplicate_selection();
            }
            Event::Disconnect(id) => {
                for edge in self.graph.edges().to_vec() {
                    if edge.from.node == id || edge.to.node == id {
                        self.graph.disconnect(edge);
                    }
                }
            }
            Event::Delete(id) => {
                if !self.selection.nodes.contains(&id) {
                    self.selection.only(id);
                }
                self.delete_selection();
            }
            Event::DeleteAnnotation(id) => {
                self.annotations.remove(id);
                self.selection.annotations.remove(&id);
            }
            Event::Status(message) => self.set_status(ctx, message),
            Event::QuickAction(index) => self.quick_action(index),
            Event::ManageQuickActions => {
                self.settings = Some(preferences::SettingsWindow { section: preferences::Section::QuickActions });
            }
            Event::Perform(action, anchor) => {
                if anchor.is_some() {
                    self.add_anchor = anchor;
                }
                self.perform(ctx, action);
            }
            Event::SetDisabled(id, disabled) => {
                for id in self.selected_or(id) {
                    if let Some(entry) = self.graph.get_mut(id) {
                        entry.disabled = disabled;
                    }
                }
            }
            Event::SetEdgeDisabled(edge, disabled) => self.graph.set_edge_disabled(edge, disabled),
            Event::DeleteEdge(edge) => self.graph.disconnect(edge),
            Event::CopySettings(ids) => self.copy_settings(ctx, &ids),
            Event::PasteSettings(target) => self.open_paste(ctx, target),
            Event::ShowInBasic(id, shown) => {
                if let Some(entry) = self.graph.get_mut(id) {
                    entry.show_in_basic_override = Some(shown);
                }
            }
        }
    }

    fn create_menu(&mut self, ctx: &egui::Context, resolved: &Resolved<N::Edges>) {
        let Some(menu) = &mut self.menu else { return };
        let (choice, keep) = menu.show(ctx, &self.graph, resolved, &self.hidden.nodes);
        let (scene, from) = (menu.scene, menu.from);
        if !keep {
            self.menu = None;
        }
        let Some(choice) = choice else { return };
        let (added, connected) = create_menu::add_chosen(&mut self.graph, resolved, choice, scene, from);
        if let Some(id) = added {
            self.selection.only(id);
        }
        if let Err(problem) = connected {
            self.set_status(ctx, problem);
        }
    }

    /// On macOS, the menus are in the system's menu bar, rather than in the window. This says whether they are.
    fn native_menu(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.mac_menu.is_some();
        #[cfg(not(target_os = "macos"))]
        false
    }

    /// The app asks before closing with unsaved changes, with this.
    fn confirm_close(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.confirm_discard(ctx, "closing") {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.frame_times.begin(self.last_cpu.take());
        let started = Instant::now();
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.events.iter().any(preferences::is_input)) {
            self.last_input = Instant::now();
            #[cfg(test)]
            {
                self.idle_extra = std::time::Duration::ZERO;
            }
        }
        self.shortcuts(&ctx);
        #[cfg(target_os = "macos")]
        for action in self.mac_menu.as_ref().map(|m| m.actions()).unwrap_or_default() {
            self.perform(&ctx, action);
        }
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.mac_menu {
            menu.sync(|a| self.checked(a) == Some(true));
        }
        #[cfg(target_os = "macos")]
        if let Some(menu) = &mut self.mac_menu {
            menu.show_recent(&self.recent);
        }
        self.graph.prune_edges();
        self.selection.retain_existing(&self.graph, &self.annotations);
        self.layout.retain_nodes(&self.graph);
        self.layout.show_annotation_pane(!self.selection.annotations.is_empty());
        let resolved = self.graph.resolve();
        let open_windows = self.layout.open_windows();
        self.canvas.colours = self.colours();
        self.frame_times.add("Upkeep", ms_since(started));

        let started = Instant::now();
        self.confirm_close(&ctx);
        let mut chosen = None;
        // The chrome has colours of its own, in some themes: its panels are filled with them, and drawn in them.
        let chrome = self.colours().chrome.map(|colours| {
            let mut style = egui::Style::clone(ui.style());
            style.visuals = colours.visuals();
            style
        });
        let chrome_panel = |panel: egui::Panel| match &chrome {
            Some(style) => panel.frame(egui::Frame::side_top_panel(style)),
            None => panel,
        };
        // Just the panel's own `Ui` (`ui.set_visuals` would be the `Context`'s, for everything).
        let in_chrome = |ui: &mut egui::Ui| {
            if let Some(style) = &chrome {
                *ui.visuals_mut() = style.visuals.clone();
            }
        };
        if !self.native_menu() {
            chrome_panel(egui::Panel::top("menu_bar")).show(ui, |ui| {
                in_chrome(ui);
                chosen = self.menu_bar(ui);
            });
        }
        chrome_panel(egui::Panel::top("toolbar")).show(ui, |ui| {
            in_chrome(ui);
            chosen = chosen.or(self.toolbar(ui));
        });
        if let Some(action) = chosen {
            self.perform(&ctx, action);
        }
        self.frame_times.add("Menus and toolbar", ms_since(started));
        let started = Instant::now();
        // Fixed in tests, which share a log, so their snapshots don't show each other's.
        if !cfg!(test) {
            self.problems = crate::console::totals();
        }
        let (stats_clicked, problems_clicked) = chrome_panel(egui::Panel::bottom("status"))
            .show(ui, |ui| {
                in_chrome(ui);
                self.status_bar(ui)
            })
            .inner;
        self.frame_times.add("Status bar", ms_since(started));
        // Shown, and brought to the front of its group if it's behind another tab.
        if stats_clicked || problems_clicked {
            if self.layout.is_shown(Pane::DevTools) {
                self.layout.show(Pane::DevTools);
            } else {
                self.layout.toggle_dev_tools();
            }
        }
        if problems_clicked {
            self.dev_tools.focus_console();
        }
        let mut events = Vec::new();
        // Panes don't paint their own backgrounds, so this shows behind them.
        let colours = self.colours();
        let background = egui::Frame::NONE.fill(colours.surface);
        let locked = self.locked();
        let mut ticked = docking::Ticked::default();
        let mut timings = Vec::new();
        let graph_tools = self.graph_tools();
        let base = self.base_directories.place();
        let offered = self.offered();
        let shared = shared(&self.runner, &self.last_run);
        egui::CentralPanel::default().frame(background).show(ui, |ui| {
            let mut panes = Panes {
                hidden_annotations: &self.hidden.annotations,
                graph: &mut self.graph,
                annotations: &mut self.annotations,
                resolved: &resolved,
                colours,
                home_image: self.themes[self.theme].home_image,
                runner: self.runner.as_ref(),
                shared: shared.as_deref(),
                ui_states: &self.ui_states,
                commands: &self.commands,
                base_directory: base.as_ref(),
                snapshot: &self.snapshot,
                mode: self.layout.mode,
                graph_tools,
                quick_actions: &self.quick_actions.entries,
                offered: &offered,
                workers: self.workers,
                locked,
                dev_tools: &mut self.dev_tools,
                canvas: &mut self.canvas,
                selection: &mut self.selection,
                open_windows: &open_windows,
                recent: &self.recent,
                events: &mut events,
                ticked: &mut ticked,
                frame_times: &self.frame_times,
                timings: &mut timings,
            };
            self.layout.ui(ui, &mut panes);
        });
        for (part, ms) in timings {
            self.frame_times.add(&part, ms);
        }
        self.floating_windows(&ctx, &resolved, &mut events, &mut ticked);
        let started = Instant::now();
        self.tick_nodes(&ctx, ticked);
        self.ticked_since_logic = true;
        for event in events {
            self.handle(&ctx, event);
        }
        self.create_menu(&ctx, &resolved);
        self.paste_window(&ctx);
        self.crash_window(&ctx);
        self.decisions_window(&ctx);
        self.about_window(&ctx);
        let colours = self.colours();
        if let Some(help) = &mut self.shortcuts {
            let in_graph = self.graph.iter().map(|(_, entry)| entry.node.node_type()).collect();
            if !help.show(&ctx, colours, &in_graph) {
                self.shortcuts = None;
            }
        }
        self.settings_window(&ctx);
        self.quick_action_editor(&ctx);
        self.unattended_ui(&ctx);
        self.upkeep(&ctx);
        self.frame_times.add("Upkeep", ms_since(started));
    }

    /// The app does its work that isn't drawing here: before each frame, and while the window's hidden (minimised, say)
    /// whenever something's asked for the app to be woken (see `eframe::App::logic`). It takes what's come from runs
    /// and nodes' threads, calls on the nodes while nothing's drawn (see `Node::on_gui_tick`), stops what's unattended,
    /// and keeps the run up to date.
    pub fn logic(&mut self, ctx: &egui::Context) {
        // Keep (and echo) what's been logged, so the log's queue doesn't fill.
        crate::console::drain();
        self.commands.wake(ctx);
        self.deliver_commands(ctx);
        self.notice_decisions();
        // Drawing a frame calls on every node; while the window's hidden, nothing's drawn, so the app calls on them here.
        if !std::mem::replace(&mut self.ticked_since_logic, false) {
            self.tick_nodes(ctx, docking::Ticked::default());
        }
        self.stop_unattended();
        self.upkeep(ctx);
    }

    /// The app takes what's changed (in the GUI, by nodes or from commands, which it delivers first) into the history,
    /// unless it's locked, and keeps the run up to date with it.
    fn upkeep(&mut self, ctx: &egui::Context) {
        self.deliver_commands(ctx);
        self.lock(ctx);
        self.history.record(&self.graph, &self.annotations, ctx);
        self.bake_edits();
        self.keep_running(ctx);
    }

    /// Each frame, the app calls on each node it hasn't called on to draw its window (those not in `ticked`), with
    /// nothing to draw in (see `Node::on_gui_tick`), each with its state on the GUI's side and where it sends commands,
    /// as its window has (to set one thing off once another's done, say).
    fn tick_nodes(&mut self, ctx: &egui::Context, ticked: docking::Ticked) {
        self.ui_states.keep(&self.graph);
        let resolved = self.graph.resolve();
        let shared = shared(&self.runner, &self.last_run);
        let (colours, base, running, locked) =
            (self.colours(), self.base_directories.place(), self.runner.is_some(), self.locked());
        let advanced = self.layout.mode == Mode::Advanced;
        let mut events = Vec::new();
        for id in self.graph.ids().filter(|id| !ticked.nodes.contains(id)).collect::<Vec<_>>() {
            let (Some(state), Some(ui_state)) = (resolved.get(&id), self.ui_states.get(&self.graph, id)) else {
                continue;
            };
            let Some(mut tools) = node_tools::NodeTools::new(&self.graph, id, advanced, &mut events) else {
                continue;
            };
            let inputs = &state.input_streams;
            self.graph.edit_sending(
                id,
                inputs,
                colours,
                shared.as_deref(),
                Some(ui_state),
                base.as_ref(),
                running,
                locked,
                Some(&mut tools),
                Some(&self.commands),
                |node, context| node.on_gui_tick(None, context),
            );
        }
        for event in events {
            self.handle(ctx, event);
        }
    }
}

/// The dev tools' chart marks what changed from one snapshot to the next, as it runs: a short label, and the detail;
/// nothing if only how the graph's shown changed (nodes moved, say).
fn describe_change<N: NodesEnum>(
    before: &engine::Snapshot<N>,
    after: &engine::Snapshot<N>,
) -> Option<(String, String)> {
    let mut changes = Vec::new();
    let mut label = "changed".to_owned();
    match (before.recording.is_some(), after.recording.is_some()) {
        (false, true) => {
            changes.push("Recording started".to_owned());
            label = "recording".into();
        }
        (true, false) => {
            changes.push("Recording stopped".to_owned());
            label = "stopped recording".into();
        }
        _ => {}
    }
    let (old, new) = (&before.graph, &after.graph);
    let names = |graph: &Graph<N>, ids: Vec<NodeId>| -> String {
        ids.iter().filter_map(|id| graph.get(*id).map(|e| e.label.clone())).collect::<Vec<_>>().join(", ")
    };
    let added: Vec<NodeId> = new.iter().map(|(id, _)| id).filter(|id| !old.contains(*id)).collect();
    let removed: Vec<NodeId> = old.iter().map(|(id, _)| id).filter(|id| !new.contains(*id)).collect();
    let changed: Vec<NodeId> =
        new.iter().filter(|(id, e)| old.get(*id).is_some_and(|o| o.node != e.node)).map(|(id, _)| id).collect();
    if !added.is_empty() {
        changes.push(format!("Added {}", names(new, added)));
    }
    if !removed.is_empty() {
        changes.push(format!("Removed {}", names(old, removed)));
    }
    if !changed.is_empty() {
        changes.push(format!("Settings of {}", names(new, changed)));
    }
    let switched = |disabled: bool| -> Vec<NodeId> {
        new.iter()
            .filter(|(id, e)| e.disabled == disabled && old.get(*id).is_some_and(|o| o.disabled != disabled))
            .map(|(id, _)| id)
            .collect()
    };
    let (disabled, enabled) = (switched(true), switched(false));
    if !disabled.is_empty() {
        changes.push(format!("Disabled {}", names(new, disabled)));
    }
    if !enabled.is_empty() {
        changes.push(format!("Enabled {}", names(new, enabled)));
    }
    let edges_switched = |disabled: bool| {
        new.edges()
            .iter()
            .filter(|e| old.edges().contains(e))
            .filter(|e| new.is_edge_disabled(e) == disabled && old.is_edge_disabled(e) != disabled)
            .count()
    };
    for (count, what) in [(edges_switched(true), "disabled"), (edges_switched(false), "enabled")] {
        if count > 0 {
            changes.push(format!("{count} connection{} {what}", if count == 1 { "" } else { "s" }));
        }
    }
    let connected = new.edges().iter().filter(|e| !old.edges().contains(e)).count();
    let disconnected = old.edges().iter().filter(|e| !new.edges().contains(e)).count();
    if connected > 0 {
        changes.push(format!("{connected} connected"));
    }
    if disconnected > 0 {
        changes.push(format!("{disconnected} disconnected"));
    }
    (!changes.is_empty()).then(|| (label, format!("Version {}: {}", after.version, changes.join("; "))))
}

/// The app times parts of a frame in milliseconds since `start`.
fn ms_since(start: Instant) -> f32 {
    start.elapsed().as_secs_f32() * 1000.0
}

impl<N: NodesEnum, A: AnnotationsEnum> eframe::App for App<N, A> {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        App::logic(self, ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.last_cpu = frame.info().cpu_usage;
        self.show(ui);
    }

    /// The app clears behind everything in the theme's colours (eframe's default is near black whatever the theme).
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.colours().surface.to_normalized_gamma_f32()
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, THEME_KEY, &self.themes[self.theme].name);
        eframe::set_value(storage, BASE_DIRECTORY_KEY, &self.base_directories.save());
        eframe::set_value(storage, VERSIONS_KEY, &self.config_patches.versions());
        eframe::set_value(storage, RECENT_KEY, &self.recent);
        eframe::set_value(storage, PREFERENCES_KEY, &self.preferences);
        for global in N::global_settings_types() {
            global.save(storage);
        }
    }
}

/// The clocks show times as "1:02:03.4", or "02:03.4" under an hour.
fn clock_text(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0) as u64;
    let (hours, minutes, seconds, tenths) = (tenths / 36000, tenths / 600 % 60, tenths / 10 % 60, tenths % 10);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}.{tenths}")
    } else {
        format!("{minutes:02}:{seconds:02}.{tenths}")
    }
}

/// The warning names what's to stop: if acquisition, whether recording too.
fn unattended_what(stopping: preferences::Stopping, recording: bool) -> &'static str {
    match stopping {
        preferences::Stopping::Recording => "Recording",
        preferences::Stopping::Acquisition if recording => "Acquisition and recording",
        preferences::Stopping::Acquisition => "Acquisition",
    }
}

/// The app keeps each node's state on the GUI's side (see `Node::UiState`) by node, with the type of node it's for, as
/// a file opened can have other nodes with the same ids.
pub(crate) struct UiStates<N: NodesEnum>(HashMap<NodeId, (N::Type, crate::engine::UiStateCell)>);

impl<N: NodesEnum> Default for UiStates<N> {
    fn default() -> Self {
        UiStates(HashMap::new())
    }
}

impl<N: NodesEnum> UiStates<N> {
    /// Node `id`'s state, if it's kept, for a node of its type.
    pub(crate) fn get(&self, graph: &Graph<N>, id: NodeId) -> Option<&crate::engine::UiStateCell> {
        let (kind, state) = self.0.get(&id)?;
        (graph.get(id)?.node.node_type() == *kind).then_some(state)
    }

    /// The app keeps one for each of `graph`'s nodes, as it starts for those without one, letting go of the rest.
    fn keep(&mut self, graph: &Graph<N>) {
        let kind = |id: NodeId| graph.get(id).map(|entry| entry.node.node_type());
        self.0.retain(|id, (of, _)| kind(*id) == Some(*of));
        for (id, entry) in graph.iter() {
            self.0.entry(id).or_insert_with(|| (entry.node.node_type(), entry.node.new_ui_state().into()));
        }
    }
}

/// Once a run's stopped, the app keeps what it shared, for the windows to go on showing as it was, until the next run,
/// or until the graph changes in a way that would need new buffers, and what's kept might no longer fit it.
struct LastRun<N: NodesEnum> {
    shared: Arc<engine::SharedByNode>,
    plan: Arc<engine::Plan<N>>,
}

/// Windows find what the nodes' passes share with the GUI here: the run's, or the last run's.
fn shared<N: NodesEnum>(
    runner: &Option<Runner<N>>,
    last_run: &Option<LastRun<N>>,
) -> Option<Arc<engine::SharedByNode>> {
    runner.as_ref().map(Runner::shared).or_else(|| last_run.as_ref().map(|last| last.shared.clone()))
}

/// The undo history keeps the graph (with its settings) and the annotations as each edit left them. The app bakes
/// snapshots from the current item, and the run (see `App::bake`).
struct HistoryItem<N: NodesEnum, A> {
    graph: Arc<Graph<N>>,
    annotations: Arc<Annotations<A>>,
}

/// Undo and redo step between history items. The app takes a new one whenever anything has changed (including node
/// settings) and no one's mid-gesture (dragging, or typing in a field), so a whole drag or edit undoes in one step.
struct History<N: NodesEnum, A> {
    current: HistoryItem<N, A>,
    undo: std::collections::VecDeque<HistoryItem<N, A>>,
    redo: Vec<HistoryItem<N, A>>,
}

const HISTORY_LIMIT: usize = 200;

impl<N: NodesEnum, A: AnnotationsEnum> History<N, A> {
    fn new(graph: &Graph<N>, annotations: &Annotations<A>) -> Self {
        let current = HistoryItem { graph: Arc::new(graph.clone()), annotations: Arc::new(annotations.clone()) };
        History { current, undo: Default::default(), redo: Vec::new() }
    }

    fn record(&mut self, graph: &Graph<N>, annotations: &Annotations<A>, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() {
            self.commit(graph, annotations);
        }
    }

    /// The history takes a new item with this if anything has changed, even mid-gesture.
    fn commit(&mut self, graph: &Graph<N>, annotations: &Annotations<A>) {
        let (same_graph, same_annotations) = (*graph == *self.current.graph, *annotations == *self.current.annotations);
        if same_graph && same_annotations {
            return;
        }
        // What hasn't changed is shared, so only a changed graph is baked again (see `App::bake_edits`).
        let graph = if same_graph { self.current.graph.clone() } else { Arc::new(graph.clone()) };
        let annotations =
            if same_annotations { self.current.annotations.clone() } else { Arc::new(annotations.clone()) };
        let item = HistoryItem { graph, annotations };
        self.undo.push_back(std::mem::replace(&mut self.current, item));
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Clears the transient state of the current history item's nodes (see `Node::clear_transient_state`), as if the
    /// nodes had never been asked to do anything.
    fn clear_transient(&mut self) {
        let mut graph = (*self.current.graph).clone();
        graph.clear_transient_state();
        if graph != *self.current.graph {
            self.current.graph = Arc::new(graph);
        }
    }

    /// Restores the current item, for undo and redo, with its nodes' transient state cleared (see
    /// `Node::clear_transient_state`), so restoring an item doesn't start anything again. The item itself is changed to
    /// match, so the restored graph isn't taken as an edit.
    fn restored(&mut self) -> (Graph<N>, Annotations<A>) {
        self.clear_transient();
        ((*self.current.graph).clone(), (*self.current.annotations).clone())
    }

    fn undo(&mut self) -> Option<(Graph<N>, Annotations<A>)> {
        let previous = self.undo.pop_back()?;
        self.redo.push(std::mem::replace(&mut self.current, previous));
        Some(self.restored())
    }

    fn redo(&mut self) -> Option<(Graph<N>, Annotations<A>)> {
        let next = self.redo.pop()?;
        self.undo.push_back(std::mem::replace(&mut self.current, next));
        Some(self.restored())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeType;
    use crate::engine::PortRole;
    use crate::layout::WindowState;
    use crate::standard::themes::THEMES;
    use crate::{AnnotationTypes, Nodes};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;

    /// Tests run the app on the example graph (which they don't save). Running with UPDATE_SNAPSHOTS=1 accepts changes;
    /// see tests/snapshots/.
    type TestApp = App<Nodes, AnnotationTypes>;

    mod tour;

    fn example() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rig.json")
    }

    /// Tests run a frame of the app as eframe does: its logic, then its UI.
    fn run_app(ui: &mut egui::Ui, app: &mut TestApp) {
        app.logic(&ui.ctx().clone());
        app.show(ui);
    }

    fn harness() -> Harness<'static, TestApp> {
        let mut app = TestApp::new(THEMES)
            .with_quick_actions(crate::components::quick_actions::QUICK_ACTIONS)
            .with_base_directories(crate::components::BASE_DIRECTORIES)
            .with_config_patches(crate::components::CONFIG_PATCHES)
            .with_about(
                <crate::components::ChenNeuro as Components>::ABOUT,
                <crate::components::ChenNeuro as Components>::SOURCE,
            );
        app.open_path(example());
        // Most tests work on the graph.
        app.layout.set_mode(Mode::Advanced);
        assert!(app.status.is_none(), "the example opens");
        let (renderer, gpu) = super::gpu::test_renderer();
        let mut harness = Harness::builder().with_size([1400.0, 850.0]).renderer(renderer).build_ui_state(run_app, app);
        super::gpu::install(&harness.ctx, &gpu);
        harness.run_steps(3);
        harness
    }

    /// Tests add an annotation below the example's nodes, and frame them all, with this.
    fn with_annotation(
        harness: &mut Harness<TestApp>,
        kind: AnnotationTypes,
        pos: [f32; 2],
        size: [f32; 2],
    ) -> crate::annotation::AnnotationId {
        let id = harness.state_mut().annotations.add(crate::annotation::Annotation { pos, size, kind });
        harness.state_mut().canvas.frame_all();
        harness.run_steps(3);
        id
    }

    fn node_named(app: &TestApp, label: &str) -> NodeId {
        app.graph.iter().find(|(_, e)| e.label == label).map(|(id, _)| id).expect("node")
    }

    /// Tests find the screen position of a point given relative to a node's top-left corner, in scene units, with this.
    fn on_node(harness: &Harness<TestApp>, label: &str, offset: [f32; 2]) -> egui::Pos2 {
        let app = harness.state();
        let pos = app.graph.get(node_named(app, label)).unwrap().pos;
        app.canvas.to_screen(egui::pos2(pos[0] + offset[0], pos[1] + offset[1]))
    }

    fn pointer(harness: &mut Harness<TestApp>, pos: egui::Pos2, pressed: Option<bool>) {
        harness.event(egui::Event::PointerMoved(pos));
        if let Some(pressed) = pressed {
            let button = egui::PointerButton::Primary;
            harness.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
        }
        harness.run_steps(2);
    }

    /// A node's first output port is here, on its right edge.
    const FIRST_OUTPUT: [f32; 2] = [NODE_WIDTH, canvas::HEADER + 5.0 + 11.0];

    #[test]
    fn example_graph() {
        let mut harness = harness();
        harness.snapshot("graph_example");
    }

    #[test]
    fn drawing_a_sticky_note() {
        let mut harness = harness();
        let notes = harness.state().annotations.ids().count();
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::DrawTool("Sticky Note"));
        let start = on_node(&harness, "Camera", [0.0, 140.0]);
        pointer(&mut harness, start, Some(true));
        pointer(&mut harness, start + egui::vec2(100.0, 50.0), None);
        pointer(&mut harness, start + egui::vec2(220.0, 110.0), None);
        harness.snapshot("graph_drawing_note");
        pointer(&mut harness, start + egui::vec2(220.0, 110.0), Some(false));

        let app = harness.state();
        assert_eq!(app.annotations.ids().count(), notes + 1);
        assert_eq!(app.canvas.tool, Tool::Select, "back to selecting once drawn");
        let id = *app.selection.annotations.first().expect("the new note is selected");
        let size = app.annotations.get(id).unwrap().size;
        assert!(size[0] > 150.0 && size[1] > 70.0, "drawn to the dragged size, got {size:?}");
    }

    #[test]
    fn legend_collapses() {
        let mut harness = harness();
        assert!(harness.state().canvas.legend_open);
        harness.get_by_label("Legend").click();
        harness.run_steps(2);
        assert!(!harness.state().canvas.legend_open);
        harness.snapshot("graph_legend_collapsed");
    }

    #[test]
    fn the_legends_eye_hides_settings() {
        let mut harness = harness();
        let edge = |h: &Harness<TestApp>, data_stream: bool| {
            *h.state().graph.edges().iter().find(|e| e.carries_data_stream() == data_stream).unwrap()
        };
        let (settings, data) = (edge(&harness, false), edge(&harness, true));
        harness.state_mut().selection.edge = Some(settings);
        harness.get_by_label("Hide settings").click();
        harness.run_steps(2);
        assert!(!harness.state().canvas.settings_shown);
        assert_eq!(harness.state().selection.edge, None, "nothing hidden stays selected, for Delete to remove");
        harness.snapshot("graph_settings_hidden");
        assert!(harness.state().graph.edges().contains(&settings), "only hidden");

        // A data edge stays selected.
        harness.state_mut().selection.edge = Some(data);
        harness.get_by_label("Show settings").click();
        harness.run_steps(2);
        harness.get_by_label("Hide settings").click();
        harness.run_steps(2);
        assert_eq!(harness.state().selection.edge, Some(data));
    }

    #[test]
    fn legend_lists_only_edge_types_on_the_graph() {
        let names = |graph: &Graph<Nodes>| -> Vec<(&str, Vec<&str>)> {
            canvas::legend_entries::<Nodes>(&graph.resolve())
                .into_iter()
                .map(|(section, _, kinds)| (section, kinds.iter().map(|k| k.name).collect()))
                .collect()
        };
        let mut graph = Graph::<Nodes>::default();
        assert!(names(&graph).is_empty(), "nothing to explain on an empty graph");
        let camera = NodeType::Camera;
        graph.add(Nodes::create(camera), [0.0, 0.0]);
        assert_eq!(names(&graph), vec![("Data", vec!["video", "camera stats"]), ("Settings", vec!["camera"])]);
        let detector = NodeType::SpikeDetector;
        graph.add(Nodes::create(detector), [0.0, 0.0]);
        assert_eq!(
            names(&graph),
            vec![
                ("Data", vec!["continuous", "spikes", "video", "camera stats"]),
                ("Settings", vec!["thresholds", "camera"])
            ]
        );
    }

    #[test]
    fn light_theme() {
        let mut harness = harness();
        // From the toolbar's theme button.
        harness.get_by_label("Theme").click();
        harness.run_steps(2);
        harness.snapshot("toolbar_theme_menu");
        harness.get_by_label("Light").click();
        harness.run_steps(3);
        assert_eq!(THEMES[harness.state().theme].name, "Light");
        harness.snapshot("graph_light");
    }

    #[test]
    fn zoomed_in_text_stays_sharp() {
        let mut harness = harness();
        let at = on_node(&harness, "Spike Detector", [100.0, 40.0]);
        pointer(&mut harness, at, None);
        harness.event(egui::Event::Zoom(2.5));
        harness.run_steps(2);
        harness.snapshot("graph_zoomed");
    }

    #[test]
    fn dragging_a_wire_highlights_compatible_ports() {
        let mut harness = harness();
        let start = on_node(&harness, "Acquisition Board", FIRST_OUTPUT);
        pointer(&mut harness, start, Some(true));
        pointer(&mut harness, start + egui::vec2(80.0, -80.0), None);
        pointer(&mut harness, start + egui::vec2(150.0, -170.0), None);
        harness.snapshot("graph_dragging_wire");

        // Dropped on empty canvas: offers what could go there, then adds and connects the choice.
        pointer(&mut harness, start + egui::vec2(150.0, -170.0), Some(false));
        assert!(harness.state().menu.is_some());
        harness.snapshot("graph_create_menu");
        let edges = harness.state().graph.edges().len();
        harness.get_by_label("Continuous Gain").click();
        harness.run_steps(2);
        let app = harness.state();
        assert_eq!(app.graph.edges().len(), edges + 1);
        // Named after chen-neuro's own.
        let gain =
            PortAddress { node: node_named(app, "Continuous Gain 2"), role: PortRole::DataStreamIn, port_idx: 0 };
        let board = node_named(app, "Acquisition Board");
        assert_eq!(app.graph.edge_into(gain).map(|e| e.from.node), Some(board));
    }

    #[test]
    fn windows_dock_and_come_back() {
        let mut harness = harness();
        let lfp = node_named(harness.state(), "Continuous Data Viewer");
        let spikes = node_named(harness.state(), "Spike Viewer");
        let detector = node_named(harness.state(), "Spike Detector");
        let app = harness.state_mut();
        // Opening docks, from the graph: the first window in a column on its right, the next below that.
        app.layout.toggle(spikes, Some(Pane::Home));
        app.layout.toggle(lfp, Some(Pane::Home));
        app.layout.toggle(detector, Some(Pane::Home));
        app.layout.float(detector);
        app.selection.only(detector);
        harness.run_steps(3);
        harness.snapshot("graph_windows");
        THEMES[1].apply(&harness.ctx);
        harness.state_mut().theme = 1;
        harness.run_steps(3);
        harness.snapshot("graph_windows_light");
        THEMES[0].apply(&harness.ctx);
        harness.state_mut().theme = 0;
        assert_eq!(harness.query_all_by_label("Undock").count(), 2, "each group of docked windows can undock");
        assert_eq!(harness.query_all_by_label("Dock").count(), 1, "the floating window can be docked");

        // Closing a docked window keeps its place for when it's reopened.
        let app = harness.state_mut();
        assert_eq!(app.layout.window(lfp), WindowState::Docked);
        assert_eq!(app.layout.window(detector), WindowState::Floating);
        app.layout.toggle(spikes, Some(Pane::Home));
        assert_eq!(app.layout.window(spikes), WindowState::Hidden);
        app.layout.toggle(spikes, Some(Pane::Home));
        assert_eq!(app.layout.window(spikes), WindowState::Docked);
        app.layout.dock(detector, Some(Pane::Home));
        assert_eq!(app.layout.window(detector), WindowState::Docked);
    }

    #[test]
    fn floating_window_moves_by_its_header() {
        let mut harness = harness();
        let detector = node_named(harness.state(), "Spike Detector");
        harness.state_mut().layout.toggle(detector, Some(Pane::Home));
        harness.state_mut().layout.float(detector);
        harness.run_steps(3);
        let area = |h: &Harness<TestApp>| h.ctx.memory(|m| m.area_rect(Id::unique(("node-window", detector))));
        let before = area(&harness).expect("window shown");
        // Grab the bar to the right of the tab, clear of the tab's close and dock buttons.
        let grab = egui::pos2(before.center().x + 30.0, before.top() + 12.0);
        pointer(&mut harness, grab, Some(true));
        pointer(&mut harness, grab + egui::vec2(-20.0, 5.0), None);
        pointer(&mut harness, grab + egui::vec2(-60.0, 20.0), None);
        pointer(&mut harness, grab + egui::vec2(-60.0, 20.0), Some(false));
        let moved = area(&harness).unwrap().min - before.min;
        assert!(moved.x < -50.0 && moved.y > 15.0, "window should follow the drag, moved {moved:?}");
    }

    /// A recording's files reach what's connected to the writer with nothing running, unless it's disabled.
    #[cfg(unix)]
    #[test]
    fn files_sent_reach_their_node_with_nothing_running() {
        use crate::commands::{Address, CmdSender};
        use crate::components::Nodes;
        use crate::standard::other::run_command::ProcessFiles;
        let mut harness = harness();
        let node_type = NodeType::RunCommand;
        let id = harness.state_mut().graph.add(Nodes::create(node_type), [0.0, 0.0]);
        let ran = std::env::temp_dir().join(format!("ephys-rs-files-sent-{}", std::process::id()));
        if let Some(Nodes::RunCommand(node)) = harness.state_mut().graph.get_mut(id).map(|e| &mut e.node) {
            node.settings.program = "/usr/bin/touch".into();
            node.settings.arguments = ran.display().to_string();
            node.settings.mode = crate::standard::other::run_command::Mode::Once;
        }
        let sender =
            CmdSender::<crate::Edges, (ProcessFiles,)>::new(harness.state().commands.clone(), Address::Itself(id));

        harness.state_mut().graph.get_mut(id).unwrap().disabled = true;
        sender.send(ProcessFiles(Vec::new()));
        harness.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!ran.exists(), "disabled, it's not for it");

        harness.state_mut().graph.get_mut(id).unwrap().disabled = false;
        sender.send(ProcessFiles(Vec::new()));
        assert!(harness.state().runner.is_none());
        harness.run_steps(1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !ran.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(ran.exists());
        std::fs::remove_file(ran).unwrap();
    }

    /// A command doesn't need a run, so one sent as it stops isn't lost.
    #[test]
    fn a_command_sent_just_as_the_run_stops_still_arrives() {
        let mut harness = harness();
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        let detector = node_named(harness.state(), "Spike Detector");
        let thresholds = crate::standard::spikes::Thresholds { values: vec![60.0], ..Default::default() };
        let address = crate::commands::Address::Itself(detector);
        harness
            .state()
            .commands
            .send(address, crate::Command::SetThresholds(crate::standard::spikes::SetThresholds(thresholds.clone())));
        harness.state_mut().perform(&ctx, Action::Play);
        assert!(harness.state().runner.is_none());
        harness.run_steps(2);
        assert_eq!(harness.state().graph.get(detector).unwrap().node.val_out(0), thresholds.into());
    }

    /// While recording, a command changing settings is undone, like any other change to settings.
    #[test]
    fn a_command_changing_settings_is_undone_while_recording() {
        let mut harness = harness();
        let detector = node_named(harness.state(), "Spike Detector");
        let before = harness.state().graph.get(detector).unwrap().node.val_out(0);
        harness.state_mut().set_recording(Some(Arc::new(engine::Recording::default())));
        let thresholds = crate::standard::spikes::Thresholds { values: vec![60.0], ..Default::default() };
        let address = crate::commands::Address::Itself(detector);
        harness
            .state()
            .commands
            .send(address, crate::Command::SetThresholds(crate::standard::spikes::SetThresholds(thresholds)));
        harness.run_steps(2);
        assert_eq!(harness.state().graph.get(detector).unwrap().node.val_out(0), before);
    }

    /// Once stopped, what the run shared stays, until the graph changes shape, or it runs again.
    #[test]
    fn stopping_keeps_what_the_run_shared_until_the_graph_changes_shape() {
        let mut harness = harness();
        let ctx = harness.ctx.clone();
        let found = |harness: &Harness<TestApp>| {
            let app = harness.state();
            shared(&app.runner, &app.last_run).map(|shared| Arc::as_ptr(&shared))
        };
        assert_eq!(found(&harness), None, "nothing's run yet");
        with_test_hardware(&mut harness);
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        engine::tests::wait_for_passes(harness.state().runner.as_ref().unwrap(), 1);
        let run = found(&harness);
        assert!(run.is_some());
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        assert!(harness.state().runner.is_none());
        assert_eq!(found(&harness), run, "stopped, it's still there");

        // What doesn't change the shape of the graph leaves it.
        let detector = node_named(harness.state(), "Spike Detector");
        harness.state_mut().graph.get_mut(detector).unwrap().pos = [1234.0, 567.0];
        harness.run_steps(2);
        assert_eq!(found(&harness), run, "a node moved");
        harness.state_mut().graph.command(
            detector,
            engine::CommandSource::Itself,
            crate::Command::SetThresholds(crate::standard::spikes::SetThresholds(
                crate::standard::spikes::Thresholds { values: vec![60.0], ..Default::default() },
            )),
            None,
            None,
            false,
        );
        harness.run_steps(2);
        assert_eq!(found(&harness), run, "a value changed");

        // A reference fewer: the viewers' rows wouldn't match what's kept.
        let graph = &harness.state().graph;
        let reference = graph.iter().find(|(_, entry)| matches!(entry.node, Nodes::Reference(_))).unwrap().0;
        if let Some(Nodes::Reference(reference)) = harness.state_mut().graph.get_mut(reference).map(|e| &mut e.node) {
            reference.list.pop();
        }
        harness.run_steps(2);
        assert_eq!(found(&harness), None, "the graph's changed shape");

        // And it's the next run's that's found, not the last's.
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        let second = found(&harness);
        assert!(second.is_some());
        // Kept, so the next run's can't be made where it was, and look the same.
        let _kept = harness.state().last_run.as_ref().map(|last| last.shared.clone());
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        assert!(harness.state().last_run.is_none(), "running again");
        assert_ne!(found(&harness), second);
    }

    /// Tests point the example's board and camera somewhere there's none, with this, wherever they run (the example's
    /// fake ones might be running, or not).
    fn without_hardware(harness: &mut Harness<TestApp>) {
        use crate::standard::ephys::board::Source as BoardSource;
        use crate::standard::tracking::camera::Source as CameraSource;
        let ids: Vec<NodeId> = harness.state().graph.ids().collect();
        for id in ids {
            match harness.state_mut().graph.get_mut(id).map(|e| &mut e.node) {
                Some(Nodes::AcquisitionBoard(b)) => b.source = BoardSource::Fake { address: "127.0.0.1:9".into() },
                Some(Nodes::Camera(c)) => c.source = CameraSource::Fake { address: "127.0.0.1:9".into() },
                _ => {}
            }
        }
        harness.run_steps(2);
    }

    /// Tests point the example's board and camera at test ones of their own, as set, with this, so nothing's asked as
    /// it runs.
    fn with_test_hardware(harness: &mut Harness<TestApp>) {
        use crate::standard::ephys::board::{Source as BoardSource, serve_test_board};
        use crate::standard::tracking::camera::{Source as CameraSource, serve_test_scene};
        let ids: Vec<NodeId> = harness.state().graph.ids().collect();
        for id in ids {
            match harness.state_mut().graph.get_mut(id).map(|e| &mut e.node) {
                Some(Nodes::AcquisitionBoard(b)) => b.source = BoardSource::Fake { address: serve_test_board() },
                Some(Nodes::Camera(c)) => {
                    let [width, height] = c.settings.frame_size;
                    c.source = CameraSource::Fake { address: serve_test_scene(width, height) };
                }
                _ => {}
            }
        }
        harness.run_steps(2);
    }

    /// Tests wait for the app to ask about hardware that isn't as set (see `user_decisions`) with this.
    fn until_asked(harness: &mut Harness<TestApp>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while harness.state().asking.is_none() && std::time::Instant::now() < deadline {
            harness.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(harness.state().asking.is_some(), "asked");
        harness.run_steps(2);
    }

    /// Hardware not as set is asked about before running, if someone should decide (the board's headstages on other
    /// ports), and otherwise taken on (the camera's frame size); deciding to use the hardware's settings takes them on,
    /// and it runs. See tests/snapshots/.
    #[test]
    fn hardware_not_as_set_is_asked_about_before_running() {
        use crate::standard::ephys::board::{Headstage, Source as BoardSource, serve_test_board};
        use crate::standard::tracking::camera::{Source as CameraSource, serve_test_scene};
        let mut harness = harness();
        let (board, camera) = (node_named(harness.state(), "Acquisition Board"), node_named(harness.state(), "Camera"));
        if let Some(Nodes::AcquisitionBoard(b)) = harness.state_mut().graph.get_mut(board).map(|e| &mut e.node) {
            b.source = BoardSource::Fake { address: serve_test_board() };
            let headstage = |port: &str| Headstage { port: port.into(), channels: 32 };
            b.headstages = vec![headstage("D1"), headstage("D2")];
        }
        if let Some(Nodes::Camera(c)) = harness.state_mut().graph.get_mut(camera).map(|e| &mut e.node) {
            c.source = CameraSource::Fake { address: serve_test_scene(320, 240) };
        }
        harness.run_steps(2);
        harness.get_by_label("Play (Space)").click();
        until_asked(&mut harness);
        // It runs meanwhile: shown with stats that don't change from one run of the test to the next.
        harness.state_mut().shown_stats = Some(engine::Stats { workers: 4, ..Default::default() });
        harness.run_steps(2);
        harness.snapshot("hardware_not_as_set");
        harness.get_by_label("Apply").click();
        harness.run_steps(2);
        let graph = &harness.state().graph;
        let Some(Nodes::AcquisitionBoard(b)) = graph.get(board).map(|e| &e.node) else { panic!("the board") };
        assert_eq!(Headstage::describe(&b.headstages), "A1 32, B1 32", "the board's");
        let Some(Nodes::Camera(c)) = graph.get(camera).map(|e| &e.node) else { panic!("the camera") };
        assert_eq!(c.settings.frame_size, [320, 240], "the camera's");
        let stats = engine::tests::wait_for_passes(harness.state().runner.as_ref().unwrap(), 1);
        assert!(stats.completed > 0, "{stats:?}");
        assert!(harness.state().asking.is_none());
    }

    /// Hardware that can't be opened is asked about too: done without (its nodes disabled), the rest runs.
    #[test]
    fn hardware_that_cant_be_opened_can_be_done_without() {
        let mut harness = harness();
        without_hardware(&mut harness);
        harness.get_by_label("Play (Space)").click();
        until_asked(&mut harness);
        harness.get_by_label("Apply").click();
        harness.run_steps(2);
        assert!(harness.state().asking.is_none());
        let stats = engine::tests::wait_for_passes(harness.state().runner.as_ref().unwrap(), 1);
        assert!(stats.completed > 0, "{stats:?}");
        let disabled = harness.state().graph.iter().filter(|(_, e)| e.disabled).count();
        assert_eq!(disabled, 2, "the board and the camera");
    }

    /// Stopping, instead, stops the run, changing nothing.
    #[test]
    fn hardware_not_as_set_can_be_a_reason_to_stop() {
        let mut harness = harness();
        without_hardware(&mut harness);
        let graph = harness.state().graph.clone();
        harness.get_by_label("Play (Space)").click();
        until_asked(&mut harness);
        harness.get_by_label("Stop").click();
        harness.run_steps(2);
        assert!(harness.state().runner.is_none());
        assert!(harness.state().asking.is_none());
        assert!(engine::same_processing(&graph, &harness.state().graph));
    }

    /// Leaving the nodes as they are changes nothing, and the run carries on without asking about the same things again.
    #[test]
    fn hardware_not_as_set_can_be_left_as_it_is() {
        let mut harness = harness();
        without_hardware(&mut harness);
        let graph = harness.state().graph.clone();
        harness.get_by_label("Play (Space)").click();
        until_asked(&mut harness);
        for node in ["Acquisition Board", "Camera"] {
            harness.get_by_label(&format!("Don't change {node}")).click();
        }
        harness.run_steps(1);
        harness.get_by_label("Apply").click();
        harness.run_steps(10);
        assert!(harness.state().runner.is_some(), "still running");
        assert!(harness.state().asking.is_none(), "not asked again");
        assert!(engine::same_processing(&graph, &harness.state().graph), "nothing changed");
        assert!(harness.state().graph.iter().all(|(_, entry)| !entry.disabled), "nothing disabled");
    }

    #[test]
    fn play_runs_the_graph() {
        let mut harness = harness();
        with_test_hardware(&mut harness);
        harness.get_by_label("Play (Space)").click();
        harness.run_steps(2);
        assert!(harness.state().runner.is_some());
        let stats = engine::tests::wait_for_passes(harness.state().runner.as_ref().unwrap(), 1);
        assert!(stats.completed > 0, "{stats:?}");
        // Editing a setting carries the run on with the new snapshot.
        let first = harness.state().runner.as_ref().unwrap().graph().clone();
        let gain_free = node_named(harness.state(), "Spike Detector");
        harness.state_mut().graph.command(
            gain_free,
            engine::CommandSource::Itself,
            crate::Command::SetThresholds(crate::standard::spikes::SetThresholds(
                crate::standard::spikes::Thresholds { values: vec![60.0], ..Default::default() },
            )),
            None,
            None,
            false,
        );
        // The app hands the run the new snapshot once the one before's prepared, which can take a while on a slow machine.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let carried_on =
            |harness: &Harness<TestApp>| !Arc::ptr_eq(&first, &harness.state().runner.as_ref().unwrap().graph());
        while !carried_on(&harness) && std::time::Instant::now() < deadline {
            harness.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(carried_on(&harness), "carried on with the new snapshot");
        harness.key_press(Key::Space);
        harness.run_steps(2);
        assert!(harness.state().runner.is_none());
    }

    #[test]
    fn the_base_directory_is_in_the_toolbar_and_chosen_in_advanced_mode() {
        let mut harness = harness();
        // Subject, date and trial, in a directory that isn't there (so the next trial's the first).
        let saved = serde_json::json!({
            "chosen": "Subject, date and trial",
            "types": { "Subject, date and trial": { "directory": "/nowhere/recordings", "subject": "r2405" } },
        });
        let types = harness.state().base_directories.types();
        harness.state_mut().base_directories = BaseDirectories::new(types, Some(&saved));
        harness.run_steps(2);
        let place = harness.state().base_directories.place().unwrap();
        assert_eq!(
            place.path(),
            Path::new("/nowhere/recordings/r2405/2026-01-01/r2405 2026-01-01 a"),
            "the subject's, named the day's first"
        );
        harness.get_by_label("512 GB free");
        harness.get_by_label("Where recordings go").click();
        harness.run_steps(2);
        harness.snapshot("toolbar_base_directory");
        harness.get_by_label("A directory").click();
        harness.run_steps(2);
        assert_eq!(harness.state().base_directories.chosen(), Some(0));
    }

    #[test]
    fn the_paths_pieces_say_what_they_are_at_once_and_change_in_place() {
        let mut harness = harness();
        let saved = serde_json::json!({
            "chosen": "Subject, date and trial",
            "types": { "Subject, date and trial": { "directory": "/nowhere/recordings", "subject": "r2405" } },
        });
        let types = harness.state().base_directories.types();
        harness.state_mut().base_directories = BaseDirectories::new(types, Some(&saved));
        harness.run_steps(2);
        let next = |h: &Harness<TestApp>| h.state().base_directories.place().unwrap().prefix.unwrap();
        let subjects = |h: &Harness<TestApp>| h.get_all_by_label("r2405").count();
        assert_eq!(subjects(&harness), 2, "as a directory, and in the file prefix");
        harness.get_all_by_label("r2405").next().unwrap().hover();
        harness.run_steps(2);
        assert!(harness.query_by_label_contains("its directory, and in the file prefix").is_some(), "with no wait");
        harness.snapshot("toolbar_base_directory_hovered");

        // The subject, in place: Esc leaves it, and Enter changes it.
        let subject = |h: &Harness<TestApp>| h.state().base_directories.place().unwrap().directory;
        let before = subject(&harness);
        harness.get_all_by_label("r2405").next().unwrap().click();
        harness.run_steps(3);
        harness.event(egui::Event::Text("6".into()));
        harness.run_steps(3);
        harness.key_press(Key::Escape);
        harness.run_steps(3);
        assert_eq!(subject(&harness), before, "cancelled");
        assert_eq!(subjects(&harness), 2, "both as they were");

        // Either of them changes both, the other following what's typed.
        harness.get_all_by_label("r2405").last().unwrap().click();
        harness.run_steps(3);
        harness.event(egui::Event::Text("6".into()));
        harness.run_steps(3);
        assert!(harness.query_by_label("r24056").is_some(), "the other, as it's typed");
        harness.key_press(Key::Enter);
        harness.run_steps(3);
        assert_ne!(subject(&harness), before, "applied");
        assert_eq!(harness.get_all_by_label("r24056").count(), 2);
        assert!(next(&harness).starts_with("r24056 "), "{}", next(&harness));

        // The trial: stepped, and for the next recording.
        harness.get_by_label("a").click();
        harness.run_steps(3);
        harness.key_press(Key::ArrowUp);
        harness.key_press(Key::ArrowUp);
        harness.key_press(Key::ArrowDown);
        harness.key_press(Key::Enter);
        harness.run_steps(3);
        assert!(next(&harness).ends_with(" b"), "{}", next(&harness));
    }

    #[test]
    fn about_says_the_version_what_the_build_is_and_where_its_source_is() {
        let mut harness = harness();
        harness.get_by_label("Help").click();
        harness.run_steps(2);
        harness.get_by_label("About…").click();
        harness.run_steps(3);
        assert_eq!(harness.get_all_by_label("chen-neuro v0.x (ephys-rs v0.y)").count(), 2, "and in the status bar");
        assert!(harness.query_by_label_contains("LTX rig").is_some(), "the build's markdown");
        harness.get_by_label("Source code");
        harness.snapshot("about");
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(harness.state().about.is_none());
    }

    #[test]
    fn the_status_bar_counts_errors_and_warnings_and_they_open_the_console() {
        let mut harness = harness();
        harness.run_steps(2);
        assert!(harness.query_by_label_contains("error").is_none(), "none yet, so nothing's said");
        harness.state_mut().problems = (1, 12);
        harness.run_steps(2);
        harness.get_by_label("⚠ 12 warnings");
        harness.snapshot("status_bar_problems");
        harness.get_by_label("✖ 1 error").click();
        harness.run_steps(3);
        assert!(harness.state().layout.is_shown(Pane::DevTools));
        harness.get_by_label("Console");
        assert_eq!(harness.state().problems, (1, 12), "the total since the console was cleared, which carries on");

        // Behind another tab in its group, it's brought to the front.
        let layout = &mut harness.state_mut().layout;
        let group = layout.group_of(Pane::DevTools).unwrap();
        layout.add_tab(group, Pane::Annotation);
        layout.show(Pane::Annotation);
        assert_eq!(layout.tab_group(Pane::DevTools), Some((group, false)));
        harness.run_steps(2);
        harness.get_by_label("⚠ 12 warnings").click();
        harness.run_steps(3);
        assert_eq!(harness.state().layout.tab_group(Pane::DevTools), Some((group, true)));
    }

    #[test]
    fn only_what_would_be_lost_counts_as_unsaved() {
        let mut harness = harness();
        // The harness gives the app its base directories after opening the file, not before as `run` does.
        harness.state_mut().saved_base_directory = Some(harness.state().base_directories.save());
        harness.run_steps(3);
        let opened = |h: &Harness<TestApp>| !h.state().unsaved();
        assert!(opened(&harness), "as it was opened, after being shown");

        // Changed, then changed back.
        let id = harness.state().graph.iter().next().unwrap().0;
        let was = harness.state().graph.get(id).unwrap().pos;
        harness.state_mut().graph.get_mut(id).unwrap().pos = [was[0] + 10.0, was[1]];
        harness.run_steps(2);
        assert!(!opened(&harness));
        harness.state_mut().graph.get_mut(id).unwrap().pos = was;
        harness.run_steps(2);
        assert!(opened(&harness), "the same as the file, though not by undoing");

        // Nothing there: the file's still there, and a new graph has nothing to save.
        harness.state_mut().graph = Graph::default();
        harness.state_mut().annotations = Annotations::default();
        harness.run_steps(2);
        assert!(opened(&harness));

        let fresh = TestApp::new(THEMES);
        assert!(!fresh.unsaved(), "just started");
    }

    #[test]
    fn opening_and_saving_files_lists_them_as_recent() {
        let mut harness = harness();
        let context = harness.ctx.clone();
        let directory = std::env::temp_dir().join(format!("ephys-rs-recent-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = |i: usize| directory.join(format!("{i}.json"));
        harness.state_mut().recent.clear();
        let kept = preferences::Preferences::default().recent_files;
        for i in 0..kept + 2 {
            assert!(harness.state_mut().save_to(&context, path(i)));
        }
        assert_eq!(harness.state().recent.len(), kept, "the oldest go");
        assert_eq!(harness.state().recent[0], path(kept + 1), "latest first");

        // Opening one moves it to the top, without listing it twice.
        harness.state_mut().open_recent(&context, 3);
        assert_eq!(harness.state().path, Some(path(kept - 2)));
        assert_eq!(harness.state().recent[0], path(kept - 2));
        assert_eq!(harness.state().recent.len(), kept);

        // One that's gone comes off the list, and what's open stays open.
        std::fs::remove_file(path(kept + 1)).unwrap();
        harness.state_mut().open_recent(&context, 1);
        assert_eq!(harness.state().recent.len(), kept - 1);
        assert!(!harness.state().recent.contains(&path(kept + 1)));
        assert_eq!(harness.state().path, Some(path(kept - 2)));

        // In the File menu.
        harness.get_by_label("File").click();
        harness.run_steps(2);
        harness.get_by_label("Open Recent").hover();
        harness.run_steps(3);
        let name = crate::gui::actions::recent_name(&path(kept));
        harness.get_by_label(&name).click();
        harness.run_steps(3);
        assert_eq!(harness.state().path, Some(path(kept)));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn the_basic_view_lists_recent_files_while_the_graph_is_empty() {
        let mut harness = harness();
        harness.state_mut().layout.set_mode(Mode::Basic);
        let context = harness.ctx.clone();
        // The same name every time: the pointer's left where it's clicked, in the snapshot.
        let directory = std::env::temp_dir().join(format!("ephys-rs-basic-recent-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("recent.json");
        assert!(harness.state_mut().save_to(&context, path.clone()));
        harness.run_steps(2);
        assert!(harness.query_by_label("Recent files").is_none(), "not with a graph");

        harness.state_mut().new_file(&context);
        harness.run_steps(2);
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        harness.get_by_label(&file).click();
        harness.run_steps(3);
        assert_eq!(harness.state().path, Some(path.clone()), "it opens");
        assert!(harness.state().graph.iter().next().is_some());
        std::fs::remove_dir_all(&directory).unwrap();

        harness.state_mut().new_file(&context);
        let shown = vec![PathBuf::from("/rigs/ltx/rig.json"), PathBuf::from("/rigs/old/tetrodes.json")];
        harness.state_mut().recent = shown;
        harness.state_mut().status = None; // it says the temporary file's name
        harness.run_steps(3);
        assert!(harness.query_by_label("Components").is_none(), "none to show");
        harness.snapshot("basic_recent_files");
    }

    #[test]
    fn the_status_bar_shows_the_builds_version() {
        harness().get_by_label("chen-neuro v0.x (ephys-rs v0.y)");
    }

    #[test]
    fn the_basic_view_is_titled_with_the_version_and_links_to_about() {
        let mut harness = harness();
        harness.state_mut().layout.set_mode(Mode::Basic);
        harness.run_steps(2);
        assert_eq!(harness.get_all_by_label("chen-neuro v0.x (ephys-rs v0.y)").count(), 2, "and in the status bar");
        harness.get_by_label("About").click();
        harness.run_steps(3);
        assert!(harness.state().about.is_some());
    }

    #[test]
    fn the_keyboard_shortcuts_help_lists_the_apps_the_graphs_and_node_windows() {
        let mut harness = harness();
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Slash);
        // Until it's settled where it goes.
        harness.run_steps(8);
        assert!(harness.state().shortcuts.is_some());
        harness.get_by_label("Developer Tools");
        harness.get_by_label("Undo");
        harness.get_by_label("Over the graph");
        // Those of the nodes in the graph, at first, which has a Spike Viewer.
        harness.get_by_label("Spike Viewer's window");
        let graph = &mut harness.state_mut().graph;
        let viewers: Vec<NodeId> =
            graph.iter().filter(|(_, e)| e.node.node_type() == NodeType::SpikeViewer).map(|(id, _)| id).collect();
        viewers.into_iter().for_each(|id| graph.remove(id));
        harness.run_steps(2);
        assert!(harness.query_by_label("Spike Viewer's window").is_none());
        harness.get_by_label("No node in this graph has keys of its own.");
        harness.get_by_label("All types").click();
        harness.run_steps(2);
        harness.get_by_label("Spike Viewer's window");
        harness.get_by_label_contains("Invert its spikes");
        harness.snapshot("keyboard_shortcuts");
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(harness.state().shortcuts.is_none());
    }

    #[test]
    fn a_directory_can_have_a_file_prefix_typed_in_place() {
        let mut harness = harness();
        let saved = serde_json::json!({ "chosen": "A directory", "types": { "A directory": { "directory": "/r" } } });
        let types = harness.state().base_directories.types();
        harness.state_mut().base_directories = BaseDirectories::new(types, Some(&saved));
        harness.run_steps(2);
        let prefix = |h: &Harness<TestApp>| h.state().base_directories.place().unwrap().prefix;
        assert_eq!(prefix(&harness), None, "the writers name it");
        harness.get_by_label("file prefix").click();
        harness.run_steps(3);
        harness.event(egui::Event::Text("a/b".into()));
        harness.run_steps(3);
        harness.key_press(Key::Enter);
        harness.run_steps(3);
        harness.get_by_label("a-b");
        assert!(prefix(&harness).unwrap().starts_with("a-b_"), "a name, not a path, and when it starts");
        harness.snapshot("toolbar_base_directory_prefix");
    }

    #[test]
    fn recordings_keep_the_settings_they_were_made_with() {
        use chrono::TimeZone;
        let start = chrono::Local.with_ymd_and_hms(2026, 1, 1, 14, 30, 5).unwrap();
        let named = Place { directory: "/r/r2405".into(), prefix: Some("2026-01-01 a".into()) };
        assert_eq!(settings_path(&named, &start), PathBuf::from("/r/r2405/2026-01-01 a.ephys-rs.json"));
        let unnamed = settings_path(&Place::directory("/r"), &start);
        assert_eq!(unnamed, PathBuf::from("/r/2026-01-01_143005.ephys-rs.json"), "named after when it started");

        let harness = harness();
        let directory = std::env::temp_dir().join(format!("ephys-rs-settings-{}", std::process::id()));
        harness
            .state()
            .save_with_recording(&Place { directory: directory.clone(), prefix: Some("trial a".into()) }, &start);
        crate::background::wait();
        let saved = std::fs::read_to_string(directory.join("trial a.ephys-rs.json")).unwrap();
        let file: SaveFile<Nodes, crate::AnnotationTypes> = serde_json::from_str(&saved).unwrap();
        assert_eq!(file.graph.iter().count(), harness.state().graph.iter().count(), "the graph, as it was");
        assert_eq!(file.base_directory, Some(harness.state().base_directories.save()), "and where it went");
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn files_keep_the_base_directories() {
        let trials = "Subject, date and trial";
        let mut harness = harness();
        let saved = serde_json::json!({
            "chosen": trials,
            "types": {
                "A directory": { "directory": "/nowhere/else" },
                trials: { "directory": "/nowhere/recordings", "subject": "r2405" },
            },
        });
        let types = harness.state().base_directories.types();
        harness.state_mut().base_directories = BaseDirectories::new(types, Some(&saved));
        let path = std::env::temp_dir().join(format!("ephys-rs-file-{}.json", std::process::id()));
        let context = harness.ctx.clone();
        assert!(harness.state_mut().save_to(&context, path.clone()));
        assert!(!harness.state().unsaved());

        // Something else, in the app: what's chosen counts as a change to the file, and opening it brings it back.
        harness.state_mut().base_directories.choose(0);
        assert!(harness.state().unsaved(), "another one chosen");
        harness.state_mut().load(&path).unwrap();
        assert!(!harness.state().unsaved());
        assert_eq!(harness.state().base_directories.save(), saved, "which is in use, and what each has");

        // A file from before files kept them leaves them as they are.
        let mut old: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        old.as_object_mut().unwrap().remove("base_directory").unwrap();
        std::fs::write(&path, old.to_string()).unwrap();
        harness.state_mut().base_directories.choose(0);
        harness.state_mut().load(&path).unwrap();
        assert_eq!(harness.state().base_directories.chosen(), Some(0));
        assert!(!harness.state().unsaved());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn dev_tools_show_the_plan() {
        let mut harness = harness();
        // However many cores the machine has.
        harness.state_mut().workers = 4;
        // However fast it runs.
        harness.state_mut().frame_times.freeze();
        harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::I);
        // Other tests log at the same time, so the console's filtered to nothing, to look the same every time.
        harness.state_mut().dev_tools.hide_console_lines();
        harness.run_steps(3);
        assert!(harness.state().layout.is_shown(Pane::DevTools));
        // Only the console's open at first: the others open too.
        assert!(harness.query_by_label("GUI frames").is_none(), "the performance is collapsed");
        for section in ["Threads", "Performance"] {
            harness.get_by_role_and_label(egui::accesskit::Role::DisclosureTriangle, section).click();
            harness.run_steps(2);
        }
        // Not left over the charts, which show what's under it.
        harness.event(egui::Event::PointerGone);
        harness.run_steps(2);
        harness.snapshot("dev_tools");
        // Each section collapses.
        assert!(harness.query_by_label("Clear").is_some());
        harness.get_by_role_and_label(egui::accesskit::Role::DisclosureTriangle, "Console").click();
        harness.run_steps(2);
        assert!(harness.query_by_label("Clear").is_none(), "the console's collapsed");
    }

    #[test]
    fn settings_are_locked_while_recording() {
        let mut harness = harness();
        let detector = node_named(harness.state(), "Spike Detector");
        let threshold = |app: &TestApp| match app.graph.get(detector).map(|e| &e.node) {
            Some(Nodes::SpikeDetector(d)) => d.thresholds.get(0),
            _ => unreachable!(),
        };
        let before = threshold(harness.state());
        harness.state_mut().set_recording(Some(Arc::new(engine::Recording::default())));
        assert!(!harness.state().enabled(Action::Undo) && !harness.state().enabled(Action::AddNode));
        if let Some(Nodes::SpikeDetector(d)) = harness.state_mut().graph.get_mut(detector).map(|e| &mut e.node) {
            d.thresholds.set(0, before + 1.0);
        }
        harness.state_mut().graph.get_mut(detector).unwrap().pos[0] += 50.0;
        harness.run_steps(2);
        let app = harness.state();
        assert_eq!(threshold(app), before, "the setting's put back");
        assert!(app.graph.get(detector).unwrap().pos[0] > 0.0, "but nodes can still move");
        harness.state_mut().set_recording(None);
        assert!(harness.state().enabled(Action::AddNode));
    }

    #[test]
    fn a_box_is_grabbed_by_its_title_not_its_inside() {
        let mut harness = harness();
        let kind = AnnotationTypes::Box(Default::default());
        let id = with_annotation(&mut harness, kind, [0.0, 900.0], [600.0, 300.0]);
        let pos = |h: &Harness<TestApp>| h.state().annotations.get(id).unwrap().pos;
        let drag = |h: &mut Harness<TestApp>, scene: [f32; 2]| {
            let start = h.state().canvas.to_screen(egui::pos2(scene[0], scene[1]));
            pointer(h, start, Some(true));
            pointer(h, start + egui::vec2(20.0, 10.0), None);
            pointer(h, start + egui::vec2(40.0, 20.0), None);
            pointer(h, start + egui::vec2(40.0, 20.0), Some(false));
        };
        let before = pos(&harness);
        // Inside, away from the nodes in it: a marquee, not a move.
        drag(&mut harness, [before[0] + 120.0, before[1] + 280.0]);
        assert_eq!(pos(&harness), before);
        // By its title.
        drag(&mut harness, [before[0] + 300.0, before[1] + 10.0]);
        assert!(pos(&harness)[0] > before[0], "moved by its title");
    }

    #[test]
    fn text_pasted_on_the_canvas_becomes_an_annotation() {
        let mut harness = harness();
        let before = harness.state().annotations.ids().count();
        harness.event(egui::Event::Paste("  # Protocol\n- check impedances  ".into()));
        harness.run_steps(2);
        let app = harness.state();
        assert_eq!(app.annotations.ids().count(), before + 1);
        let &id = app.selection.annotations.iter().next().expect("selected");
        let AnnotationTypes::Markdown(note) = &app.annotations.get(id).unwrap().kind else { panic!("markdown") };
        assert_eq!(note.text, "# Protocol\n- check impedances", "trimmed");
    }

    #[test]
    fn settings_pasted_the_usual_way_are_pasted_as_settings() {
        let mut harness = harness();
        let detector = node_named(harness.state(), "Spike Detector");
        let threshold = |app: &TestApp| match app.graph.get(detector).map(|e| &e.node) {
            Some(Nodes::SpikeDetector(d)) => d.thresholds.get(0),
            _ => unreachable!(),
        };
        // Its settings copied, with another threshold.
        let copied = {
            let app = harness.state_mut();
            let before = app.graph.get(detector).unwrap().node.clone();
            app.graph.command(
                detector,
                engine::CommandSource::Itself,
                crate::Command::SetThresholds(crate::standard::spikes::SetThresholds(
                    crate::standard::spikes::Thresholds { values: vec![77.0], ..Default::default() },
                )),
                None,
                None,
                false,
            );
            let copied = paste_settings::copy(&app.graph, &[detector], &app.config_patches);
            app.graph.get_mut(detector).unwrap().node = before;
            copied
        };
        let annotations = harness.state().annotations.ids().count();
        harness.state_mut().selection.only(detector);
        harness.event(egui::Event::Paste(copied));
        harness.run_steps(2);
        assert_eq!(threshold(harness.state()), 77.0, "pasted straight onto the node selected");
        assert_eq!(harness.state().annotations.ids().count(), annotations, "not as a note");
        // Other JSON is only text.
        harness.event(egui::Event::Paste("{\"something\": \"else\"}".into()));
        harness.run_steps(2);
        assert_eq!(harness.state().annotations.ids().count(), annotations + 1);
    }

    #[test]
    fn an_arrows_ends_are_dragged_one_at_a_time() {
        let mut harness = harness();
        let id =
            with_annotation(&mut harness, AnnotationTypes::Arrow(Default::default()), [0.0, 900.0], [300.0, 150.0]);
        let points = |h: &Harness<TestApp>| {
            let annotation = h.state().annotations.get(id).unwrap();
            let AnnotationTypes::Arrow(arrow) = &annotation.kind else { unreachable!() };
            let (start, end) = arrow.ends(annotation.rect());
            [start, end]
        };
        let [start, end] = points(&harness);
        let at = harness.state().canvas.to_screen(end);
        pointer(&mut harness, at, Some(true));
        pointer(&mut harness, at + egui::vec2(20.0, 20.0), None);
        pointer(&mut harness, at + egui::vec2(-40.0, 60.0), None);
        pointer(&mut harness, at + egui::vec2(-40.0, 60.0), Some(false));
        let [new_start, new_end] = points(&harness);
        assert!(new_start.distance(start) < 0.5, "the start stays put");
        assert!(new_end.y > end.y + 20.0 && new_end.x < end.x, "the end follows the drag");
    }

    #[test]
    fn annotations_but_boxes_go_above_the_graph() {
        use crate::annotation::{Annotation, AnnotationType as _};
        use crate::standard::annotations::image::Image;
        let mut harness = harness();
        let detector = node_named(harness.state(), "Spike Detector");
        let over = harness.state().graph.get(detector).unwrap().pos;
        let pixels = egui::ColorImage::new([40, 30], vec![egui::Color32::RED; 1200]);
        let (_, image, _) = Image::pasted(&crate::annotation::PastedContent::Image(&pixels)).unwrap();
        let annotation = Annotation { pos: over, size: [80.0, 60.0], kind: AnnotationTypes::Image(image) };
        let id = harness.state_mut().annotations.add(annotation);
        harness.run_steps(2);
        let at = on_node(&harness, "Spike Detector", [20.0, 20.0]);
        pointer(&mut harness, at, Some(true));
        pointer(&mut harness, at, Some(false));
        let selection = &harness.state().selection;
        assert!(selection.annotations.contains(&id), "the image, over the node, is what's clicked");
        assert!(selection.nodes.is_empty());
    }

    #[test]
    fn a_click_selects_a_node_and_another_opens_its_window() {
        let mut harness = harness();
        let detector = node_named(harness.state(), "Spike Detector");
        let at = on_node(&harness, "Spike Detector", [60.0, 40.0]);
        pointer(&mut harness, at, Some(true));
        pointer(&mut harness, at, Some(false));
        assert!(harness.state().selection.nodes.contains(&detector));
        assert_eq!(harness.state().layout.window(detector), WindowState::Closed, "a click only selects it");
        // Clicked again, once selected.
        pointer(&mut harness, at, Some(true));
        pointer(&mut harness, at, Some(false));
        harness.run_steps(2);
        assert_eq!(harness.state().layout.window(detector), WindowState::Docked);
        // Its window, the standard one: its settings, and its thresholds' value.
        assert!(harness.query_all_by_label_contains("µV").next().is_some());
    }

    #[test]
    fn the_annotation_pane_is_there_while_an_annotation_is_selected() {
        let mut harness = harness();
        assert!(!harness.state().layout.is_shown(Pane::Annotation));
        let kind = AnnotationTypes::Markdown(Default::default());
        let note = with_annotation(&mut harness, kind, [0.0, 900.0], [260.0, 160.0]);
        harness.state_mut().selection.only_annotation(note);
        harness.run_steps(3);
        assert!(harness.state().layout.is_shown(Pane::Annotation));
        assert!(harness.query_all_by_label("Markdown").next().is_some(), "the note's settings");
        harness.snapshot("annotation_pane");
        assert!(harness.query_by_label("Add an image").is_some());
        harness.get_by_label("Markdown cheat sheet").click();
        harness.run_steps(2);
        harness.run_steps(2);
        // Open, the text makes room for it, so it's all in view.
        let last = harness.get_by_label("a line across").rect();
        assert!(last.bottom() < 850.0, "the cheat sheet shows: {last:?}");
        harness.snapshot("annotation_pane_cheat_sheet");
        harness.state_mut().selection.clear();
        harness.run_steps(3);
        assert!(!harness.state().layout.is_shown(Pane::Annotation));
    }

    #[test]
    fn says_where_the_last_crash_report_is() {
        let mut app = TestApp::new(THEMES);
        app.last_crash = Some(PathBuf::from("/reports/crash-2026-11-02-210040.txt"));
        let (renderer, gpu) = super::gpu::test_renderer();
        let mut harness = Harness::builder().with_size([1000.0, 600.0]).renderer(renderer).build_ui_state(run_app, app);
        super::gpu::install(&harness.ctx, &gpu);
        harness.run_steps(2);
        assert!(harness.query_by_label_contains("crash-2026-11-02-210040.txt").is_some(), "where it is");
        harness.snapshot("last_crash");
        harness.get_by_label("OK").click();
        harness.run_steps(2);
        assert!(harness.state().last_crash.is_none(), "said once");
    }

    /// A quick action of the build's, duplicated to change, in the editor, on the example graph (which has all but
    /// the VR computer and its log viewer).
    #[test]
    fn the_quick_action_editor() {
        let mut harness = harness();
        let ctx = harness.ctx.clone();
        let vr = harness.state().quick_actions.entries.iter().position(|e| e.action.name == "Use VR computer");
        harness.state_mut().quick_action_request(&ctx, quick_actions::Request::Edit(vr.unwrap()));
        harness.run_steps(3);
        let editor = harness.state().quick_action_editor.as_ref().expect("open");
        assert_eq!(editor.name(), "Use VR computer");
        assert!(harness.query_by_label("Description").is_some(), "the quick action itself, with nothing selected");
        // The base directory: the mode the app has when "Apply mode" is chosen, and nothing of its directory.
        harness.get_by_label("Apply mode").click();
        harness.run_steps(2);
        let mode = harness.state().base_directories.mode().unwrap();
        let apply = harness.state().quick_action_editor.as_ref().unwrap().action().base_directory.unwrap();
        assert_eq!(apply.mode, mode);
        harness.snapshot("quick_action_editor");
        // Another mode chosen in the app: "Do nothing", then "Apply mode" again, keeps the one chosen; its mark
        // switches to the app's.
        let chosen_mode = |h: &Harness<TestApp>| {
            h.state().quick_action_editor.as_ref().unwrap().action().base_directory.map(|apply| apply.mode)
        };
        let other = harness.state().base_directories.types().iter().map(|t| t.name).find(|name| *name != mode).unwrap();
        harness.state_mut().base_directories.apply(other);
        // The base directory's (after home's).
        harness.get_all_by_label("Do nothing").last().unwrap().click();
        harness.run_steps(2);
        assert_eq!(chosen_mode(&harness), None);
        harness.get_by_label("Apply mode").click();
        harness.run_steps(2);
        assert_eq!(chosen_mode(&harness).as_deref(), Some(mode), "as it was chosen");
        // Its ⓘ shows the mark to click to adopt the open graph's setting.
        let y = harness.get_by_label("Apply mode").rect().center().y;
        let icon = (harness.get_all_by_label("What's this?").map(|icon| icon.rect().center()))
            .min_by(|a, b| (a.y - y).abs().total_cmp(&(b.y - y).abs()))
            .unwrap();
        harness.hover_at(icon);
        harness.run_steps(1);
        harness.drag_at(icon);
        harness.drop_at(icon);
        harness.run_steps(3);
        assert!(harness.query_by_label_contains("to adopt the open graph's setting").is_some());
        harness.snapshot("quick_action_editor_adopt");
        harness.drag_at(icon);
        harness.drop_at(icon);
        harness.run_steps(2);
        harness.get_by_label("Saved or in the open graph").click();
        harness.run_steps(2);
        assert_eq!(chosen_mode(&harness).as_deref(), Some(other), "as the app has it now");
        harness.state_mut().base_directories.apply(mode);
        // The inspector's a third of the editor's width, and its divider drags it wider, up to half.
        fn open_editor<'a>(h: &'a Harness<'_, TestApp>) -> &'a quick_actions::Editor<Nodes> {
            h.state().quick_action_editor.as_ref().unwrap()
        }
        let from = open_editor(&harness).divider();
        let drag = |h: &mut Harness<TestApp>, to: egui::Pos2| {
            let from = open_editor(h).divider();
            h.hover_at(from);
            h.run_steps(1);
            h.drag_at(from);
            h.run_steps(1);
            h.hover_at(to);
            h.run_steps(1);
            h.drop_at(to);
            h.run_steps(2);
        };
        drag(&mut harness, from - egui::vec2(100.0, 0.0));
        assert!((open_editor(&harness).divider().x - (from.x - 100.0)).abs() < 2.0, "100 wider");
        // Half: the divider in the middle, a sixth of the width left of where it was (at two thirds).
        drag(&mut harness, egui::pos2(0.0, from.y));
        let half = open_editor(&harness).inspector_width().unwrap();
        assert!((open_editor(&harness).divider().x - (from.x - half / 3.0)).abs() < 2.0, "no wider than half");
        drag(&mut harness, egui::pos2(from.x + 2000.0, from.y));
        assert_eq!(open_editor(&harness).inspector_width(), Some(330.0), "no narrower than at first");
        drag(&mut harness, from);
        // A node selected, the inspector says how it's found and what's done to it.
        let detector = harness.state().quick_action_editor.as_ref().unwrap().role_named("Position Detector");
        harness.state_mut().quick_action_editor.as_mut().unwrap().select(detector);
        harness.run_steps(3);
        assert!(harness.query_by_label("Type: Position Detector").is_some());
        harness.snapshot("quick_action_editor_node");
        // Applying settings lists them, to tick, under it.
        harness.get_by_label("Apply settings").click();
        harness.run_steps(3);
        assert!(harness.query_by_label("detection").is_some());
        // Each setting applied has its own mark (only as in the open graph: the quick action hasn't been saved).
        let marks = |h: &Harness<TestApp>| h.query_all_by_label("Saved or in the open graph").count();
        let before = marks(&harness);
        harness.get_by_label("detection").click();
        harness.run_steps(2);
        assert_eq!(marks(&harness), before + 1, "the setting ticked");
        harness.snapshot("quick_action_editor_settings");
        // The log viewer's window opens where the TTL viewer's group is, behind it, the first time.
        let log = harness.state().quick_action_editor.as_ref().unwrap().role_named("Log Viewer");
        harness.state_mut().quick_action_editor.as_mut().unwrap().select(log);
        harness.run_steps(3);
        harness.snapshot("quick_action_editor_window");
        assert!(harness.query_by_label("Specific location").is_some() && harness.query_by_label("Node").is_none());
        // Help clicked open, in the modal, shows in front of it.
        harness.get_all_by_label("What's this?").next().unwrap().click();
        harness.run_steps(3);
        let help = harness.get_by_label_contains("only one possible match").rect().center();
        let on_top = harness.ctx.layer_id_at(help).map(|layer| layer.order);
        assert_eq!(on_top, Some(egui::Order::Tooltip), "the help's in front of the editor");
        harness.get_all_by_label("What's this?").next().unwrap().click();
        harness.run_steps(2);
        // A specific location, taken from the window of the node found for it, once that's docked.
        let found = node_named(harness.state(), "Tracker View");
        let role = harness.state().quick_action_editor.as_ref().unwrap().role_named("Tracker View");
        harness.state_mut().quick_action_editor.as_mut().unwrap().select(role);
        harness.state_mut().layout.open(found, None);
        harness.run_steps(3);
        harness.get_by_label("Open it").click();
        harness.run_steps(2);
        harness.get_by_label("Specific location").click();
        harness.run_steps(2);
        let spot = harness.state().layout.spot(Pane::Node(found)).unwrap();
        let action = harness.state().quick_action_editor.as_ref().unwrap().action();
        let placed = action.role(role).unwrap().rule.if_window_closed;
        use crate::quick_action::{Exact, IfWindowClosed, Placement};
        assert_eq!(placed, IfWindowClosed::Open(Placement::Exact(Exact::of(spot))));
        // The ⓘ beside a choice sketches it: where the window is kept, or examples of the default location.
        harness.get_by_label("By group shape").scroll_to_me();
        harness.run_steps(10);
        let help_beside = |h: &Harness<TestApp>, choice: &str| {
            let y = h.get_by_label(choice).rect().center().y;
            let icons = h.get_all_by_label("What's this?").map(|icon| icon.rect().center());
            icons.min_by(|a, b| (a.y - y).abs().total_cmp(&(b.y - y).abs())).unwrap()
        };
        for (choice, snapshot) in [
            ("Specific location", "quick_action_editor_specific_location"),
            ("Use default location", "quick_action_editor_default_location"),
        ] {
            let icon = help_beside(&harness, choice);
            harness.hover_at(icon);
            harness.run_steps(1);
            harness.drag_at(icon);
            harness.drop_at(icon);
            harness.run_steps(3);
            harness.snapshot(snapshot);
            harness.drag_at(icon);
            harness.drop_at(icon);
            harness.run_steps(2);
        }
        // A connection: its ends, and what's done to it in each case.
        let tracker = harness.state().quick_action_editor.as_ref().unwrap().role_named("Tracker View");
        harness.state_mut().quick_action_editor.as_mut().unwrap().select_edge_into(tracker);
        harness.run_steps(3);
        assert!(harness.query_by_label("Swap to VR Computer").is_some());
        harness.snapshot("quick_action_editor_connection");
        // A long name: the inspector scrolls sideways to show the rows that name it.
        let vr = harness.state().quick_action_editor.as_ref().unwrap().role_named("VR Computer");
        let long = "VR Computer in the second rig, behind the screen";
        harness.state_mut().quick_action_editor.as_mut().unwrap().relabel(vr, long);
        harness.state_mut().quick_action_editor.as_mut().unwrap().relabel(tracker, "Tracker View of the second rig");
        harness.run_steps(3);
        assert!(harness.query_by_label(&format!("Swap to {long}")).is_some());
        harness.snapshot("quick_action_editor_long_name");
        harness.state_mut().quick_action_editor.as_mut().unwrap().relabel(vr, "VR Computer");
        harness.state_mut().quick_action_editor.as_mut().unwrap().relabel(tracker, "Tracker View");
        // Several nodes: in a box.
        let some: Vec<NodeId> = ["TTL Viewer", "Camera", "Arduino"]
            .iter()
            .map(|n| harness.state().quick_action_editor.as_ref().unwrap().role_named(n))
            .collect();
        harness.state_mut().quick_action_editor.as_mut().unwrap().select_all_of(&some);
        harness.run_steps(3);
        assert!(harness.query_by_label("3 nodes").is_some());
        harness.snapshot("quick_action_editor_nodes");
        // Deleted, they're gone from the quick action, with their connections; and a connection's deleted on its own.
        let has = |h: &Harness<TestApp>, id: &NodeId| h.state().quick_action_editor.as_ref().unwrap().has(*id);
        harness.get_by_label("Delete 3 nodes").click();
        harness.run_steps(2);
        assert!(some.iter().all(|id| !has(&harness, id)), "deleted");
        // Delete (or Backspace) does the same, in the editor only: the open graph behind it is left as it is.
        let in_graph = harness.state().graph.iter().count();
        let position = harness.state().quick_action_editor.as_ref().unwrap().role_named("Position Detector");
        harness.state_mut().quick_action_editor.as_mut().unwrap().select(position);
        // Selected in the open graph too, where Backspace would delete it, were it not for the editor.
        let behind = node_named(harness.state(), "Position Detector");
        harness.state_mut().selection.only(behind);
        harness.run_steps(2);
        harness.key_press(Key::Backspace);
        harness.run_steps(2);
        assert!(!has(&harness, &position), "deleted from the quick action");
        assert_eq!(harness.state().graph.iter().count(), in_graph, "not from the open graph");
        harness.state_mut().selection.clear();
        let connections = |h: &Harness<TestApp>| h.state().quick_action_editor.as_ref().unwrap().action().edges.len();
        let before = connections(&harness);
        harness.state_mut().quick_action_editor.as_mut().unwrap().select_edge_into(tracker);
        harness.run_steps(3);
        harness.get_by_label("Delete Connection").click();
        harness.run_steps(2);
        assert_eq!(connections(&harness), before - 1);
        // Closing the inspector's tab goes back to the quick action itself.
        harness.state_mut().quick_action_editor.as_mut().unwrap().select_all_of(&[vr, tracker]);
        harness.run_steps(2);
        harness.get_by_label("Close 2 nodes").click();
        harness.run_steps(2);
        assert!(harness.query_by_label("Description").is_some(), "the quick action, with nothing selected");
        // Compared with the open graph: what's in it and not the quick action is added to the quick action.
        assert!(harness.query_by_label_contains("Not in the quick action:").is_some());
        harness.snapshot("quick_action_editor_compared");
        harness.get_by_label("Add to quick action").click();
        harness.run_steps(2);
        assert!(harness.query_by_label("Add to quick action").is_none(), "all added");
        // What's left in the graph can't be added: inputs the quick action connects otherwise.
        assert!(harness.query_by_label_contains("Not in the quick action: ").is_some());
        assert!(harness.query_by_label_contains(" incompatible connection").is_some(), "only incompatible connections");
        let missing = "Not in the open graph: 2 nodes, 8 connections.";
        assert!(
            harness.query_by_label_contains(missing).is_some(),
            "the VR computer and log viewer, which it doesn't have"
        );
    }

    /// With no quick actions, home links to managing them and to building a graph from scratch, in advanced mode; in
    /// advanced mode, with some, it links to managing them.
    #[test]
    fn home_links_to_quick_actions_and_the_graph() {
        let (renderer, gpu) = super::gpu::test_renderer();
        let app = TestApp::new(THEMES);
        let mut harness = Harness::builder().with_size([1200.0, 700.0]).renderer(renderer).build_ui_state(run_app, app);
        super::gpu::install(&harness.ctx, &gpu);
        harness.run_steps(3);
        assert!(harness.query_by_label("Manage quick actions").is_some(), "none yet");
        harness.snapshot("basic_no_quick_actions");
        harness.get_by_label("Build a graph from scratch, in advanced mode").click();
        harness.run_steps(3);
        assert_eq!(harness.state().layout.mode, Mode::Advanced);
        assert!(harness.state().layout.is_shown(Pane::Graph), "the graph in front");
        harness.state_mut().layout.show(Pane::Home);
        harness.run_steps(2);
        assert!(harness.query_by_label_contains("Use the graph tab").is_some());
        // With some, the link's there in advanced mode only.
        let texts = crate::components::quick_actions::QUICK_ACTIONS;
        harness.state_mut().quick_actions = quick_actions::QuickActions::from_texts(texts, &PatchSets::default());
        harness.run_steps(2);
        assert!(harness.query_by_label("Manage quick actions").is_some());
        harness.get_by_label("Manage quick actions").click();
        harness.run_steps(2);
        assert!(harness.state().settings.as_ref().is_some_and(|s| s.section == preferences::Section::QuickActions));
        harness.state_mut().settings = None;
        harness.state_mut().layout.set_mode(Mode::Basic);
        harness.run_steps(2);
        assert!(!harness.state().layout.is_shown(Pane::Graph), "closed with advanced mode");
        assert!(harness.query_by_label("Manage quick actions").is_none());
    }

    /// The themes for fun, each with its picture in the home pane's corner, and Spangled's cards (the Spike Viewer's
    /// tetrodes, the Alarm Viewer's alarms) blue.
    #[test]
    fn the_themes_for_fun() {
        let app = TestApp::new(THEMES).with_quick_actions(crate::components::quick_actions::QUICK_ACTIONS);
        let (renderer, gpu) = super::gpu::test_renderer();
        let mut harness = Harness::builder().with_size([1400.0, 920.0]).renderer(renderer).build_ui_state(run_app, app);
        super::gpu::install(&harness.ctx, &gpu);
        harness.run_steps(3);
        let ctx = harness.ctx.clone();
        let fun = || THEMES.iter().enumerate().skip(2);
        let name = |theme: &Theme| theme.name.to_lowercase().replace(' ', "_");
        // The picture, with nothing in front of it.
        for (index, theme) in fun() {
            harness.state_mut().theme = index;
            theme.apply(&ctx);
            harness.run_steps(3);
            harness.snapshot(format!("theme_{}_home", name(theme)));
        }
        harness.get_by_role_and_label(egui::accesskit::Role::Button, "Standard LTX graph v0.5").click();
        harness.run_steps(3);
        let alarms = node_named(harness.state(), "Alarm Viewer");
        harness.state_mut().layout.show(Pane::Node(alarms));
        harness.state_mut().layout.show(Pane::Home);
        for (index, theme) in fun() {
            harness.state_mut().theme = index;
            theme.apply(&ctx);
            harness.run_steps(3);
            harness.snapshot(format!("theme_{}", name(theme)));
        }
    }

    #[test]
    fn quick_actions_build_the_graph_from_the_basic_view() {
        let mut app = TestApp::new(THEMES).with_quick_actions(crate::components::quick_actions::QUICK_ACTIONS);
        // Trials, when they're chosen, in a directory that isn't there (so they start from the first).
        let saved =
            serde_json::json!({ "types": { "Subject, date and trial": { "directory": "/nowhere/recordings" } } });
        let types = crate::components::BASE_DIRECTORIES;
        app.base_directories = BaseDirectories::new(types, Some(&saved));
        let (renderer, gpu) = super::gpu::test_renderer();
        let mut harness = Harness::builder().with_size([1400.0, 920.0]).renderer(renderer).build_ui_state(run_app, app);
        super::gpu::install(&harness.ctx, &gpu);
        harness.run_steps(3);
        assert_eq!(harness.state().layout.mode, Mode::Basic, "it starts in the basic view");
        harness.snapshot("basic_empty");
        let button = egui::accesskit::Role::Button;
        let offered = |h: &Harness<TestApp>, action: &str| h.query_by_role_and_label(button, action).is_some();
        // A pane open before goes behind the spike viewer. (The dev tools open as a tab beside home: home's brought
        // back to the front.)
        harness.state_mut().layout.toggle_dev_tools();
        harness.state_mut().layout.show(Pane::Home);
        harness.run_steps(2);
        assert_eq!(harness.state().base_directories.chosen(), Some(0));
        harness.get_by_role_and_label(button, "Standard LTX graph v0.5").click();
        harness.run_steps(3);
        let chosen = harness.state().base_directories.chosen().map(|i| types[i].name);
        assert_eq!(chosen, Some("Subject, date and trial"), "recording subjects' trials");
        for viewer in ["Spike Viewer", "Continuous Data Viewer", "TTL Viewer", "Tracker View"] {
            let id = node_named(harness.state(), viewer);
            assert_eq!(harness.state().layout.window(id), WindowState::Docked, "the {viewer} opens");
        }
        let group = |h: &Harness<TestApp>, viewer: &str| {
            let id = node_named(h.state(), viewer);
            h.state().layout.tab_group(Pane::Node(id)).unwrap()
        };
        let layout = &harness.state().layout;
        let (tracker, spikes, eeg) = (
            group(&harness, "Tracker View"),
            group(&harness, "Spike Viewer"),
            group(&harness, "Continuous Data Viewer"),
        );
        assert!(tracker.1 && spikes.1 && eeg.1, "the viewers in front");
        // Home and the dev tools, in the group that filled the layout, go where their tabs move least: the left.
        assert_eq!(layout.tab_group(Pane::Home), Some((tracker.0, false)), "home behind the tracker");
        assert_ne!(tracker.0, spikes.0);
        assert_eq!(layout.tab_group(Pane::DevTools), Some((tracker.0, false)), "the dev tools behind the tracker");
        assert_eq!(group(&harness, "TTL Viewer"), (eeg.0, false), "the TTLs behind the EEG");
        harness.snapshot("standard_ltx_layout");
        // The panes' toolbars, in the basic view, leave out what changes the graph.
        let buttons = |h: &Harness<TestApp>, label: &str| h.query_all_by_label(label).count();
        assert!(buttons(&harness, "Copy settings") > 0 && buttons(&harness, "Paste settings") > 0);
        for left_out in ["Enabled", "Show in basic view", "Delete"] {
            assert_eq!(buttons(&harness, left_out), 0, "no {left_out} in the basic view");
        }
        harness.state_mut().layout.toggle_dev_tools();
        harness.state_mut().layout.show(Pane::Home);
        harness.run_steps(2);
        assert!(harness.state().layout.is_shown(Pane::Home), "the basic view stays");
        assert!(!offered(&harness, "Standard LTX graph v0.5"), "not offered once done");
        assert!(offered(&harness, "Use VR computer") && offered(&harness, "Use synthetic data"));
        harness.snapshot("basic_after_quick_actions");
        harness.get_by_role_and_label(button, "Use VR computer").click();
        harness.run_steps(2);
        assert!(offered(&harness, "Use camera") && !offered(&harness, "Use VR computer"));
        let tracker = node_named(harness.state(), "Tracker View");
        assert_ne!(harness.state().layout.window(tracker), WindowState::Hidden, "it shows the positions");
        harness.snapshot("basic_using_vr");
        // Undone in one step.
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        harness.run_steps(2);
        assert!(offered(&harness, "Use VR computer"));
        // The Alarm Viewer opens its processor, in basic mode too (without its card there, to be sure it's the button).
        let (viewer, processor) =
            (node_named(harness.state(), "Alarm Viewer"), node_named(harness.state(), "Alarm Processor"));
        harness.state_mut().graph.get_mut(processor).unwrap().show_in_basic_override = Some(false);
        harness.state_mut().layout.show(Pane::Node(viewer));
        harness.run_steps(2);
        assert_eq!(harness.state().layout.window(processor), WindowState::Closed);
        harness.get_by_role_and_label(button, "Alarm Processor").click();
        harness.run_steps(2);
        assert_eq!(harness.state().layout.window(processor), WindowState::Docked);
        // Advanced mode, with the graph, and back.
        harness.get_by_label_contains("Advanced mode").click();
        harness.run_steps(2);
        assert_eq!(harness.state().layout.mode, Mode::Advanced);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Num1);
        harness.run_steps(2);
        assert_eq!(harness.state().layout.mode, Mode::Basic);

        // The basic view lists viewers, not other nodes, unless set otherwise.
        let card = |h: &Harness<TestApp>, label: &str| {
            h.query_by_role_and_label(egui::accesskit::Role::Button, label).is_some()
        };
        assert!(card(&harness, "Spike Viewer") && !card(&harness, "Spike Detector"));
        let detector = node_named(harness.state(), "Spike Detector");
        let viewer = node_named(harness.state(), "Spike Viewer");
        harness.state_mut().graph.get_mut(detector).unwrap().show_in_basic_override = Some(true);
        harness.state_mut().graph.get_mut(viewer).unwrap().show_in_basic_override = Some(false);
        harness.run_steps(2);
        assert!(!card(&harness, "Spike Viewer") && card(&harness, "Spike Detector"));

        // Closed, Home brings it back, in advanced mode too (the graph's in a tab of its own).
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::Advanced);
        harness.state_mut().perform(&ctx, Action::CloseHome);
        harness.run_steps(2);
        assert!(!harness.state().layout.is_shown(Pane::Home));
        harness.get_by_label_contains("Home: the components").click();
        harness.run_steps(2);
        assert!(harness.state().layout.is_shown(Pane::Home) && harness.state().layout.mode == Mode::Advanced);
    }

    #[test]
    fn changes_to_the_run_are_described() {
        let mut harness = harness();
        // Without the writers, so recording doesn't write files.
        for writer in ["Write LTX", "Write Raw"] {
            let id = node_named(harness.state(), writer);
            harness.state_mut().graph.remove(id);
        }
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        let detector = node_named(harness.state(), "Spike Detector");
        if let Some(Nodes::SpikeDetector(d)) = harness.state_mut().graph.get_mut(detector).map(|e| &mut e.node) {
            d.thresholds.set(0, 70.0);
        }
        harness.run_steps(3);
        let viewer = node_named(harness.state(), "TTL Viewer");
        harness.state_mut().graph.get_mut(viewer).unwrap().disabled = true;
        harness.run_steps(3);
        harness.state_mut().set_recording(Some(Arc::new(engine::Recording::default())));
        harness.run_steps(3);
        let marks: Vec<String> = harness.state().frame_times.marks.iter().map(|m| m.detail.clone()).collect();
        assert!(marks.iter().any(|m| m.contains("Settings of Spike Detector")), "{marks:?}");
        assert!(marks.iter().any(|m| m.contains("Recording started")), "{marks:?}");
        assert!(marks.iter().any(|m| m.contains("Disabled TTL Viewer")), "{marks:?}");
        // And marked again once a pass has used them.
        let used = |h: &Harness<TestApp>| {
            let marks = &h.state().frame_times.marks;
            marks.iter().any(|m| m.first_use && m.detail.contains("Recording started"))
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !used(&harness) && Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
            harness.run_steps(1);
        }
        assert!(used(&harness), "the first pass recording");
        harness.state_mut().set_recording(None);
        harness.state_mut().perform(&ctx, Action::Play);
    }

    #[test]
    fn nodes_are_disabled_from_their_menu() {
        let mut harness = harness();
        let detector = node_named(harness.state(), "Spike Detector");
        let at = on_node(&harness, "Spike Detector", [60.0, 40.0]);
        harness.event(egui::Event::PointerMoved(at));
        let button = egui::PointerButton::Secondary;
        let modifiers = Modifiers::NONE;
        harness.event(egui::Event::PointerButton { pos: at, button, pressed: true, modifiers });
        harness.event(egui::Event::PointerButton { pos: at, button, pressed: false, modifiers });
        harness.run_steps(2);
        harness.get_by_label("Disable").click();
        harness.run_steps(2);
        assert!(harness.state().graph.get(detector).unwrap().disabled);
        let viewer = node_named(harness.state(), "Spike Viewer");
        assert!(harness.state().graph.resolve()[&viewer].input_streams[0].is_none(), "nothing comes from it");
        harness.snapshot("graph_disabled_node");

        // A selected edge, from the Edit menu's Disable or Enable.
        let edge = harness.state().graph.edges()[0];
        harness.state_mut().selection.clear();
        harness.state_mut().selection.edge = Some(edge);
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::ToggleDisabled);
        assert!(harness.state().graph.is_edge_disabled(&edge));
        harness.state_mut().perform(&ctx, Action::ToggleDisabled);
        assert!(!harness.state().graph.is_edge_disabled(&edge));
        // And from its window's toggle.
        harness.state_mut().graph.get_mut(detector).unwrap().disabled = false;
        harness.state_mut().layout.open(detector, Some(Pane::Home));
        harness.run_steps(2);
        harness.get_by_label("Enabled").click();
        harness.run_steps(2);
        assert!(harness.state().graph.get(detector).unwrap().disabled);
    }

    /// Recording, then acquisition, stop when no one's used the app for as long as the preferences say (by default, an
    /// hour, then two): warned of first, and said after. Recording here goes nowhere: there's no base directory.
    #[test]
    fn what_no_one_is_using_stops_with_a_warning_first_and_a_notice_after() {
        let app = TestApp::new(THEMES);
        let (renderer, gpu) = super::gpu::test_renderer();
        let mut harness = Harness::builder().with_size([900.0, 600.0]).renderer(renderer).build_ui_state(run_app, app);
        super::gpu::install(&harness.ctx, &gpu);
        harness.run_steps(2);
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::Record);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while harness.state().recording.is_none() {
            assert!(Instant::now() < deadline, "timed out waiting to record");
            harness.run_steps(1);
        }
        let recording = |app: &TestApp| app.recording.is_some();
        let idle_for = |harness: &mut Harness<TestApp>, minutes: f64| {
            harness.state_mut().last_input = Instant::now();
            harness.state_mut().idle_extra = std::time::Duration::from_secs_f64(minutes * 60.0);
            harness.run_steps(2);
        };

        idle_for(&mut harness, 57.0);
        assert!(harness.query_by_label_contains("Recording will stop in").is_some(), "warned");
        assert!(recording(harness.state()));
        idle_for(&mut harness, 61.0);
        assert!(!recording(harness.state()) && harness.state().runner.is_some(), "only recording");
        assert!(harness.query_by_label_contains("Recording stopped at").is_some());
        idle_for(&mut harness, 116.0);
        assert!(harness.query_by_label_contains("Acquisition will stop in").is_some());
        idle_for(&mut harness, 121.0);
        assert!(harness.state().runner.is_none());
        assert_eq!(harness.state().stopped_unattended.len(), 2, "both said, till they're seen");

        // Any input carries on.
        harness.state_mut().stopped_unattended.clear();
        harness.state_mut().perform(&ctx, Action::Play);
        idle_for(&mut harness, 118.0);
        harness.event(egui::Event::PointerMoved(egui::pos2(10.0, 10.0)));
        harness.run_steps(2);
        assert!(harness.query_by_label_contains("will stop in").is_none());
        assert!(harness.state().runner.is_some());
        harness.state_mut().perform(&ctx, Action::Play);
    }

    /// With the window hidden (minimised, say), the app's logic still runs when it's woken, without drawing: so what's
    /// unattended stops all the same.
    #[test]
    fn what_no_one_is_using_stops_with_the_window_hidden() {
        let mut app = TestApp::new(THEMES);
        let ctx = egui::Context::default();
        app.perform(&ctx, Action::Play);
        app.logic(&ctx);
        assert!(app.runner.is_some());
        app.idle_extra = std::time::Duration::from_secs(121 * 60);
        app.logic(&ctx);
        assert!(app.runner.is_none(), "stopped, with nothing drawn");
        assert_eq!(app.stopped_unattended.len(), 1, "to say so when it's next shown");
    }

    /// Annotation types hidden in Settings aren't among the drawing tools, from when the app starts; and only so many
    /// recent files are kept, as Settings says.
    #[test]
    fn hidden_annotations_are_not_drawing_tools_and_recent_files_are_kept_as_set() {
        use crate::annotation::AnnotationTypeEnum;
        let mut harness = harness();
        let name = crate::AnnotationKind::ALL[0].info().name;
        let tool = |harness: &Harness<TestApp>| harness.query_by_label_contains(&format!("{name}: ")).is_some();
        assert!(tool(&harness));
        harness.state_mut().hidden.annotations.insert(name.into());
        harness.run_steps(2);
        assert!(!tool(&harness));

        let app = harness.state_mut();
        app.preferences.recent_files = 3;
        for i in 0..5 {
            app.remember(Path::new(&format!("/recent-{i}.json")));
        }
        assert_eq!(app.recent.len(), 3);
        assert!(app.recent[0].ends_with("recent-4.json"), "the latest first: {:?}", app.recent);
    }

    /// Node types hidden in Settings aren't offered for adding to a graph, from when the app starts.
    #[test]
    fn hidden_node_types_are_not_offered() {
        let mut harness = harness();
        harness.state_mut().hidden.nodes.insert("Spike Detector".into());
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::AddNode);
        harness.run_steps(2);
        assert!(harness.query_by_label("Spike Gain").is_some(), "the menu's open");
        assert!(harness.query_by_label("Spike Detector").is_none());
    }

    /// The test's patch set has one patch, which changes a Spike Detector's waveform, as a node type's patch would, if
    /// it was saved before version 1.
    fn pre_was_8(config: &mut config_patching::IncomingConfig) {
        for node in config.nodes().filter(|node| node["type"] == "SpikeDetector") {
            node["settings"]["pre"] = 12.into();
        }
    }
    /// The core's and the standard components' patches (so the example loads), and one of the test's own.
    static WITH_A_PATCH: [config_patching::PatchSet; 3] = [
        crate::config_patches::PATCHES,
        crate::standard::config_patches::PATCHES,
        config_patching::PatchSet {
            name: "test",
            version: "1.0.0",
            patches: &[config_patching::Patch::build("1.0.0", "0.0.0", pre_was_8)],
        },
    ];

    fn pre(graph: &Graph<Nodes>) -> u32 {
        let detector = graph.iter().find_map(|(_, e)| match &e.node {
            Nodes::SpikeDetector(d) => Some(d.pre),
            _ => None,
        });
        detector.unwrap()
    }

    #[test]
    fn what_is_saved_says_the_versions_that_saved_it_and_is_patched_when_read() {
        let mut app = TestApp::new(THEMES).with_config_patches(crate::components::CONFIG_PATCHES);
        app.load(&example()).unwrap();
        let path = std::env::temp_dir().join(format!("ephys-rs-versions-{}.json", std::process::id()));
        let base_directory = serde_json::Value::Null;
        std::fs::write(&path, serde_json::to_string(&app.save_file(&base_directory)).unwrap()).unwrap();
        let mut saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["versions"], serde_json::to_value(app.config_patches.versions()).unwrap());
        assert!(saved["versions"]["chen-neuro"].is_string(), "every set");

        // The patch is applied to what was saved before version 1: the example was saved before there were versions.
        let mut patched = TestApp::new(THEMES).with_config_patches(&WITH_A_PATCH);
        patched.load(&example()).unwrap();
        assert_eq!((pre(&app.graph), pre(&patched.graph)), (8, 12));
        patched.load(&path).unwrap();
        assert_eq!(pre(&patched.graph), 12, "saved without that set");

        saved["versions"]["test"] = "1.0.0".into();
        std::fs::write(&path, saved.to_string()).unwrap();
        patched.load(&path).unwrap();
        assert_eq!(pre(&patched.graph), 8, "saved since: up to the patch, which leaves it");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn copied_settings_say_the_versions_that_copied_them_a_line_for_each_node() {
        let mut app = TestApp::new(THEMES).with_config_patches(&WITH_A_PATCH);
        app.load(&example()).unwrap();
        let detector = node_named(&app, "Spike Detector");
        let viewer = node_named(&app, "Spike Viewer");
        let one = paste_settings::copy(&app.graph, &[detector], &app.config_patches);
        assert_eq!(one.lines().count(), 1, "to go in a line of notes: {one}");
        assert!(one.starts_with(r#"{"ephys-rs settings":{"core":"#), "{one}");
        assert!(one.contains(r#","test":"1.0.0"},"nodes":[{"#), "every set's version: {one}");
        assert_eq!(paste_settings::copy(&app.graph, &[detector, viewer], &app.config_patches).lines().count(), 2);

        // Patched as they'd be in a project.
        let pasted_pre = |text: &str| {
            let paste = paste_settings::PasteSettings::new(text, &app.graph, &app.config_patches).unwrap();
            let Some(Ok(pasted)) = paste.onto(detector, &app.graph) else { panic!() };
            let Nodes::SpikeDetector(d) = pasted.node else { panic!() };
            d.pre
        };
        let eight = one.replace(r#""pre":12"#, r#""pre":8"#);
        assert_eq!(pasted_pre(&eight.replace(r#""test":"1.0.0""#, r#""test":"0.9.0""#)), 12);
        assert_eq!(pasted_pre(&eight), 8, "copied since");
    }

    #[test]
    fn settings_are_copied_and_pasted_after_review() {
        let mut harness = harness();
        let detector = node_named(harness.state(), "Spike Detector");
        let copied = paste_settings::copy(&harness.state().graph, &[detector], &harness.state().config_patches);
        let threshold = |h: &Harness<TestApp>| match h.state().graph.get(detector).map(|e| &e.node) {
            Some(Nodes::SpikeDetector(d)) => d.thresholds.get(0),
            _ => unreachable!(),
        };
        let before = threshold(&harness);
        if let Some(Nodes::SpikeDetector(d)) = harness.state_mut().graph.get_mut(detector).map(|e| &mut e.node) {
            d.thresholds.set(0, before + 20.0);
        }
        let paste =
            paste_settings::PasteSettings::new(&copied, &harness.state().graph, &harness.state().config_patches)
                .unwrap();
        harness.state_mut().paste = Some(paste);
        harness.run_steps(2);
        assert!(harness.query_by_label("thresholds").is_some(), "says what changes");
        harness.snapshot("paste_settings");
        harness.get_by_label("Paste to 1 node").click();
        harness.run_steps(2);
        assert_eq!(threshold(&harness), before, "pasted back");
        assert!(harness.state().paste.is_none());

        // Onto a node (from its window, say), one node's settings go straight on.
        if let Some(Nodes::SpikeDetector(d)) = harness.state_mut().graph.get_mut(detector).map(|e| &mut e.node) {
            d.thresholds.set(0, before + 20.0);
        }
        let ctx = harness.ctx.clone();
        harness.state_mut().paste_text(&ctx, &copied, Some(detector));
        assert_eq!(threshold(&harness), before, "pasted straight on");
        assert!(harness.state().paste.is_none(), "without the window");
        // Not onto a node of another type.
        let viewer = node_named(harness.state(), "Spike Viewer");
        let graph_before = harness.state().graph.clone();
        harness.state_mut().paste_text(&ctx, &copied, Some(viewer));
        assert!(harness.state().graph == graph_before && harness.state().paste.is_none());
        // Several nodes' settings, it asks.
        let both = paste_settings::copy(&harness.state().graph, &[detector, viewer], &harness.state().config_patches);
        harness.state_mut().paste_text(&ctx, &both, Some(detector));
        assert!(harness.state().paste.is_some());
    }

    #[test]
    fn panes_have_settings_in_advanced_mode() {
        let mut harness = harness();
        // In basic mode: no settings, enabling or deleting in panes.
        harness.state_mut().layout.set_mode(Mode::Basic);
        let viewer = node_named(harness.state(), "Spike Viewer");
        harness.state_mut().layout.open(viewer, Some(Pane::Home));
        harness.run_steps(2);
        assert!(harness.query_by_label("Settings").is_none() && harness.query_by_label("Enabled").is_none());
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Num1);
        harness.run_steps(2);
        // The graph opens in front, in the largest group (the viewer's): the viewer's brought back in front of it.
        assert!(harness.state().layout.is_shown(Pane::Graph));
        harness.state_mut().layout.show(Pane::Node(viewer));
        harness.run_steps(2);
        harness.get_by_label("Settings").click();
        harness.run_steps(2);
        harness.get_by_label("Show in basic mode").click();
        harness.run_steps(2);
        assert_eq!(
            harness.state().graph.get(viewer).unwrap().show_in_basic_override,
            Some(false),
            "taken out of basic mode"
        );
    }

    /// When auto detect was started for node `node`'s setting (its gains, or thresholds), if it's going.
    fn auto_detect_started(app: &TestApp, node: NodeId) -> Option<std::time::Instant> {
        match &app.graph.get(node)?.node.val_out(0) {
            crate::ValOut::Gains(gains) => gains.detect.started,
            crate::ValOut::Thresholds(thresholds) => thresholds.detect.started,
            _ => None,
        }
    }

    /// How far along node `node`'s auto detect is, as its window sees it, while it's going.
    fn auto_detect_progress(app: &TestApp, node: NodeId) -> Option<f32> {
        let started = auto_detect_started(app, node)?;
        let seconds = match &app.graph.get(node)?.node.val_out(0) {
            crate::ValOut::Gains(gains) => gains.detect.seconds,
            crate::ValOut::Thresholds(thresholds) => thresholds.detect.seconds,
            _ => return None,
        };
        Some(crate::standard::auto_detect::estimated_progress(started, seconds))
    }

    /// Starts auto detect for node `node`'s setting (its gains, or thresholds), as of `at`, or (`None`) stops it: as
    /// its window does.
    fn set_auto_detect(app: &mut TestApp, node: NodeId, at: Option<std::time::Instant>) {
        match app.graph.get_mut(node).map(|entry| &mut entry.node) {
            Some(Nodes::ContinuousGain(gain)) => gain.gains.detect.started = at,
            Some(Nodes::SpikeGain(gain)) => gain.gains.detect.started = at,
            Some(Nodes::SpikeDetector(detector)) => detector.thresholds.detect.started = at,
            _ => panic!("not a node that detects its settings"),
        }
    }

    /// In the rig, the Continuous Gain only feeds the LTX writer, which only runs while recording; but its gains are
    /// to be detected before recording.
    #[test]
    fn auto_detect_runs_a_node_nothing_needs_yet() {
        let mut harness = harness();
        with_test_hardware(&mut harness);
        let gain = node_named(harness.state(), "Continuous Gain");
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::Play);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let (mut triggered, mut progress) = (false, 0.0f32);
        while progress == 0.0 && std::time::Instant::now() < deadline {
            harness.run_steps(1);
            let completed = harness.state().runner.as_ref().map_or(0, |runner| runner.stats().completed);
            if !triggered && completed > 5 {
                set_auto_detect(harness.state_mut(), gain, Some(std::time::Instant::now()));
                triggered = true;
            } else if triggered {
                progress = auto_detect_progress(harness.state(), gain).unwrap_or(1.0);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(triggered, "the run got going");
        assert!(progress > 0.0, "the auto detect made progress");
    }

    #[test]
    fn viewers_start_auto_detect_and_settings_updates_are_applied() {
        let mut harness = harness();
        // Nothing to decide about, so nothing in the way of the viewer.
        with_test_hardware(&mut harness);
        for writer in ["Write LTX", "Write Raw"] {
            let id = node_named(harness.state(), writer);
            harness.state_mut().graph.remove(id);
        }
        let (viewer, gain) = (node_named(harness.state(), "Spike Viewer"), node_named(harness.state(), "Spike Gain"));
        harness.state_mut().layout.open(viewer, Some(Pane::Home));
        harness.run_steps(2);
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        // Just the gains, from the viewer's toolbar.
        if let Some(Nodes::SpikeViewer(v)) = harness.state_mut().graph.get_mut(viewer).map(|e| &mut e.node) {
            v.detect = crate::standard::spikes::spike_viewer::ToDetect::Gains;
        }
        harness.run_steps(2);
        // Not the Run menu's: the viewer's, drawn after it.
        harness.get_all_by_label("Run").last().expect("the viewer's Run").click();
        harness.run_steps(2);
        let progress = |h: &Harness<TestApp>| auto_detect_progress(h.state(), gain);
        assert!(progress(&harness).is_some(), "the Spike Gain's auto detect, triggered");
        // While it's going, it can be stopped.
        harness.get_by_label("Stop").click();
        harness.run_steps(2);
        assert_eq!(progress(&harness), None, "stopped");
        // Gains its passes send it are applied, as an edit.
        let gains = crate::standard::spikes::Gains { gains: vec![0.25], ..Default::default() };
        let address = crate::commands::Address::Itself(gain);
        harness
            .state()
            .commands
            .send(address, crate::Command::SetGains(crate::standard::spikes::SetGains(gains.clone())));
        harness.run_steps(2);
        assert_eq!(harness.state().graph.get(gain).unwrap().node.val_out(0), gains.into(), "applied");
        harness.state_mut().perform(&ctx, Action::Play);
    }

    #[test]
    fn a_viewer_detects_the_thresholds_then_the_gains() {
        let mut harness = harness();
        // Nothing to decide about, so nothing in the way of the viewer.
        with_test_hardware(&mut harness);
        let (viewer, gain, detector) = (
            node_named(harness.state(), "Spike Viewer"),
            node_named(harness.state(), "Spike Gain"),
            node_named(harness.state(), "Spike Detector"),
        );
        harness.state_mut().layout.open(viewer, Some(Pane::Home));
        harness.run_steps(2);
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(2);
        let progress = |h: &Harness<TestApp>, node| auto_detect_progress(h.state(), node);
        // Not the Run menu's: the viewer's, drawn after it.
        harness.get_all_by_label("Run").last().expect("the viewer's Run").click();
        harness.run_steps(2);
        assert!(progress(&harness, detector).is_some(), "the thresholds first");
        assert_eq!(progress(&harness, gain), None, "the gains wait for them");
        assert!(harness.query_by_label("thresholds, then gains").is_some(), "it says so");
        // The thresholds done (or stopped from the detector's own window), the gains go.
        set_auto_detect(harness.state_mut(), detector, None);
        harness.run_steps(2);
        assert!(progress(&harness, gain).is_some(), "then the gains");
        harness.get_by_label("Stop").click();
        harness.run_steps(2);
        assert_eq!((progress(&harness, detector), progress(&harness, gain)), (None, None));
        // Stopped before the gains, they never go.
        harness.get_all_by_label("Run").last().unwrap().click();
        harness.run_steps(2);
        harness.get_by_label("Stop").click();
        harness.run_steps(4);
        assert_eq!((progress(&harness, detector), progress(&harness, gain)), (None, None), "stopped, both");
        harness.state_mut().perform(&ctx, Action::Play);
    }

    /// Real TCP, real passes and a real recording, started and stopped by a TTL channel of the VR computer's:
    /// everything it sends ends up in the LTX files, settings sent while recording wait for it to stop, and it's sent
    /// its state.
    #[test]
    fn a_vr_computer_is_recorded_and_its_settings_wait_for_recording_to_stop() {
        use crate::components::vr_computer::VrComputer;
        use crate::standard::other::ttl_recording_control::TtlRecordingControl;
        use crate::standard::recording::ltx::WriteLtx;
        use std::io::BufRead;
        use std::io::Write;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let directory = std::env::temp_dir().join(format!("ephys-rs-vr-{}", std::process::id()));
        let mut graph = Graph::default();
        let vr = graph.add(Nodes::VrComputer(VrComputer { port, ..Default::default() }), [0.0, 0.0]);
        let ltx = graph.add(Nodes::WriteLtx(WriteLtx::default()), [300.0, 0.0]);
        let link = |graph: &mut Graph<Nodes>, from, to| graph.connect(from, to).unwrap();
        let port_of = |node, role, index| engine::PortAddress { node, role, port_idx: index };
        for (output, input) in [(0, 2), (1, 4), (2, 5)] {
            link(&mut graph, port_of(vr, PortRole::DataStreamOut, output), port_of(ltx, PortRole::DataStreamIn, input));
        }
        link(&mut graph, port_of(ltx, PortRole::ValIn, 0), port_of(vr, PortRole::ValOutCmdIn, 0));
        let viewer = graph.add(Nodes::LogViewer(Default::default()), [300.0, 300.0]);
        link(&mut graph, port_of(vr, PortRole::DataStreamOut, 2), port_of(viewer, PortRole::DataStreamIn, 0));
        let control = TtlRecordingControl { line: 2, stop_on_down: true };
        let control = graph.add(Nodes::TtlRecordingControl(control), [300.0, 600.0]);
        link(&mut graph, port_of(vr, PortRole::DataStreamOut, 1), port_of(control, PortRole::DataStreamIn, 0));

        let mut harness = harness();
        harness.state_mut().graph = graph;
        // Recording in a base directory of the test's own, where the writer writes.
        let saved = serde_json::json!({
            "chosen": "A directory",
            "types": { "A directory": { "directory": directory.display().to_string() } },
        });
        let types = harness.state().base_directories.types();
        harness.state_mut().base_directories = BaseDirectories::new(types, Some(&saved));
        harness.run_steps(2);
        let until = |harness: &mut Harness<TestApp>, what: &str, done: &dyn Fn(&TestApp) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !done(harness.state()) {
                assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
                harness.run_steps(1);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let task = |app: &TestApp| match app.graph.get(vr).map(|e| &e.node) {
            Some(Nodes::VrComputer(node)) => node.custom.get("task").cloned(),
            _ => None,
        };
        let ctx = harness.ctx.clone();
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(1);
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .write_all(b"{\"type\": \"settings\", \"settings\": {\"task\": \"first\", \"maze\": {\"arms\": 8}, \"window_min_x\": 0, \"window_max_x\": 1000, \"window_min_y\": 0, \"window_max_y\": 800, \"pixels_per_metre\": 400, \"ttl_channels\": 2}}\n")
            .unwrap();
        // Channel 2 going up starts recording: sent straight after the settings that say there's a channel 2, before
        // the passes have them (it waits for them, rather than be dropped).
        stream.write_all(b"{\"type\": \"ttl\", \"time\": 999, \"idx\": 2, \"value\": 1}\n").unwrap();
        until(&mut harness, "the settings", &|app| task(app).as_deref() == Some("first"));
        until(&mut harness, "recording", &|app| app.recording.is_some());
        stream.write_all(b"{\"type\": \"pos\", \"time\": 1000, \"x\": 100, \"y\": 200}\n").unwrap();
        stream.write_all(b"{\"type\": \"ttl\", \"time\": 1000.25, \"idx\": 1, \"value\": 1}\n").unwrap();
        stream.write_all(b"{\"type\": \"log\", \"time\": 1000.5, \"line\": \"trial 1\"}\n").unwrap();
        stream.write_all(b"{\"type\": \"settings\", \"settings\": {\"task\": \"second\", \"window_min_x\": 0, \"window_max_x\": 1, \"window_min_y\": 0, \"window_max_y\": 1, \"pixels_per_metre\": 1, \"ttl_channels\": 2}}\n").unwrap();
        for _ in 0..30 {
            harness.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(task(harness.state()).as_deref(), Some("first"), "not while recording");
        // Taken by the Log Viewer on the GUI's side, its window open or not.
        use crate::standard::logs::log_viewer::KeptLines;
        let app = harness.state();
        let kept = app.ui_states.get(&app.graph, viewer).unwrap().borrow().downcast_ref().map(KeptLines::lines);
        assert_eq!(kept, Some(vec!["trial 1".to_string()]), "the Log Viewer has it too");
        // It's been told how long it's been acquiring and recording.
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        let mut states = std::io::BufReader::new(stream.try_clone().unwrap());
        let recording_for = loop {
            let mut line = String::new();
            states.read_line(&mut line).unwrap();
            let state: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(state["type"], "state");
            if let Some(recording) = state["recording_for"].as_f64() {
                assert!(state["acquiring_for"].as_f64().unwrap() > recording, "{state}");
                break recording;
            }
        };
        assert!((0.0..10.0).contains(&recording_for), "{recording_for}");
        // And channel 2 going down stops it.
        stream.write_all(b"{\"type\": \"ttl\", \"time\": 1000.75, \"idx\": 2, \"value\": 0}\n").unwrap();
        until(&mut harness, "the settings held back", &|app| task(app).as_deref() == Some("second"));
        harness.state_mut().perform(&ctx, Action::Play);
        harness.run_steps(1);
        crate::background::wait();

        let file = |extension: &str| {
            let found = std::fs::read_dir(&directory).unwrap().map(|f| f.unwrap().path());
            let found: Vec<PathBuf> = found.filter(|p| p.to_string_lossy().ends_with(extension)).collect();
            assert_eq!(found.len(), 1, "{extension}");
            std::fs::read(&found[0]).unwrap()
        };
        let pos = String::from_utf8_lossy(&file(".pos")).into_owned();
        for header in ["task first\r\n", "maze.arms 8\r\n", "position_metadata_source vr_computer\r\n"] {
            assert!(pos.contains(header), "{header:?} in {pos}");
        }
        assert!(pos.contains("num_pos_samples 1 "), "{pos}");
        // Just like a camera's.
        for header in ["window_max_x 1000\r\n", "pixels_per_metre 400\r\n", "position_coordinate_scale 1\r\n"] {
            assert!(pos.contains(header), "{header:?} in {pos}");
        }
        for repeated in ["\r\nwindow_min_x ", "\r\npixels_per_metre "] {
            assert_eq!(pos.matches(repeated).count(), 1, "{repeated:?} isn't repeated: {pos}");
        }
        let bytes = file(".pos");
        let start = bytes.windows(10).position(|w| w == b"data_start").unwrap() + 10;
        let coordinate = |at: usize| u16::from_be_bytes([bytes[start + at], bytes[start + at + 1]]);
        assert_eq!((coordinate(4), coordinate(6)), (100, 200), "as they came");
        assert_eq!(coordinate(8), 1023, "no second LED");
        let ttl = String::from_utf8_lossy(&file(".pos.ttl")).into_owned();
        assert!(ttl.contains("timing_led_radius 0\r\n") && ttl.contains("ttl_1 0.250000 1\r\n"), "{ttl}");
        assert!(ttl.contains("ttl_2 0.750000 0\r\n") && !ttl.contains("ttl_2 -"), "only while recording: {ttl}");
        assert_eq!(file(".txt"), b"0.500000 trial 1\r\n", "by the VR computer's clock, from the first position");
        std::fs::remove_dir_all(&directory).unwrap();
    }

    /// Undoing an auto detect's result brings the old gains back without detecting them again, and redoing its start
    /// doesn't start it again either: what a node's asked to do only for now never comes back.
    #[test]
    fn undo_and_redo_never_start_auto_detect_again() {
        let mut graph = Graph::<Nodes>::default();
        graph.add(Nodes::create(NodeType::named("Continuous Gain").unwrap()), [0.0, 0.0]);
        let annotations = Annotations::<AnnotationTypes>::default();
        let mut history = History::new(&graph, &annotations);
        fn gains(graph: &mut Graph<Nodes>) -> &mut crate::standard::spikes::Gains {
            let gain = graph.ids().next().unwrap();
            match &mut graph.get_mut(gain).unwrap().node {
                Nodes::ContinuousGain(node) => &mut node.gains,
                _ => unreachable!(),
            }
        }
        let before = gains(&mut graph).clone();
        gains(&mut graph).detect.started = Some(std::time::Instant::now());
        history.commit(&graph, &annotations);
        // The result: the gains chosen, no longer detecting.
        let chosen = crate::standard::spikes::Gains { gains: vec![2.0], ..before.clone() };
        *gains(&mut graph) = chosen.clone();
        history.commit(&graph, &annotations);

        let (mut undone, _) = history.undo().unwrap();
        assert_eq!(*gains(&mut undone), before, "the old gains, not detecting");
        history.commit(&undone, &annotations);
        assert!(history.can_redo(), "bringing it back isn't an edit");
        let (mut redone, _) = history.redo().unwrap();
        assert_eq!(*gains(&mut redone), chosen);
        history.undo();
        let (mut starting, _) = history.redo().unwrap();
        assert_eq!(gains(&mut starting).detect.started, None, "redoing the start doesn't start it again");
    }

    #[test]
    fn undo_restores_a_deleted_node() {
        let mut harness = harness();
        let id = node_named(harness.state(), "Spike Detector");
        let before = harness.state().snapshot().version;
        let edges = harness.state().graph.edges().len();
        harness.state_mut().selection.only(id);
        harness.key_press(Key::Backspace);
        harness.run_steps(2);
        assert!(!harness.state().graph.contains(id));
        assert!(harness.state().snapshot().version > before);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        harness.run_steps(2);
        assert!(harness.state().graph.contains(id));
        assert_eq!(harness.state().graph.edges().len(), edges);
    }
}

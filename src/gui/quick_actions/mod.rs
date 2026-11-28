//! People manage quick actions (see `crate::quick_action`) in Settings › Quick actions. Each is a file
//! (`name.quick-action.json`) in a folder beside the app's settings; a build has none of its own. Quick actions can be
//! made from the graph (the nodes selected, or all of them), changed, imported from files, and deleted. Any can be left
//! out of the basic view.
//!
//! The editor (`Editor`) shows a quick action's nodes and edges as a graph, on a canvas of its own (the app's canvas,
//! with `canvas::Extras`): under each node, what's done with it; each edge coloured by what's done to it. None can be
//! added or removed there. Beside the canvas, the inspector changes what's selected: a node's rule, its settings
//! (taken from the node it's found as, if wanted) and its window (see `placement`); an edge's rule; or, with nothing
//! selected, the quick action's name, description and base directory. The inspector's drawn with `widgets`.

mod compare;
mod editor;
mod placement;
mod widgets;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};

use super::icons::Icon;
use super::toolbar;
use crate::config_patching::PatchSets;
use crate::engine::NodesEnum;
use crate::quick_action::QuickAction;
use crate::theme::Colours;

pub use editor::{Editor, Outcome};

/// A file's a quick action if its name ends with this.
pub const EXTENSION: &str = ".quick-action.json";

/// A quick action, and its file: none only without a folder (in tests), for one the build ships.
pub struct Entry<N> {
    pub action: QuickAction<N>,
    pub file: Option<PathBuf>,
    /// When the file was last changed, if the file system says.
    pub modified: Option<std::time::SystemTime>,
}

/// The quick actions are files in a folder: people's own, made in the editor, pasted in, or copied there (the
/// release's zip has some to start with).
pub struct QuickActions<N> {
    /// The quick actions' files are in this folder, if there is one.
    pub folder: Option<PathBuf>,
    /// Without a folder (in tests), the quick actions are read from these texts instead, with no files.
    texts: &'static [&'static str],
    pub entries: Vec<Entry<N>>,
    /// What couldn't be read, and why, a line for each.
    pub problems: Vec<String>,
}

impl<N> Default for QuickActions<N> {
    fn default() -> Self {
        QuickActions { folder: None, texts: &[], entries: Vec::new(), problems: Vec::new() }
    }
}

impl<N: NodesEnum> QuickActions<N> {
    /// Quick actions read from texts, with no folder: tests' (see `crate::gui::App::with_quick_actions`).
    #[cfg(test)]
    pub fn from_texts(texts: &'static [&'static str], patches: &PatchSets) -> Self {
        let mut actions = QuickActions { texts, ..Default::default() };
        actions.reload(patches);
        actions
    }

    /// Reads the quick actions again, from the folder, in order of their files' names; or, without a folder, from
    /// the texts (see `from_texts`).
    pub fn reload(&mut self, patches: &PatchSets) {
        self.entries.clear();
        self.problems.clear();
        let Some(folder) = &self.folder else {
            for text in self.texts {
                match QuickAction::parse(text, patches) {
                    Ok(action) => self.entries.push(Entry { action, file: None, modified: None }),
                    Err(problem) => self.problems.push(problem),
                }
            }
            return;
        };
        let Ok(dir) = std::fs::read_dir(folder) else { return };
        let mut files: Vec<PathBuf> = dir
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(EXTENSION)))
            .collect();
        files.sort();
        for file in files {
            let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let read = std::fs::read_to_string(&file).map_err(|e| e.to_string());
            let modified = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
            match read.and_then(|text| QuickAction::parse(&text, patches)) {
                Ok(action) => self.entries.push(Entry { action, file: Some(file), modified }),
                Err(problem) => self.problems.push(format!("{name}: {problem}")),
            }
        }
    }

    /// Copies the quick actions in `files` into the folder, each as it is, to a new file named for it; returns how many
    /// were copied, and what couldn't be (a file that isn't a quick action, or can't be read here), and why.
    pub fn import(&self, files: &[PathBuf], patches: &PatchSets) -> (usize, Vec<String>) {
        let Some(folder) = &self.folder else { return (0, vec!["There is no folder for quick actions".into()]) };
        let (mut imported, mut problems) = (0, Vec::new());
        for file in files {
            let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let text = match std::fs::read_to_string(file) {
                Ok(text) => text,
                Err(e) => {
                    problems.push(format!("{name}: {e}"));
                    continue;
                }
            };
            let action = match QuickAction::<N>::parse(&text, patches) {
                Ok(action) => action,
                Err(problem) => {
                    problems.push(format!("{name}: {problem}"));
                    continue;
                }
            };
            let copied = std::fs::create_dir_all(folder).and_then(|()| {
                let to = new_file(folder, &action.name);
                std::fs::write(to, &text)
            });
            match copied {
                Ok(()) => imported += 1,
                Err(e) => problems.push(format!("{name}: {e}")),
            }
        }
        (imported, problems)
    }

    /// Saves `action` to `file`, or (with none) to a new file in the folder, named for it; returns the file.
    pub fn save(&self, action: &QuickAction<N>, file: Option<&Path>, patches: &PatchSets) -> Result<PathBuf, String> {
        let file = match file {
            Some(file) => file.to_path_buf(),
            None => {
                let folder = self.folder.as_ref().ok_or("There is no folder for quick actions")?;
                std::fs::create_dir_all(folder).map_err(|e| format!("Can't make {}: {e}", folder.display()))?;
                new_file(folder, &action.name)
            }
        };
        std::fs::write(&file, action.to_text(patches)).map_err(|e| format!("Can't save {}: {e}", file.display()))?;
        Ok(file)
    }
}

/// A quick action's name in lower case, a hyphen between words, for its file's name.
fn slug(name: &str) -> String {
    let words: Vec<String> =
        name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect();
    if words.is_empty() { "quick-action".to_string() } else { words.join("-") }
}

/// A new file in `folder` for a quick action named `name`: its name in lower case, a hyphen between words, and a
/// number after it if that's taken.
fn new_file(folder: &Path, name: &str) -> PathBuf {
    let stem = slug(name);
    let path = |n: usize| match n {
        1 => folder.join(format!("{stem}{EXTENSION}")),
        n => folder.join(format!("{stem}-{n}{EXTENSION}")),
    };
    (1..).map(path).find(|p| !p.exists()).unwrap_or_else(|| path(1))
}

/// The manager asks the app to do these.
pub enum Request {
    /// A new quick action from the nodes selected (or all, if none are).
    New,
    Edit(usize),
    Delete(usize),
    /// Files chosen, to copy into the folder.
    Import,
    OpenFolder,
}

/// Settings › Quick actions: the folder they're in (with a button to open it), buttons to make a new one and to import
/// files, what couldn't be read, and the list of them, scrolling, each offered in the basic view or not (`hidden`, by
/// name), with buttons to edit and delete it. What's asked for is added to `requests`.
pub fn manager_ui<N: NodesEnum>(
    ui: &mut egui::Ui,
    actions: &QuickActions<N>,
    hidden: &mut BTreeSet<String>,
    selected: usize,
    colours: &Colours,
    requests: &mut Vec<Request>,
) {
    let weak = |text: &str| RichText::new(text).small().color(colours.text_secondary);
    // Where the files are, with a button to open the folder, on a strip of its own.
    if let Some(folder) = &actions.folder {
        egui::Frame::new()
            .fill(colours.surface_raised)
            .stroke(egui::Stroke::new(1.0, colours.border))
            .corner_radius(4.0)
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let open = toolbar::small_icon_button(ui, Icon::Open, "Open the folder", "Open the folder");
                    if open.clicked() {
                        requests.push(Request::OpenFolder);
                    }
                    let path = RichText::new(folder.display().to_string()).color(colours.text_primary);
                    ui.add(egui::Label::new(path).truncate()).on_hover_text(folder.display().to_string());
                });
            });
        ui.add_space(6.0);
    }
    ui.horizontal(|ui| {
        let from = match selected {
            0 => "A new quick action, made from the graph".to_string(),
            1 => "A new quick action, made from the selected node".to_string(),
            n => format!("A new quick action, made from the {n} selected nodes"),
        };
        if ui.button("New…").on_hover_text(from).clicked() {
            requests.push(Request::New);
        }
        if actions.folder.is_some() && ui.button("Import…").on_hover_text("Quick actions' files").clicked() {
            requests.push(Request::Import);
        }
    });
    for problem in &actions.problems {
        ui.label(RichText::new(problem).small().color(colours.warning));
    }
    ui.add_space(6.0);
    // The list fills the width, and scrolls in what's left of the height, its rows striped.
    egui::ScrollArea::vertical().id_salt("quick action list").auto_shrink([false, false]).show(ui, |ui| {
        for (index, entry) in actions.entries.iter().enumerate() {
            let fill = if index % 2 == 1 { colours.surface_raised } else { egui::Color32::TRANSPARENT };
            egui::Frame::new().fill(fill).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 5)).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let name = &entry.action.name;
                        let mut on = !hidden.contains(name);
                        let offered =
                            ui.add(egui::Checkbox::without_text(&mut on)).on_hover_text("Offered in the basic view");
                        let checked = on;
                        let accessible = format!("Offer {name} in the basic view");
                        offered.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::CheckBox, true, checked, accessible.clone())
                        });
                        if offered.changed() {
                            match on {
                                true => hidden.remove(name),
                                false => hidden.insert(name.clone()),
                            };
                        }
                        // Room at the right for the buttons.
                        let text_width = (ui.available_width() - 56.0).max(120.0);
                        ui.vertical(|ui| {
                            ui.set_width(text_width);
                            ui.strong(name);
                            if !entry.action.description.is_empty() {
                                ui.label(weak(&entry.action.description));
                            }
                            if let Some(modified) = entry.modified {
                                let local: chrono::DateTime<chrono::Local> = modified.into();
                                ui.label(weak(&format!("Updated {}", local.format("%-d %b %Y, %H:%M"))));
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if entry.file.is_some()
                                && toolbar::small_icon_button(ui, Icon::Delete, "Delete", "Delete the file").clicked()
                            {
                                requests.push(Request::Delete(index));
                            }
                            if toolbar::small_icon_button(ui, Icon::Edit, "Edit", "Edit").clicked() {
                                requests.push(Request::Edit(index));
                            }
                        });
                    });
                },
            );
        }
    });
}

/// The app opens the quick actions' folder in the system's file manager with this.
pub fn open_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(folder).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_files_are_named_for_the_quick_action() {
        let dir = std::env::temp_dir().join(format!("ephys-rs-quick-actions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = new_file(&dir, "Use VR computer!");
        assert_eq!(first.file_name().unwrap(), "use-vr-computer.quick-action.json");
        std::fs::write(&first, "").unwrap();
        assert_eq!(new_file(&dir, "Use VR computer").file_name().unwrap(), "use-vr-computer-2.quick-action.json");
        assert_eq!(new_file(&dir, "…").file_name().unwrap(), "quick-action.quick-action.json");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quick_actions_are_imported_from_files_into_the_folder() {
        use crate::Nodes;
        let dir = std::env::temp_dir().join(format!("ephys-rs-imported-quick-actions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, folder) = (dir.join("from"), dir.join("quick_actions"));
        std::fs::create_dir_all(&from).unwrap();
        let text = crate::components::quick_actions::QUICK_ACTIONS[0];
        std::fs::write(from.join("a.json"), text).unwrap();
        std::fs::write(from.join("b.json"), "not a quick action").unwrap();
        let actions = QuickActions::<Nodes> { folder: Some(folder.clone()), ..Default::default() };
        let patches = PatchSets::default();
        let (imported, problems) = actions.import(&[from.join("a.json"), from.join("b.json")], &patches);
        assert_eq!(imported, 1);
        assert!(problems.len() == 1 && problems[0].starts_with("b.json"), "{problems:?}");
        let copied = folder.join("standard-ltx-graph-v0-5.quick-action.json");
        assert_eq!(std::fs::read_to_string(copied).unwrap(), text, "as it was");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

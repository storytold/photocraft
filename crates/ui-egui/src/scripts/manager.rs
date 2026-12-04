//! File › Scripts › Scripts Manager…: the scripts the user loaded, with their tags, to run again
//! without browsing for them. The list lives in the preferences; every change to it is a command
//! (`file.scripts.load`, `.remove`, `.setTags`), and a run is `file.scripts.run` with the script's
//! `index`, so automation can do all the window does.

use craft::host::{PickRequest, Picked};
use egui::Id;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The window's state; the list itself is in the preferences.
#[derive(Default)]
pub(crate) struct ManagerUi {
    /// The window is shown.
    pub(crate) open: bool,
    /// The selected script's place in the list.
    selected: Option<usize>,
    /// The tags field while it is typed in, with the script it was typed for ([`entry_key`]), so
    /// a draft never lands on another script when the list changes under it.
    tags: Option<(String, String)>,
}

/// What names a listed script for a tags draft: its name and file.
fn entry_key(name: &str, path: Option<&str>) -> String {
    format!("{name}\u{0}{}", path.unwrap_or_default())
}

enum Action {
    Load,
    Remove(usize),
    Run(usize),
    Stop,
    Select(usize),
}

/// Draw the Scripts Manager when it is open, and do what was clicked.
pub(crate) fn show(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !app.scripts.manager.open {
        return;
    }
    let env = craft::ui::runtime::env::Env::of_root(ctx);
    let tokens = env.tokens.tokens();
    let mut open = true;
    // Only what is drawn: a listed script's text stays in the preferences.
    let entries: Vec<(String, Option<String>, Vec<String>)> =
        app.session.prefs().scripts.entries.iter().map(|e| (e.name.clone(), e.path.clone(), e.tags.clone())).collect();
    let selected = app.scripts.manager.selected.filter(|i| *i < entries.len());
    let running = app.scripts.running();
    let can_run = super::can_run(app);
    let mut action: Option<Action> = None;
    // Leaving the tags field and clicking a button are one click: both happen.
    let mut tags_commit: Option<(usize, String, String)> = None;
    egui::Window::new(tl!("Scripts Manager"))
        .id(Id::unique("scripts-manager"))
        .open(&mut open)
        .default_width(tokens.size.popup_min * 2.0)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button(tl!("Load…")).clicked() {
                    action = Some(Action::Load);
                }
                if ui.add_enabled(selected.is_some(), egui::Button::new(tl!("Remove"))).clicked() {
                    action = selected.map(Action::Remove);
                }
                ui.separator();
                if ui.add_enabled(selected.is_some() && !running && can_run, egui::Button::new(tl!("Run"))).clicked() {
                    action = selected.map(Action::Run);
                }
                if ui.add_enabled(running, egui::Button::new(tl!("Stop"))).clicked() {
                    action = Some(Action::Stop);
                }
            });
            ui.separator();
            let row = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().id_salt("scripts-manager-list").max_height(row * 10.0).show(ui, |ui| {
                if entries.is_empty() {
                    ui.weak(tl!("No scripts yet. Load… adds .js and .jsx files."));
                }
                for (i, (name, path, tags)) in entries.iter().enumerate() {
                    // The tags show as text too, not only in the field below.
                    let label = if tags.is_empty() { name.clone() } else { format!("{name}  [{}]", tags.join(", ")) };
                    let r = ui.selectable_label(selected == Some(i), label);
                    let r = match path {
                        Some(p) => r.on_hover_text(p),
                        None => r,
                    };
                    if r.clicked() {
                        action = Some(Action::Select(i));
                    }
                    if r.double_clicked() && can_run && !running {
                        action = Some(Action::Run(i));
                    }
                }
            });
            if let Some(i) = selected
                && let Some((name, path, tags)) = entries.get(i)
            {
                let key = entry_key(name, path.as_deref());
                // A draft typed for another script (the list changed under it) is dropped.
                if app.scripts.manager.tags.as_ref().is_some_and(|(k, _)| *k != key) {
                    app.scripts.manager.tags = None;
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let label = ui.label(tl!("Tags:"));
                    let mut text = app.scripts.manager.tags.as_ref().map_or_else(|| tags.join(", "), |(_, t)| t.clone());
                    let r = ui
                        .add(egui::TextEdit::singleline(&mut text).desired_width(tokens.size.popup_min * 1.4).hint_text(tl!("comma-separated")))
                        .labelled_by(label.id);
                    if r.changed() {
                        app.scripts.manager.tags = Some((key.clone(), text.clone()));
                    }
                    if r.lost_focus() && app.scripts.manager.tags.is_some() {
                        tags_commit = Some((i, key.clone(), text));
                    }
                });
                ui.weak(tl!("The first tag is what the script sees as app.name when it runs from this list."));
            }
            if !can_run {
                ui.separator();
                ui.weak(tl!("This build of PhotoCraft can't run scripts."));
            }
        });
    if !open {
        app.scripts.manager.open = false;
    }
    if let Some((i, key, text)) = tags_commit {
        app.scripts.manager.tags = None;
        // Only onto the script it was typed for, at the place it has now.
        let now = app.session.prefs().scripts.entries.get(i).map(|e| entry_key(&e.name, e.path.as_deref()));
        if now.as_deref() == Some(key.as_str()) {
            let set = app.run("file.scripts.setTags", json!({ "index": i, "tags": text }));
            report(app, set);
        }
    }
    let result = match action {
        None => return,
        Some(Action::Select(i)) => {
            app.scripts.manager.selected = Some(i);
            app.scripts.manager.tags = None;
            return;
        }
        Some(Action::Stop) => {
            // As the Stop window's Stop: the run ends as cancelled, its dialog with it.
            if let Some(a) = app.scripts.run.as_mut() {
                a.run.cancel();
            }
            return;
        }
        Some(Action::Load) => load(app),
        Some(Action::Remove(i)) => {
            app.scripts.manager.tags = None;
            let r = app.run("file.scripts.remove", json!({ "index": i }));
            let n = app.session.prefs().scripts.entries.len();
            app.scripts.manager.selected = (n > 0).then(|| i.min(n - 1));
            r
        }
        Some(Action::Run(i)) => app.run("file.scripts.run", json!({ "index": i })),
    };
    report(app, result);
}

/// Shows a failure in the status bar: a cancelled file dialog is none.
fn report(app: &mut PhotocraftApp, result: Result<Value, String>) {
    if let Err(e) = result
        && e != crate::file_dialog::CANCELLED
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// Load…: add the chosen `.js` / `.jsx` files to the list, each through `file.scripts.load`.
fn load(app: &mut PhotocraftApp) -> Result<Value, String> {
    let request = super::in_last_dir(app, PickRequest::open_many("script").filter(tl!("Scripts"), &["jsx", "js"]));
    app.ask_file(request, |app, picked| {
        let loads: Vec<Value> = match picked {
            Picked::Paths(paths) => paths.into_iter().map(|p| json!({ "path": p.to_string_lossy() })).collect(),
            // The web gives the files' contents: the list keeps their text.
            Picked::Contents(files) => files
                .into_iter()
                .map(|(name, bytes)| match String::from_utf8(bytes) {
                    Ok(source) => Ok(json!({ "name": name, "source": source })),
                    Err(_) => {
                        let template = "{name} is not UTF-8 text.";
                        Err(crate::i18n::fmt(tl!(template), &[("name", &name)]))
                    }
                })
                .collect::<Result<_, _>>()?,
            Picked::Saved { .. } | Picked::Cancelled | Picked::Unavailable(_) | Picked::Failed(_) | Picked::Downloaded(_) => {
                return Err(crate::file_dialog::CANCELLED.into());
            }
        };
        // Each file on its own: one that can't be loaded doesn't keep the others out, and says why.
        let mut last = Ok(Value::Null);
        let mut failed = Vec::new();
        for params in loads {
            match app.run("file.scripts.load", params) {
                Ok(listed) => {
                    app.scripts.manager.selected = listed["index"].as_u64().and_then(|i| usize::try_from(i).ok());
                    app.scripts.manager.tags = None;
                    last = Ok(listed);
                }
                Err(e) => failed.push(e),
            }
        }
        if failed.is_empty() { last } else { Err(failed.join("; ")) }
    })
}

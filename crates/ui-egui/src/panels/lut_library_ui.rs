//! Color Lookup's LUT library list. Color Lookup keeps its compact 3D LUT File picker; this list
//! opens below it only when asked for (Browse LUT Library, see `section`). It holds
//! "None", Favorites, Recent, the built-in looks and every installed pack
//! (`photocraft_engine::lut_library`) as collapsible sections, with a nested section for each
//! folder inside a pack. Rows show the file name only (long names end in an ellipsis; the tooltip has
//! the full path and the file's details) and a star.
//!
//! - While open, the list fills the Properties group (it grows and shrinks with the window).
//!   Closing it, or leaving the layer, ends any preview it started, so the canvas shows the
//!   committed LUT again.
//! - Up / Down move a cursor through the LUTs (and scroll to it) while the list or the filter box
//!   has focus; Enter applies the cursor's LUT, Esc drops it. Hovering a row for a moment does
//!   the same as the cursor. Both only *preview* on the canvas (no history); a click or Enter
//!   applies the LUT through Color Lookup's `file` / `lut` params, so the document embeds the table
//!   and never depends on the library afterwards.
//! - A folder or `.zip` dropped on the window while this list is showing installs as a pack (drops
//!   at any other time open as usual); files added by hand show up within a couple of seconds.
//!
//! The listing and each pack's folder tree are cached in egui memory by library revision. Only open
//! sections produce rows, and the list is virtualised, so a pack of thousands of LUTs costs nothing
//! until it is opened and little after.

mod draw;
mod install;
mod rows;
mod scans;
mod section;
mod steps;

use self::draw::{chevron, star};
use self::install::install_dialog;
pub use self::install::{end_stale_preview, install_path, is_pack_drop, on_job_event};
pub use self::section::{applied, section};

use std::collections::HashMap;
use std::path::Path;

use craft::ui::buttons::Button;
use craft::ui::contract::{Show as _, clicked};
use egui::{Align2, EventFilter, FontId, Id, Pos2, Rect, Role, Sense, Ui, WidgetInfo, vec2};
use photocraft_doc::LayerId;
use photocraft_engine::lut_library::{LutLibrary, LutLibraryExt};
use serde_json::{Value, json};

use self::rows::{Row, Source};
use self::scans::Scans;
use crate::PhotocraftApp;
use crate::theme::Tokens;

const ROW_H: f32 = 28.0;
const INDENT: f32 = 14.0;
const MIN_LIST_H: f32 = 112.0;
/// What the editor needs below the list (path row, Trilinear, Dither, visibility, Reset) until
/// [`finish`] has measured it, and the breathing room kept under the editor.
const BELOW_LIST_GUESS: f32 = 150.0;
const BOTTOM_MARGIN: f32 = 8.0;
const STAR_ZONE: f32 = 26.0;
const REMOVE_ZONE: f32 = 92.0;
const PREVIEW_AFTER: f64 = 0.15;

/// What the browser chose.
pub enum Pick {
    /// A built-in look (or "none"), by id.
    Look(String),
    /// An installed LUT, by absolute path.
    File(String),
}

impl Pick {
    /// The `layer.setAdjustment` params that preview or apply it.
    pub fn params(&self) -> Value {
        match self {
            Pick::Look(id) => json!({"lut": id}),
            Pick::File(path) => json!({"file": path}),
        }
    }
}

/// The layer's current LUT, as the Color Lookup editor knows it.
pub struct Current<'a> {
    /// `"none"`, a built-in look id, or `"custom"` (a LUT loaded from a file).
    pub look: &'a str,
    /// The loaded table's name.
    pub name: &'a str,
}

fn memory<T: Clone + Send + Sync + 'static>(ui: &Ui, id: Id) -> Option<T> {
    ui.data(|d| d.get_temp::<T>(id))
}

fn remember<T: Clone + Send + Sync + 'static>(ui: &Ui, id: Id, value: T) {
    ui.data_mut(|d| d.insert_temp(id, value));
}

/// `Pack/path.cube` of an installed LUT's absolute path.
fn id_of(lib: &LutLibrary, path: &str) -> Option<String> {
    Path::new(path).strip_prefix(lib.root()).ok().map(|p| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
}

fn pick_of(row: &Row, src: &Source, lib: Option<&LutLibrary>) -> Option<Pick> {
    match row {
        Row::None => Some(Pick::Look("none".into())),
        Row::Look(i) => src.builtins.get(*i).map(|(id, _)| Pick::Look((*id).into())),
        Row::Lut { pack, idx, .. } => {
            let (pack, lut) = (src.packs.get(*pack)?, src.packs.get(*pack)?.info.luts.get(*idx)?);
            Some(Pick::File(lib?.path_of(&pack.info.name, &lut.file).to_string_lossy().into_owned()))
        }
        _ => None,
    }
}

fn dup_label(of: &str) -> String {
    format!("{} {of}", tl!("Duplicate of"))
}

/// Width the "Duplicate of …" label of the pack `name` needs on the right of its header.
fn dup_zone(ctx: &egui::Context, src: &Source, name: &str) -> f32 {
    let Some(of) = src.redundant.get(name) else { return REMOVE_ZONE };
    let job = egui::text::LayoutJob::simple_singleline(dup_label(of), FontId::proportional(12.0), egui::Color32::WHITE);
    ctx.fonts_mut(|f| f.layout_job(job)).size().x + 16.0
}

/// Where the path and name of the library LUT last applied to `layer` are kept ([`applied`]).
fn loaded_id(layer: LayerId) -> Id {
    Id::unique(("lutlib-loaded", layer.0))
}

/// Call after the rest of the Color Lookup editor is drawn: measures how tall everything below the
/// list is, so the list can use all the room that is left.
pub fn finish(ui: &Ui, layer: LayerId) {
    let Some(bottom) = memory::<f32>(ui, Id::unique(("lutlib-list-bottom", layer.0))) else { return };
    let below = ui.min_rect().bottom() - bottom;
    if below > 0.0 && below < 600.0 {
        remember(ui, Id::unique(("lutlib-below", layer.0)), below);
    }
}

/// The browser. `layer` keys the per-layer state; `builtins` are `(id, label)`. It only reports what
/// was picked: the caller applies it and, when that worked, calls [`applied`].
pub fn browser(app: &mut PhotocraftApp, ui: &mut Ui, layer: LayerId, cur: &Current, builtins: &[(&str, &str)]) -> Option<Pick> {
    let t = Tokens::get(ui.ctx());
    let ctx = ui.ctx().clone();
    let scans = Scans::get(&ctx);
    let has_library = app.session.lut_library().is_some();
    let was_shown = install::browser_visible(&ctx);
    install::mark_shown(&ctx);

    steps::watch_hand_edits(app, ui, &scans);
    let listing = rows::listing(app, ui);

    let open_id = Id::unique("lutlib-open");
    let mut open: HashMap<String, bool> = memory(ui, open_id).unwrap_or_default();
    let filter_id = Id::unique("lutlib-filter");
    let mut filter: String = memory(ui, filter_id).unwrap_or_default();
    let (mut loaded, mut loaded_name): (String, String) = memory(ui, loaded_id(layer)).unwrap_or_default();
    if cur.look != "custom" {
        loaded.clear();
    } else if !loaded.is_empty() && loaded_name.is_empty() {
        loaded_name = cur.name.to_string();
    } else if loaded_name != cur.name {
        loaded.clear();
    }
    let confirm_id = Id::unique("lutlib-confirm");
    // The pack whose Delete is asked for. The question does not outlive the list: coming back to it
    // later, one click must not delete a pack.
    let mut confirm: String = if was_shown { memory(ui, confirm_id).unwrap_or_default() } else { String::new() };
    let mut asked: Option<String> = None;
    let cursor_id = Id::unique(("lutlib-cursor", layer.0));
    // The keyboard cursor: the LUT's key and the row it is on (a LUT can be listed twice).
    let (key, row): (String, usize) = memory(ui, cursor_id).unwrap_or_default();
    let mut cursor = steps::Cursor { key, row };

    // Filter and Install Pack… share one row.
    let mut install_clicked = false;
    let filter_resp = ui
        .horizontal(|ui| {
            let button_w = if has_library { 116.0 } else { 0.0 };
            let r = ui.add(egui::TextEdit::singleline(&mut filter).hint_text(tl!("Filter")).desired_width((ui.available_width() - button_w - 8.0).max(60.0)));
            if has_library {
                install_clicked = clicked(&Button::new(tl!("Install Pack…")).show(ui));
            }
            r
        })
        .inner;

    let lib = app.session.lut_library();
    let redundant = lib.map(|l| scans.redundant(&ctx, l.root(), l.packs_rev)).unwrap_or_default();
    let (favorites, recent): (Vec<String>, Vec<String>) = lib.map(|l| (l.favorites().to_vec(), l.recent().to_vec())).unwrap_or_default();
    let empty = (std::sync::Arc::new(Vec::new()), std::sync::Arc::new(HashMap::new()));
    let (packs, ids) = listing.as_ref().map_or((&empty.0, &empty.1), |l| (&l.packs, &l.ids));
    let src = Source {
        packs: packs.as_slice(),
        ids,
        builtins,
        custom_shown: cur.look == "custom" && loaded.is_empty(),
        needle: filter.trim().to_lowercase(),
        open: &open,
        favorites: &favorites,
        recent: &recent,
        redundant: &redundant,
    };
    let rows = src.rows();
    // The rows may have moved since the cursor was stored (a LUT was starred, a pack installed).
    cursor.reconcile(&rows, &src);
    let applied_key: Option<String> = match cur.look {
        "none" => Some("none".into()),
        "custom" => lib.and_then(|l| id_of(l, &loaded)).map(|id| format!("lut:{id}")),
        look => Some(format!("look:{look}")),
    };
    let (list_id, scroll_id, state_id) =
        (Id::unique(("lutlib-list", layer.0)), Id::unique(("lutlib-scroll", layer.0)), Id::unique(("lutlib-scroll-state", layer.0)));

    // Arrow keys move the cursor while the list or the filter box has focus.
    let focused = ui.memory(|m| m.has_focus(list_id)) || filter_resp.has_focus();
    let (mut commit, scroll_to) = if focused { steps::keys(ui, &rows, &src, applied_key.as_ref(), &mut cursor, lib) } else { (None, None) };

    // The list fills what the Properties group has left: it follows the window, not a fixed size.
    // The height of what the editor draws below the list is measured by `finish` (the frame
    // before), so nothing here depends on a guessed layout.
    let below: f32 = memory(ui, Id::unique(("lutlib-below", layer.0))).unwrap_or(BELOW_LIST_GUESS);
    let list_h = (ui.clip_rect().bottom() - ui.cursor().min.y - below - BOTTOM_MARGIN).max(MIN_LIST_H);
    let (saved_offset, saved_h): (f32, f32) = memory(ui, state_id).unwrap_or((0.0, list_h));
    let well = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), list_h));
    ui.painter().rect(well, t.radius_sm, t.field, egui::Stroke::new(1.0, t.field_border), egui::StrokeKind::Inside);
    let mut area = egui::ScrollArea::vertical().id_salt(scroll_id).max_height(list_h).min_scrolled_height(list_h).auto_shrink([false, false]);
    if let Some(i) = scroll_to {
        let top = i as f32 * ROW_H;
        let offset = if top < saved_offset {
            top
        } else if top + ROW_H > saved_offset + saved_h {
            top + ROW_H - saved_h
        } else {
            saved_offset
        };
        area = area.vertical_scroll_offset(offset.max(0.0));
    }
    let mut toggled: Option<(String, bool)> = None;
    let (mut remove, mut starred, mut hovered): (Option<String>, Option<String>, Option<usize>) = (None, None, None);
    let mut clicked_row = false;
    let out = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
                for i in range {
                    let Some(row) = rows.get(i) else { continue };
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                    let key = src.key_of(row);
                    let (applied, at_cursor) =
                        (key.is_some() && key == applied_key, i == cursor.row && key.as_deref() == Some(cursor.key.as_str()) && !cursor.key.is_empty());
                    if applied {
                        ui.painter().rect_filled(rect, t.radius_sm, t.row_selected);
                    } else if at_cursor {
                        ui.painter().rect_filled(rect, t.radius_sm, t.accent_soft);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, t.radius_sm, t.hover);
                    }
                    let (text, depth) = match row {
                        Row::None => (tl!("None").to_string(), 0),
                        Row::Custom => (cur.name.to_string(), 0),
                        Row::Look(k) => (tl!(builtins.get(*k).map_or("", |b| b.1)).to_string(), 1),
                        Row::Lut { pack, idx, depth } => {
                            (src.packs.get(*pack).and_then(|p| p.info.luts.get(*idx)).map(|l| l.name.clone()).unwrap_or_default(), *depth)
                        }
                        Row::Header { title, depth, .. } => (title.clone(), *depth),
                    };
                    let mut x = rect.left() + 8.0 + f32::from(depth) * INDENT;
                    let mid = rect.center().y;
                    if let Row::Header { open, .. } = row {
                        chevron(ui, Pos2::new(x + 4.0, mid), *open, t.text_dim);
                        x += 14.0;
                    }
                    let is_header = matches!(row, Row::Header { .. });
                    // Leave room on the right for the star or the pack's label; long names end in "…".
                    let reserve = match row {
                        Row::Lut { .. } => STAR_ZONE + 6.0,
                        Row::Header { pack: Some(name), .. } if src.redundant.contains_key(name) => dup_zone(&ctx, &src, name),
                        Row::Header { pack: Some(_), .. } => REMOVE_ZONE + 8.0,
                        _ => 8.0,
                    };
                    let mut job =
                        egui::text::LayoutJob::simple_singleline(text.clone(), FontId::proportional(13.0), if is_header { t.text_dim } else { t.text });
                    job.wrap = egui::text::TextWrapping {
                        max_width: (rect.right() - reserve - x).max(24.0),
                        max_rows: 1,
                        break_anywhere: true,
                        overflow_character: Some('…'),
                    };
                    let galley = ctx.fonts_mut(|f| f.layout_job(job));
                    ui.painter().galley(Pos2::new(x, mid - galley.size().y / 2.0), galley, t.text);
                    let info = if is_header {
                        WidgetInfo::labeled(Role::DisclosureTriangle, true, &text)
                    } else {
                        WidgetInfo::selected(Role::ListBoxOption, true, applied, &text)
                    };
                    resp.widget_info(move || info.clone());

                    let mut in_star = false;
                    let mut in_remove = false;
                    match row {
                        Row::Lut { pack, idx, .. } => {
                            let id = src.lut_id(*pack, *idx).unwrap_or_default();
                            let path = lib
                                .map(|l| {
                                    l.path_of(
                                        src.packs.get(*pack).map_or("", |p| &p.info.name),
                                        src.packs.get(*pack).and_then(|p| p.info.luts.get(*idx)).map_or("", |l| &l.file),
                                    )
                                    .to_string_lossy()
                                    .into_owned()
                                })
                                .unwrap_or_default();
                            let fav = favorites.contains(&id);
                            if fav || resp.hovered() {
                                star(ui, Pos2::new(rect.right() - STAR_ZONE / 2.0 - 2.0, mid), fav, if fav { t.accent_text } else { t.text_faint });
                            }
                            in_star = resp.interact_pointer_pos().is_some_and(|p| p.x > rect.right() - STAR_ZONE);
                            let tip_id = id.clone();
                            resp.clone().on_hover_ui(|ui| {
                                ui.label(tip_id);
                                if let Some(h) = scans.header(&path) {
                                    let kind = match h.kind {
                                        photocraft_engine::lut_library::meta::Kind::Cube3d => tl!("3D cube"),
                                        photocraft_engine::lut_library::meta::Kind::Cube1d => tl!("1D cube"),
                                        photocraft_engine::lut_library::meta::Kind::ThreeDl => "3DL",
                                        photocraft_engine::lut_library::meta::Kind::Look => tl!("LUT look"),
                                    };
                                    ui.label(if h.size > 0 {
                                        crate::i18n::fmt(tl!("{kind}, size {n}"), &[("kind", kind), ("n", &h.size.to_string())])
                                    } else {
                                        kind.to_string()
                                    });
                                    if !h.title.is_empty() {
                                        ui.label(crate::i18n::fmt(tl!("Title: {title}"), &[("title", &h.title)]));
                                    }
                                    if h.custom_domain {
                                        ui.label(tl!("Declares an input range other than 0 to 1"));
                                    }
                                }
                                if photocraft_engine::lut_library::meta::looks_like_conversion(&text) {
                                    ui.label(tl!("The name suggests a technical conversion, not a creative look"));
                                }
                            });
                        }
                        Row::Header { pack: Some(name), .. } => {
                            let dup = src.redundant.get(name);
                            let label = if confirm == *name {
                                Some((tl!("Delete").to_string(), t.danger))
                            } else if resp.hovered() {
                                Some((tl!("Remove Pack").to_string(), t.text_faint))
                            } else {
                                dup.map(|of| (dup_label(of), t.accent_text))
                            };
                            if let Some((label, c)) = label {
                                ui.painter().text(Pos2::new(rect.right() - 8.0, mid), Align2::RIGHT_CENTER, label, FontId::proportional(12.0), c);
                            }
                            let zone = if dup.is_some() { dup_zone(&ctx, &src, name) } else { REMOVE_ZONE };
                            in_remove = resp.interact_pointer_pos().is_some_and(|p| p.x > rect.right() - zone);
                        }
                        _ => {}
                    }
                    if resp.hovered() && key.is_some() {
                        hovered = Some(i);
                        ctx.request_repaint_after(std::time::Duration::from_millis(160));
                    }
                    if resp.clicked() {
                        clicked_row = true;
                        match row {
                            Row::Lut { pack, idx, .. } if in_star => starred = src.lut_id(*pack, *idx),
                            Row::Header { pack: Some(name), .. } if in_remove => {
                                if confirm == *name {
                                    remove = Some(name.clone());
                                } else {
                                    asked = Some(name.clone());
                                }
                            }
                            Row::Header { key, open, .. } => toggled = Some((key.clone(), !open)),
                            _ => commit = commit.take().or_else(|| pick_of(row, &src, lib)),
                        }
                    }
                }
            })
        })
        .inner;
    remember(ui, state_id, (out.state.clamped_offset().y, out.inner_rect.height()));
    remember(ui, Id::unique(("lutlib-list-bottom", layer.0)), out.inner_rect.bottom());
    // The list takes keyboard focus when clicked; Up / Down must not move focus away from it.
    let list_resp = ui.interact(out.inner_rect, list_id, Sense::focusable_noninteractive());
    if clicked_row {
        list_resp.request_focus();
    }
    if ui.memory(|m| m.has_focus(list_id)) {
        ui.memory_mut(|m| m.set_focus_lock_filter(list_id, EventFilter { vertical_arrows: true, ..EventFilter::default() }));
    }

    // Preview what the cursor or a resting pointer is on, without touching history.
    let rested = ui.input(|i| i.pointer.time_since_last_movement()) as f64 > PREVIEW_AFTER;
    let target = if !cursor.key.is_empty() {
        rows.get(cursor.row)
    } else if rested {
        hovered.and_then(|i| rows.get(i))
    } else {
        None
    };
    let preview = if commit.is_none() { target.filter(|r| src.key_of(r) != applied_key).and_then(|r| pick_of(r, &src, lib)) } else { None };
    steps::show_preview(app, ui, layer, preview.as_ref());

    if let Some((key, state)) = toggled {
        open.insert(key, state);
    }
    if install_clicked {
        install_dialog(app);
    }
    // Any click but the second one on Delete, and a changed filter, takes the question back.
    if clicked_row || filter_resp.changed() || ui.input(|i| i.pointer.any_click()) {
        confirm = asked.unwrap_or_default();
    }
    if let Some(name) = remove {
        let _ = app.run("lut.removePack", json!({"name": name}));
    }
    if let Some(id) = starred {
        let _ = app.run("lut.favorite", json!({"id": id}));
    }
    if commit.is_some() {
        cursor.key.clear();
    }
    remember(ui, open_id, open);
    remember(ui, filter_id, filter);
    remember(ui, confirm_id, confirm);
    remember(ui, cursor_id, (cursor.key, cursor.row));
    remember(ui, loaded_id(layer), (loaded, loaded_name));
    commit
}

#[cfg(test)]
#[path = "lut_library_ui_tests.rs"]
mod tests;

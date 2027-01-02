use std::sync::TryLockError;

use craft::font_manager::picker::{FontFilters, FontPickerSettings, FontPreviewSize, FontScript};
use craft::text::ui::character::FontPickerSource;
use craft::ui::contract::Bind;
use photocraft_engine::prefs::FontPreview;

use super::{Arc, PhotocraftApp, PoisonError, json};

/// Font families: the catalog's (bundled and installed) and those the host serves
/// (`photocraft_text::served`, fetched when picked). Cached until the catalog or the served list changes.
pub fn families() -> Arc<Vec<String>> {
    type Cached = Option<((u64, u64, bool), Arc<Vec<String>>)>;
    static FAMILIES: std::sync::Mutex<Cached> = std::sync::Mutex::new(None);
    let catalog = photocraft_text::fonts::catalog();
    let key = families_key();
    let mut cached = FAMILIES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((k, v)) = cached.as_ref()
        && *k == key
    {
        return v.clone();
    }
    let mut v: Vec<String> = catalog.families().to_vec();
    for f in photocraft_text::served::families() {
        if !v.contains(&f) {
            v.push(f);
        }
    }
    v.sort_by_key(|s| s.to_lowercase());
    let v = Arc::new(v);
    *cached = Some((key, v.clone()));
    v
}

/// Whether the first scan of the installed fonts still runs, so a catalog lookup would wait for it.
fn scanning() -> bool {
    let catalog = photocraft_text::fonts::catalog();
    // A catalog without the installed fonts (web, tests) has nothing to wait for: its first lookup reads the bundled ones.
    Arc::ptr_eq(catalog, photocraft_text::fonts::installed_catalog()) && !catalog.is_ready()
}

/// [`families`] for the panels, which draw every frame: empty while the font scan runs, instead of freezing the window
/// until it ends (#22904). The font picker is disabled meanwhile and wakes the window afterwards.
pub(crate) fn families_unless_scanning() -> Arc<Vec<String>> {
    if scanning() { Arc::default() } else { families() }
}

/// [`styles`] for the panels: empty while the font scan runs.
pub(crate) fn styles_unless_scanning(family: &str) -> Vec<String> {
    if scanning() { Vec::new() } else { styles(family) }
}

/// Changes whenever [`families`] does: a family installed or served while the app runs reaches the font menus with no
/// command or input, so the regions that show them hold this in their versions.
pub(crate) fn families_key() -> (u64, u64, bool) {
    // The scan publishes its families, moving the generation, just before lookups stop waiting for it.
    let scanning = scanning();
    (photocraft_text::fonts::catalog().generation(), photocraft_text::served::generation(), scanning)
}

/// Style names available for a family: the names of the catalog's faces of it (named instances included),
/// "Regular" when it has none. The picker's style rows list the same faces.
pub fn styles(family: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for face in photocraft_text::fonts::catalog().styles(family) {
        if !names.contains(&face.style) {
            names.push(face.style);
        }
    }
    if names.is_empty() { vec!["Regular".into()] } else { names }
}

/// Reads the shared font database without waiting for it: `None` while the font scan runs or
/// another thread holds the engine (a background job laying out or re-rendering type, which can take
/// seconds on a large document). The panels draw every frame, so they show what they can meanwhile
/// instead of freezing.
pub(crate) fn with_fonts_unless_busy<T>(f: impl FnOnce(&mut photocraft_text::FontDb) -> T) -> Option<T> {
    let engine = photocraft_text::try_shared()?;
    let mut held = match engine.try_lock() {
        Ok(held) => held,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => return None,
    };
    Some(f(&mut held.fonts))
}

/// Resolve the real subfamily label for a style carrying a PostScript name against `fonts`,
/// verifying that explicit variation overrides have not moved a variable instance off its style.
pub(super) fn selected_style_with_fonts(fonts: &mut photocraft_text::FontDb, style: &photocraft_doc::text::CharStyle) -> Option<String> {
    let ps = style.postscript_name.as_ref()?;
    let faces = fonts.faces(&style.font_family);
    if let Some(face) = faces.iter().find(|f| f.postscript_name.as_ref() == Some(ps)) {
        let matches_default = face.axes.is_empty()
            || (face.italic == style.italic
                && face.weight.round() as u16 == style.weight
                && face
                    .axes
                    .iter()
                    .all(|(tag, _, def, _)| tag == "opsz" || style.variations.iter().find(|v| &v.axis == tag).is_none_or(|v| (v.value - def).abs() <= 0.5)));
        if matches_default {
            return Some(face.style.clone());
        }
    }
    let inst = fonts.instance_by_postscript(&style.font_family, ps)?;
    let face = faces.get(inst.face_index)?;
    let has_wght_override = style.variations.iter().any(|v| v.axis == "wght" && v.value.is_finite());
    let matches_inst = inst.italic == style.italic
        && (has_wght_override || inst.weight.round() as u16 == style.weight)
        && face.axes.iter().all(|(tag, min, def, max)| {
            if tag == "opsz" {
                return true;
            }
            let Some(override_val) = style.variations.iter().find(|v| &v.axis == tag && v.value.is_finite()).map(|v| v.value) else {
                return true;
            };
            let target = inst.axes.iter().find(|(t, _)| t == tag).map_or(*def, |(_, v)| *v);
            let clamped = if min.is_finite() && max.is_finite() && min <= max { override_val.clamp(*min, *max) } else { override_val };
            (clamped - target).abs() <= 0.5
        });
    matches_inst.then_some(inst.style)
}

/// PSD text can identify a face only by its PostScript name. Show its real subfamily too,
/// verifying that explicit variation overrides have not moved a variable instance off its style.
pub(crate) fn selected_style(style: &photocraft_doc::text::CharStyle) -> String {
    // Drawn every frame: while the font scan runs or a job holds the engine, the stored style name stands in.
    if style.postscript_name.is_some()
        && let Some(Some(label)) = with_fonts_unless_busy(|fonts| selected_style_with_fonts(fonts, style))
    {
        return label;
    }
    if !style.font_style.is_empty() {
        return style.font_style.clone();
    }
    photocraft_text::fonts::fallback_style(f32::from(style.weight), style.italic)
}

/// Localized style label for the dropdown. The raw string stays the engine's `fontStyle` key;
/// the words (weights and "Italic") are translated in the `fontWeight` context, where "Light"
/// means a weight — unlike the Camera Raw "Light" section.
pub fn style_label(style: &str) -> String {
    style.split(' ').map(|w| crate::i18n::tr_ctx(crate::i18n::current(), "fontWeight", w)).collect::<Vec<_>>().join(" ")
}

/// Starts scanning the installed fonts on a background thread (desktop start-up), so choosing
/// the Type tool doesn't stall the UI while they are read (#3021), and follows fonts installed
/// while the app runs (`installed_fonts`). Does nothing on the web.
pub fn warm_fonts() {
    #[cfg(not(target_arch = "wasm32"))]
    crate::text::installed_fonts::start();
    photocraft_text::warm_shared();
}

/// The text the font menu's preview sets: the selected characters while typing, else the type
/// target's whole text, on one line and at most 60 characters. `None` without a type target or
/// with blank text (the preview then shows its sample).
pub(super) fn preview_text(app: &PhotocraftApp) -> Option<String> {
    let (layer, range) = defaults::target(app)?;
    let text = &crate::type_tool::text_layer(&app.session.active()?.doc, crate::type_tool::LayerId(layer))?.text;
    use crate::type_tool::defaults;

    let (start, len) = range.map_or((0, usize::MAX), |[a, b]| (a, b.saturating_sub(a)));
    preview_line(text.chars().skip(start).take(len))
}

/// Keep only the preview prefix. Whitespace is tentative until a following nonblank character
/// proves it is inside a line; a line ending discards it, just as trimming before joining does.
pub(super) fn preview_line(chars: impl Iterator<Item = char>) -> Option<String> {
    const LIMIT: usize = 60;
    let mut line = String::with_capacity(LIMIT);
    let (mut count, mut end, mut end_count, mut in_line) = (0, 0, 0, false);
    for c in chars {
        if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            line.truncate(end);
            count = end_count;
            in_line = false;
        } else if c.is_whitespace() {
            if in_line && count < LIMIT {
                line.push(c);
                count += 1;
            }
        } else {
            if !in_line && !line.is_empty() {
                line.push(' ');
                count += 1;
            }
            if count == LIMIT {
                return Some(line);
            }
            line.push(c);
            count += 1;
            end = line.len();
            end_count = count;
            in_line = true;
            if count == LIMIT {
                return Some(line);
            }
        }
    }
    line.truncate(end);
    (!line.is_empty()).then_some(line)
}

/// The scripts the font pickers' script row offers: Latin, the Indic scripts, then the East Asian ones and Thai.
const PICKER_SCRIPTS: [FontScript; 13] = [
    FontScript::Latin,
    FontScript::Devanagari,
    FontScript::Bengali,
    FontScript::Gurmukhi,
    FontScript::Gujarati,
    FontScript::Odia,
    FontScript::Tamil,
    FontScript::Telugu,
    FontScript::Kannada,
    FontScript::Malayalam,
    FontScript::EastAsian,
    FontScript::Japanese,
    FontScript::Thai,
];

/// The font picker's most recent families the settings may hold, whatever the preference says.
const MAX_RECENT_FONTS: usize = 100;

/// What the font pickers of one pass edit: the stars, recents and filters. The picker writes them through its
/// `Bind`s, so the values live here, owned by the caller, until [`finish_font_state`] stores what changed.
pub(crate) struct FontSourceState {
    /// The picker's settings as the pass edits them.
    pub(crate) settings: FontPickerSettings,
    /// The settings as the pass began, to tell what the pass changed.
    before: FontPickerSettings,
    filters: FontFilters,
    preview_text: Option<String>,
    served: Vec<String>,
}

/// The state for one pass's pickers: settings from the prefs and `UiState.recent_fonts`, the filters from
/// `UiState.font_filters`, the preview text and the served families the catalog lacks.
pub(crate) fn font_state(app: &PhotocraftApp) -> FontSourceState {
    let prefs = app.session.prefs();
    // `FontPickerSettings` is non-exhaustive: start from its default and set every field.
    let mut settings = FontPickerSettings::default();
    settings.favorites = photocraft_engine::font_library_cmds::favorite_fonts(&app.session);
    settings.recent = app.ui.recent_fonts.clone();
    settings.recent_limit = (prefs.type_.recent_fonts as usize).min(MAX_RECENT_FONTS);
    settings.preview = match prefs.type_.font_preview {
        FontPreview::Off => FontPreviewSize::None,
        FontPreview::Small => FontPreviewSize::Small,
        FontPreview::Medium => FontPreviewSize::Medium,
        FontPreview::Large => FontPreviewSize::Large,
        FontPreview::ExtraLarge => FontPreviewSize::ExtraLarge,
        FontPreview::Huge => FontPreviewSize::Huge,
    };
    settings.names_in_english = prefs.type_.show_font_names_in_english;
    // The families that cover the interface language's script list as a group under the recents (#15305).
    settings.language_fonts_first = true;
    let catalog = photocraft_text::fonts::catalog();
    let served = photocraft_text::served::families().into_iter().filter(|f| catalog.family(f).is_none()).collect();
    FontSourceState { before: settings.clone(), settings, filters: app.ui.font_filters.clone(), preview_text: preview_text(app), served }
}

#[cfg(test)]
#[path = "localized_font_order_tests.rs"]
mod localized_font_order_tests;

impl FontSourceState {
    /// The picker's source over this state. A typed search matches family and style names and lists "Family Style"
    /// rows (#17345); every picker over it applies the picked style with the family. The unfiltered list has the
    /// emoji families in their own section after the recents (#17350).
    pub(crate) fn source(&mut self) -> FontPickerSource<'_> {
        let catalog = photocraft_text::fonts::catalog();
        let mut source = FontPickerSource::new(catalog)
            .search_styles(true)
            .emoji_section(true)
            .settings(Bind::bound(&mut self.settings))
            .filters(Bind::bound(&mut self.filters))
            .served(&self.served)
            .scripts(&PICKER_SCRIPTS);
        if let Some(text) = self.preview_text.as_deref() {
            source = source.preview_text(text);
        }
        source
    }
}

/// Stores what the pass's pickers changed: a changed star as `type.font.favorite {family, on}` (favourites stay
/// engine prefs), the recent list (capped by the preference at once) and the filters.
pub(crate) fn finish_font_state(app: &mut PhotocraftApp, state: FontSourceState) {
    let FontSourceState { settings, before, filters, .. } = state;
    let stars = before
        .favorites
        .iter()
        .filter(|f| !settings.favorites.contains(f))
        .map(|f| (f, false))
        .chain(settings.favorites.iter().filter(|f| !before.favorites.contains(f)).map(|f| (f, true)));
    for (family, on) in stars {
        if let Err(e) = app.run("type.font.favorite", json!({"family": family, "on": on})) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
    // The cap applies on every pass, so lowering the preference trims the list without a pick.
    let cap = (app.session.prefs().type_.recent_fonts as usize).min(MAX_RECENT_FONTS);
    let mut recent = settings.recent;
    recent.truncate(cap);
    if recent != app.ui.recent_fonts {
        app.ui.recent_fonts = recent;
    }
    app.ui.font_filters = filters;
}

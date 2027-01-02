//! The Preferences window's settings struct and rules: which engine preferences the window edits, and what each
//! row looks like beyond its type.

use std::collections::BTreeMap;

use craft::ui::contract::LeastWidth;
use craft::ui::patterns::preferences::{RuleKind, SettingRule};
use craft::ui::runtime::env::Word;
use photocraft_engine::prefs::{self, SECTIONS};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The engine's editable preference pages, by their serde names: the settings struct the window's document is
/// built over. The engine's other preference fields (shortcuts, layouts, remembered dialogs) are not Preferences
/// pages and stay out of the document.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct PrefPages {
    general: GeneralPage,
    interface: prefs::Interface,
    workspace: WorkspacePage,
    notifications: NotificationsPage,
    tools: ToolsPage,
    history_log: prefs::HistoryLog,
    file_handling: FileHandlingPage,
    export: prefs::Export,
    performance: prefs::Performance,
    scratch_disks: prefs::ScratchDisks,
    cursors: prefs::Cursors,
    transparency_and_gamut: prefs::TransparencyAndGamut,
    units_and_rulers: prefs::UnitsAndRulers,
    guides_grid_and_slices: prefs::GuidesGridAndSlices,
    plug_ins: prefs::PlugIns,
    #[serde(rename = "type")]
    type_: prefs::TypePrefs,
    enhanced_controls: EnhancedControlsPage,
    raw_defaults: prefs::RawDefaults,
    integrations: prefs::Integrations,
}

/// The Workspace page adds the Restore Default Workspaces button after its settings. Its placeholder never becomes a
/// preference.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct WorkspacePage {
    #[serde(flatten)]
    settings: prefs::Workspace,
    restore_default_workspaces: bool,
}

/// The General page adds a button after its engine-backed settings. Its placeholder never becomes a preference.
#[derive(Deserialize, Default, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct GeneralPage {
    #[serde(flatten)]
    settings: prefs::General,
    reset_warning_dialogs: bool,
}

/// The window takes the rows' order from the keys' order: the dropdowns, the Options box's left column and then its
/// right one as the reference application orders them (#25918), the rest after, and the button last.
impl Serialize for GeneralPage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{Error as _, SerializeMap as _};
        let Value::Object(fields) = serde_json::to_value(&self.settings).map_err(S::Error::custom)? else {
            return Err(S::Error::custom("the General settings are not a table"));
        };
        let mut map = serializer.serialize_map(None)?;
        for key in GENERAL_KEY_ORDER {
            if let Some(value) = fields.get(*key) {
                map.serialize_entry(key, value)?;
            }
        }
        for (key, value) in fields.iter().filter(|(key, _)| !GENERAL_KEY_ORDER.contains(&key.as_str())) {
            map.serialize_entry(key, value)?;
        }
        map.serialize_entry("resetWarningDialogs", &self.reset_warning_dialogs)?;
        map.end()
    }
}

/// The General keys in the page's row order (serde_json's map sorts them).
const GENERAL_KEY_ORDER: &[&str] = &[
    "colorPicker",
    "hudColorPicker",
    "imageInterpolation",
    "autoUpdateOpenDocuments",
    "autoShowHomeScreen",
    "useLegacyNewDocumentInterface",
    "skipTransformWhenPlacing",
    "useLegacyFreeTransform",
    "beepWhenDone",
    "exportClipboard",
    "resizeImageDuringPlace",
    "alwaysCreateSmartObjectsWhenPlacing",
];

/// The Options box of General (#25918): its left column, then its right one, with the reference application's labels.
/// Settings PhotoCraft lacks leave their slot out.
const GENERAL_OPTIONS_LEFT: [(&str, &str); 5] = [
    ("autoUpdateOpenDocuments", "Auto-Update Open File-based Documents"),
    ("autoShowHomeScreen", "Auto show the Home Screen"),
    ("useLegacyNewDocumentInterface", "Use Legacy “New Document” Interface"),
    ("skipTransformWhenPlacing", "Skip Transform when Placing"),
    ("useLegacyFreeTransform", "Use Legacy Free Transform"),
];
const GENERAL_OPTIONS_RIGHT: [(&str, &str); 4] = [
    ("beepWhenDone", "Beep When Done"),
    ("exportClipboard", "Export Clipboard"),
    ("resizeImageDuringPlace", "Resize Image During Place"),
    ("alwaysCreateSmartObjectsWhenPlacing", "Always Create Smart Objects when Placing"),
];
const GENERAL_OPTIONS_GROUP: &str = "Options";

/// The three zoom settings General stores and the Tools page shows (#25918): the stand-in key on Tools, the stored
/// key and the label.
const TOOLS_ZOOM_ROWS: [(&str, &str, &str); 3] = [
    ("tools.zoomWithScrollWheel", "general.zoomWithScrollWheel", "Zoom with Scroll Wheel"),
    ("tools.animatedZoom", "general.animatedZoom", "Animated Zoom"),
    ("tools.zoomResizesWindows", "general.zoomResizesWindows", "Zoom Resizes Windows"),
];

/// The Tools page (#18997): Enable Gestures first, then the engine's Tools settings in their field order, with Use
/// WinTab after Use Paintbrush Tip to Erase. Enable Gestures shows `enhancedControls.touchGestures`, the one value: its
/// edit goes there, and the Enhanced Controls page no longer lists it. Use WinTab shows `tools.tabletInput` as a check
/// box (on: WinTab, off: Windows Ink); its edit goes there.
#[derive(Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct ToolsPage {
    enable_gestures: bool,
    use_win_tab: bool,
    zoom_with_scroll_wheel: bool,
    animated_zoom: bool,
    zoom_resizes_windows: bool,
    #[serde(flatten)]
    settings: prefs::Tools,
}

impl Default for ToolsPage {
    fn default() -> Self {
        Self::of(&prefs::EnhancedControls::default(), &prefs::General::default(), &prefs::Tools::default())
    }
}

impl ToolsPage {
    fn of(enhanced: &prefs::EnhancedControls, general: &prefs::General, tools: &prefs::Tools) -> Self {
        Self {
            enable_gestures: enhanced.touch_gestures,
            use_win_tab: tools.tablet_input == prefs::TabletInput::WinTab,
            zoom_with_scroll_wheel: general.zoom_with_scroll_wheel,
            animated_zoom: general.animated_zoom,
            zoom_resizes_windows: general.zoom_resizes_windows,
            settings: tools.clone(),
        }
    }
}

/// The window takes the rows' order from the keys' order: Enable Gestures, the Tools settings in their field order, and
/// Use WinTab placed after the stylus eraser row, where the reference application has it.
impl Serialize for ToolsPage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{Error as _, SerializeMap as _};
        let Value::Object(fields) = serde_json::to_value(&self.settings).map_err(S::Error::custom)? else {
            return Err(S::Error::custom("the Tools settings are not a table"));
        };
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("enableGestures", &self.enable_gestures)?;
        for key in TOOLS_KEY_ORDER {
            if let Some(value) = fields.get(*key) {
                map.serialize_entry(key, value)?;
            }
            if *key == "eraseWithBrushTipOnStylusEraser" {
                map.serialize_entry("useWinTab", &self.use_win_tab)?;
            }
            // The right column starts with General's three zoom settings, then Zoom Clicked Point to Center (#25918).
            if *key == "springLoadedTimingMs" {
                map.serialize_entry("zoomWithScrollWheel", &self.zoom_with_scroll_wheel)?;
                map.serialize_entry("animatedZoom", &self.animated_zoom)?;
                map.serialize_entry("zoomResizesWindows", &self.zoom_resizes_windows)?;
            }
        }
        for (key, value) in fields.iter().filter(|(key, _)| !TOOLS_KEY_ORDER.contains(&key.as_str())) {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

/// The File Handling page (#25903): the reference application's File Saving Options and File Compatibility boxes, the
/// Recent File List row below them, then PhotoCraft's own rows. File Extension shows `fileHandling.lowercaseExtension`
/// as a dropdown (`lower` / `upper`); its edit goes there, and the stored check box is not shown.
#[derive(Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct FileHandlingPage {
    file_extension: String,
    #[serde(flatten)]
    settings: prefs::FileHandling,
}

impl Default for FileHandlingPage {
    fn default() -> Self {
        Self::of(&prefs::FileHandling::default())
    }
}

impl FileHandlingPage {
    fn of(settings: &prefs::FileHandling) -> Self {
        Self { file_extension: extension_choice(settings.lowercase_extension).into(), settings: settings.clone() }
    }
}

/// The File Extension entry of `lowercase` (`lower` or `upper`).
fn extension_choice(lowercase: bool) -> &'static str {
    if lowercase { "lower" } else { "upper" }
}

/// The window takes the rows' order from the keys' order: the reference rows in its order (the File Extension stand-in
/// after Image Previews), then the other File Handling settings in their field order.
impl Serialize for FileHandlingPage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{Error as _, SerializeMap as _};
        let Value::Object(fields) = serde_json::to_value(&self.settings).map_err(S::Error::custom)? else {
            return Err(S::Error::custom("the File Handling settings are not a table"));
        };
        let mut map = serializer.serialize_map(None)?;
        for key in FILE_HANDLING_KEY_ORDER {
            if *key == "fileExtension" {
                map.serialize_entry(key, &self.file_extension)?;
            } else if let Some(value) = fields.get(*key) {
                map.serialize_entry(key, value)?;
            }
        }
        for (key, value) in fields.iter().filter(|(key, _)| !FILE_HANDLING_KEY_ORDER.contains(&key.as_str())) {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

/// The File Handling page's keys in the order its rows show (serde_json's map sorts them): the reference rows, then
/// `prefs::FileHandling`'s other fields in their field order.
const FILE_HANDLING_KEY_ORDER: &[&str] = &[
    "imagePreviews",
    "fileExtension",
    "saveInBackground",
    "autosave",
    "autosaveMinutes",
    "doNotAppendCopy",
    "ignoreExifProfileTag",
    "ignoreRotationMetadata",
    "askBeforeSavingLayeredTiff",
    "disablePsdCompression",
    "maximizePsdCompatibility",
    "recentFileCount",
    "lowercaseExtension",
    "recoverOnLaunch",
    "pdfDpi",
    "pdfFirstPage",
    "pdfLastPage",
    "exrAcesCg",
    "pcraftFullComposite",
    "rasterizeSvgGroupsDeeperThan",
    "recentFiles",
    "recentOpened",
    "lutFolder",
    "scriptsFolder",
];

/// File Handling › File Extension (#25903), a dropdown over [`LOWERCASE_EXTENSION`].
pub(super) const FILE_EXTENSION: &str = "fileHandling.fileExtension";
/// The setting File Extension shows.
const LOWERCASE_EXTENSION: &str = "fileHandling.lowercaseExtension";

/// The keys of `prefs::Tools` in its field order (serde_json's map sorts them).
const TOOLS_KEY_ORDER: &[&str] = &[
    "useShiftKeyForToolSwitch",
    "overscroll",
    "enableFlickPanning",
    "doubleClickLayerMaskLaunchesSelectAndMask",
    "varyRoundBrushHardnessOnHud",
    "disableBrushOpacityOnHud",
    "arrowKeysRotateBrushTip",
    "eraseWithBrushTipOnStylusEraser",
    "tabletInput",
    "snapVectorToolsAndTransformsToPixelGrid",
    "showReferencePoint",
    "showToolGroupsOnHoverInToolbar",
    "springLoadedToolShortcuts",
    "springLoadedTimingMs",
    "zoomClickedPointToCenter",
    "showTransformationValues",
    "showTooltips",
    "showHighlightOnRollover",
    "layerMaskDoubleClickAnswered",
    "rightClickWithPaintingTools",
    "useTabletPressure",
    "disableTouchDrawing",
    "pressureCurve",
    "bundleNudges",
    "nudgeBundlePauseMs",
];

/// The Notifications page (#17388), in its order: the intro line, the System alerts info row, the
/// one Tooltips switch, then Enable quiet mode with Rich Tooltips under it (#17389, #17390). The two
/// text values are placeholders the window draws as its own rows and never writes back;
/// `showTooltips` carries the merged value of the two older "Show tooltips" keys, which the page no
/// longer shows. The draft keeps Rich Tooltips' own value while quiet mode is on, so turning quiet
/// mode off brings it back.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct NotificationsPage {
    intro: String,
    system_alerts: String,
    show_tooltips: bool,
    quiet_mode: bool,
    rich_tooltips: bool,
}

impl Default for NotificationsPage {
    fn default() -> Self {
        let engine = prefs::Notifications::default();
        Self { intro: String::new(), system_alerts: String::new(), show_tooltips: true, quiet_mode: engine.quiet_mode, rich_tooltips: engine.rich_tooltips }
    }
}

/// The Enhanced Controls page (#25897), in its order: the Haptic Response box's requirement line and its check box, then
/// PhotoCraft's own rows. The line is a placeholder the window draws as its own row and never writes back; the other
/// fields are `prefs::EnhancedControls`' own.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct EnhancedControlsPage {
    haptic_requirements: String,
    haptic_feedback: bool,
    zoom_with_trackpad_pinch: bool,
    rotate_view_with_trackpad: bool,
    touch_gestures: bool,
    scrubby_slider_acceleration: bool,
}

impl Default for EnhancedControlsPage {
    fn default() -> Self {
        Self::of(&prefs::EnhancedControls::default())
    }
}

impl EnhancedControlsPage {
    fn of(settings: &prefs::EnhancedControls) -> Self {
        // Every field by name, so a new setting can't be left off the page unnoticed.
        let prefs::EnhancedControls { scrubby_slider_acceleration, touch_gestures, zoom_with_trackpad_pinch, rotate_view_with_trackpad, haptic_feedback } =
            settings.clone();
        Self {
            haptic_requirements: String::new(),
            haptic_feedback,
            zoom_with_trackpad_pinch,
            rotate_view_with_trackpad,
            touch_gestures,
            scrubby_slider_acceleration,
        }
    }
}

pub(super) const RESET_WARNING_DIALOGS_ROW: &str = "general.resetWarningDialogs";
/// Workspace › Restore Default Workspaces, a button outside the settings struct.
pub(super) const RESTORE_DEFAULT_WORKSPACES_ROW: &str = "workspace.restoreDefaultWorkspaces";
/// Performance › Optimize Cache Levels and Tile Size for: (#25958), a row of buttons outside the settings struct, so
/// nothing is saved for it.
pub(super) const OPTIMIZE_CACHE: &str = "performance.optimizeCache";
/// Performance › Graphics Processor Settings (#25956), a box over `renderingMode`, `gpuBackend` and `gpuAdapter`.
pub(super) const GRAPHICS_PROCESSOR: &str = "performance.graphicsProcessor";
/// Performance › the line under Cache Tile Size (#25956); no setting behind it.
pub(super) const CACHE_LEVELS_NOTE: &str = "performance.cacheLevelsNote";
/// Preferences › Performance: the hover tip of each row the window draws from its rule (#25968). The rows PhotoCraft
/// draws itself carry theirs in `custom_rows.rs`.
const PERFORMANCE_HELP: [(&str, &str); 6] = [
    ("cacheTileSize", "The size of the tiles the GPU canvas draws the image in: larger tiles suit large images, smaller ones small images with many layers."),
    (
        "lowResolutionPreviews",
        "Live previews of large documents draw from a smaller copy while you adjust: faster, but blocky when zoomed in. Applies at once.",
    ),
    (
        "lowLatencyDrawing",
        "Shows each frame without waiting for the display, so strokes follow the pen sooner but the canvas may tear. Applies at next launch.",
    ),
    ("gpuMemoryMb", "How much graphics memory the canvas may keep for layers and effects, in MB; 0 picks an amount for you. Applies at once."),
    ("effectCacheMb", "How much memory layer effects may keep so they redraw faster, in MB. Applies at once."),
    ("linuxDisplayServer", "Which display server the window opens on: X11 runs it through XWayland on a Wayland session. Applies at next launch."),
];
pub(super) const EXPORT_LOCATION: &str = "export.quickExportLocation";
pub(super) const RECENT_FONTS: &str = "type.recentFonts";
/// The one Tooltips switch, on the Notifications page (#17388).
pub(super) const NOTIFICATIONS_TOOLTIPS: &str = "notifications.showTooltips";
/// The page's line about the alerts the app always shows; no setting behind it.
pub(super) const NOTIFICATIONS_SYSTEM_ALERTS: &str = "notifications.systemAlerts";
/// The page's intro line; no setting behind it.
pub(super) const NOTIFICATIONS_INTRO: &str = "notifications.intro";
/// Enable quiet mode (#17390).
pub(super) const QUIET_MODE: &str = "notifications.quietMode";
/// Rich Tooltips (#17389), drawn indented under [`QUIET_MODE`], which turns it off.
pub(super) const RICH_TOOLTIPS: &str = "notifications.richTooltips";
/// The Haptic Response box's requirement line (#25897); no setting behind it.
pub(super) const HAPTIC_REQUIREMENTS: &str = "enhancedControls.hapticRequirements";
pub(super) const SAVE_IN_BACKGROUND: &str = "fileHandling.saveInBackground";
pub(super) const AUTOSAVE: &str = "fileHandling.autosave";
pub(super) const AUTOSAVE_MINUTES: &str = "fileHandling.autosaveMinutes";
/// Tools › Enable Gestures (#18997), which edits [`TOUCH_GESTURES`].
pub(super) const ENABLE_GESTURES: &str = "tools.enableGestures";
/// The setting Enable Gestures shows.
pub(super) const TOUCH_GESTURES: &str = "enhancedControls.touchGestures";
/// Tools › Use WinTab (#18997), a check box over [`TABLET_INPUT`]; Windows only.
pub(super) const USE_WIN_TAB: &str = "tools.useWinTab";
/// The setting Use WinTab shows.
pub(super) const TABLET_INPUT: &str = "tools.tabletInput";
/// Tools › Show Transformation Values (#18999), the dropdown below the Options box.
pub(super) const TRANSFORMATION_VALUES: &str = "tools.showTransformationValues";

#[path = "raw_opening_defaults.rs"]
pub(super) mod raw_opening_defaults;
#[path = "raw_workflow_presets.rs"]
pub(super) mod raw_workflow_presets;

impl PrefPages {
    /// The Interface page's settings.
    pub(super) fn interface(&self) -> &prefs::Interface {
        &self.interface
    }

    /// The pages of `prefs`.
    pub(super) fn of(prefs: &prefs::Preferences) -> Self {
        PrefPages {
            general: GeneralPage { settings: prefs.general.clone(), ..Default::default() },
            interface: prefs.interface.clone(),
            workspace: WorkspacePage { settings: prefs.workspace.clone(), ..Default::default() },
            notifications: NotificationsPage {
                show_tooltips: prefs.tooltips_on(),
                quiet_mode: prefs.notifications.quiet_mode,
                rich_tooltips: prefs.notifications.rich_tooltips,
                ..Default::default()
            },
            tools: ToolsPage::of(&prefs.enhanced_controls, &prefs.general, &prefs.tools),
            history_log: prefs.history_log.clone(),
            file_handling: FileHandlingPage::of(&prefs.file_handling),
            export: prefs.export.clone(),
            performance: prefs.performance.clone(),
            scratch_disks: prefs.scratch_disks.clone(),
            cursors: prefs.cursors.clone(),
            transparency_and_gamut: prefs.transparency_and_gamut.clone(),
            units_and_rulers: prefs.units_and_rulers.clone(),
            guides_grid_and_slices: prefs.guides_grid_and_slices.clone(),
            plug_ins: prefs.plug_ins.clone(),
            type_: prefs.type_.clone(),
            enhanced_controls: EnhancedControlsPage::of(&prefs.enhanced_controls),
            raw_defaults: prefs.raw_defaults.clone(),
            integrations: prefs.integrations.clone(),
        }
    }

    /// The window's applied edits as engine calls: the `values` map of `prefs.set` (dotted key to value), and the
    /// paths of keys with no value, which `prefs.reset` takes one by one.
    pub(super) fn edits_to_values<V: Serialize>(edits: Vec<(String, Option<V>)>) -> (Value, Vec<String>) {
        let mut values = Map::new();
        let mut resets = Vec::new();
        for (key, value) in edits {
            // The General and Workspace buttons, the two Notifications lines and the haptic requirement line live only in the window's draft; the engine has no
            // setting behind them, so they must not reach `prefs.set` / `prefs.reset` (#17388).
            if matches!(
                key.as_str(),
                RESET_WARNING_DIALOGS_ROW | RESTORE_DEFAULT_WORKSPACES_ROW | NOTIFICATIONS_INTRO | NOTIFICATIONS_SYSTEM_ALERTS | HAPTIC_REQUIREMENTS
            ) {
                continue;
            }
            // Tools › Enable Gestures edits the Enhanced Controls setting it shows, and Use WinTab the tablet input
            // (#18997).
            let key = if key == ENABLE_GESTURES { TOUCH_GESTURES.to_string() } else { key };
            // Tools › the zoom rows edit the General settings they show (#25918).
            let key = TOOLS_ZOOM_ROWS.iter().find(|(shown, _, _)| *shown == key).map_or(key, |(_, stored, _)| stored.to_string());
            // File Handling › File Extension edits the check box it stands in for (#25903).
            if key == FILE_EXTENSION {
                match value.and_then(|value| serde_json::to_value(&value).ok()) {
                    Some(choice) => {
                        values.insert(LOWERCASE_EXTENSION.into(), Value::Bool(choice != Value::String("upper".into())));
                    }
                    None => resets.push(LOWERCASE_EXTENSION.to_string()),
                }
                continue;
            }
            if key == USE_WIN_TAB {
                match value.and_then(|value| serde_json::to_value(&value).ok()) {
                    Some(on) => {
                        let input = if on.as_bool() == Some(true) { prefs::TabletInput::WinTab } else { prefs::TabletInput::WindowsInk };
                        values.insert(TABLET_INPUT.to_string(), Value::from(input.name()));
                    }
                    None => resets.push(TABLET_INPUT.to_string()),
                }
                continue;
            }
            match value {
                Some(value) => {
                    if let Ok(json) = serde_json::to_value(&value) {
                        values.insert(key, json);
                    }
                }
                None => resets.push(key),
            }
        }
        // Choosing the behaviour here is an answer to the first-use question about it.
        if values.contains_key("tools.doubleClickLayerMaskLaunchesSelectAndMask") {
            values.insert("tools.layerMaskDoubleClickAnswered".into(), Value::Bool(true));
        }
        (Value::Object(values), resets)
    }
}

/// A missing optional script font must not prevent opening Preferences. Keep that locale selectable
/// by its code; native names are used when egui's active font stack can draw them.
fn language_label(ctx: &egui::Context, native: &str, code: &str) -> String {
    // Automation can open Preferences before egui's first pass, when fonts_mut() panics.
    let can_draw = native.is_ascii() || (ctx.cumulative_pass_nr() > 0 && ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(12.0), native)));
    if can_draw { native.to_string() } else { code.to_string() }
}

/// The labelled entries of a choice setting, in the order the dropdown lists them. Color Picker lists the system's
/// picker first and our own second, as the reference application does (#25920); the stored ids and the default stay.
fn labelled_choices<'a>(path: &str, options: &[&'a str]) -> Vec<(&'a str, String)> {
    let mut labelled: Vec<(&str, String)> = options.iter().map(|id| (*id, choice_label(id))).collect();
    if path == "general.colorPicker" {
        labelled.sort_by_key(|(id, _)| *id != "system");
    }
    if path == "general.imageInterpolation" {
        for (id, label) in &mut labelled {
            if let Some(hinted) = interpolation_label(id) {
                *label = hinted.into();
            }
        }
    }
    labelled
}

/// General › Image Interpolation's entries with the reference application's hints (#25919). Kept apart from
/// [`choice_label`], whose ids other settings share (RAW Defaults has a `bilinear` too).
fn interpolation_label(id: &str) -> Option<&'static str> {
    Some(match id {
        "nearestNeighbor" => "Nearest Neighbor (preserve hard edges)",
        "bilinear" => "Bilinear",
        "bicubic" => "Bicubic (best for smooth gradients)",
        "bicubicSmoother" => "Bicubic Smoother (best for enlargement)",
        "bicubicSharper" => "Bicubic Sharper (best for reduction)",
        "bicubicAutomatic" => "Bicubic Automatic",
        _ => return None,
    })
}

/// Where and when setting `path` applies: hidden until implemented, Linux only, shown on Windows only (the system
/// Color Picker, #21967), and read at launch.
fn availability(rules: &mut BTreeMap<String, SettingRule>, path: &str) {
    if prefs::HIDDEN_UNTIL_IMPLEMENTED.contains(&path) {
        tweak(rules, path, |r| r.hidden());
    }
    if prefs::LINUX_ONLY.contains(&path) {
        tweak(rules, path, |r| r.linux_only());
    }
    if !cfg!(target_os = "windows") && prefs::WINDOWS_ONLY.contains(&path) {
        tweak(rules, path, |r| r.hidden());
    }
    if read_at_launch(path) {
        tweak(rules, path, |r| r.restart());
    }
}

/// The search label of the General page's reset buttons: the web build has no Reset Preferences On Quit.
fn reset_row_label() -> &'static str {
    if cfg!(target_arch = "wasm32") { "Reset All Warning Dialogs" } else { "Reset Preferences On Quit / Reset All Warning Dialogs" }
}

fn schema_rules(ctx: &egui::Context) -> BTreeMap<String, SettingRule> {
    let defaults = prefs::Preferences::default().to_json();
    let mut rules: BTreeMap<String, SettingRule> = BTreeMap::new();
    for (section, _) in SECTIONS {
        let Some(table) = defaults.get(section).and_then(Value::as_object) else { continue };
        for (key, default) in table {
            let path = format!("{section}.{key}");
            if let Some(label) = label_override(key) {
                tweak(&mut rules, &path, |r| r.label(label));
            }
            if section == "interface" {
                tweak(&mut rules, &path, |r| r.group(interface_group(key)));
            }
            if path == "interface.language" {
                let mut pairs: Vec<(String, String)> = vec![("auto".into(), "Auto".into())];
                pairs.extend(crate::i18n::Lang::for_picker().into_iter().map(|l| (l.code().to_string(), language_label(ctx, l.name(), l.code()))));
                let refs: Vec<(&str, &str)> = pairs.iter().map(|(id, label)| (id.as_str(), label.as_str())).collect();
                tweak(&mut rules, &path, |r| r.choices(&refs));
            } else if let Some(options) = prefs::choices(&path) {
                let labelled = labelled_choices(&path, options);
                let refs: Vec<(&str, &str)> = labelled.iter().map(|(id, label)| (*id, label.as_str())).collect();
                tweak(&mut rules, &path, |r| r.choices(&refs));
            } else if let Some((lo, hi)) = prefs::range(&path) {
                if default.is_i64() || default.is_u64() {
                    tweak(&mut rules, &path, |r| r.int(lo as i64..=hi as i64));
                } else if default.is_f64() {
                    tweak(&mut rules, &path, |r| r.float(lo..=hi, 3));
                }
            } else if default.is_string() && prefs::is_color(&path) {
                tweak(&mut rules, &path, |r| r.color());
            }
            availability(&mut rules, &path);
        }
    }

    rules
}

/// The rules of every setting from the engine's schema: choices, ranges, colours, hidden settings, the ones read
/// at launch, and the labels and groups the window shows.
pub(super) fn rules(ctx: &egui::Context) -> Vec<SettingRule> {
    let mut rules = schema_rules(ctx);
    // Guides, Grid and Slices, in the order of `prefs::GuidesGridAndSlices`'s fields. Each colour row draws its named
    // colours, its style select and its swatch; the artboard controls share two rows, with the inactive row gated by
    // the checkbox in between. Every row of the page is in a named group, Guides first, so the guide and artboard rows
    // stay at the top of the page (#19807).
    use super::custom_rows::artboard_guides as guides;
    tweak(&mut rules, guides::GUIDE_COLOR, |r| r.label("Canvas").group("Guides").custom_rows());
    tweak(&mut rules, guides::SHOW_INACTIVE, |r| r.group("Guides").custom_rows());
    tweak(&mut rules, guides::SMART_GUIDE_COLOR, |r| r.label("Smart Guides").group("Guides").custom_rows());
    tweak(&mut rules, guides::GRID_COLOR, |r| r.label("Color").group("Grid").custom_rows());
    tweak(&mut rules, "guidesGridAndSlices.gridlineEvery", |r| r.label("Gridline Every").group("Grid"));
    tweak(&mut rules, "guidesGridAndSlices.gridUnit", |r| r.group("Grid"));
    tweak(&mut rules, "guidesGridAndSlices.subdivisions", |r| r.label("Subdivisions").group("Grid"));
    tweak(&mut rules, guides::SLICE_COLOR, |r| r.label("Line Color").group("Slices").custom_rows());
    tweak(&mut rules, "guidesGridAndSlices.showSliceNumbers", |r| r.label("Show Slice Numbers").group("Slices"));
    for key in [guides::GUIDE_STYLE, guides::ACTIVE_COLOR, guides::INACTIVE_COLOR, guides::ACTIVE_STYLE, guides::INACTIVE_STYLE, guides::GRID_STYLE] {
        tweak(&mut rules, key, |r| r.hidden());
    }
    // Path and Controls (#18995): the colour lists with their separators, the width combo and the preview are drawn
    // by `path_control_color_rows`; the width is drawn in the colour's row.
    use super::custom_rows::path_control_color_rows as path_rows;
    tweak(&mut rules, path_rows::PATH_COLOR, |r| r.group("Path").custom_rows());
    tweak(&mut rules, path_rows::PATH_WIDTH, |r| r.hidden());
    tweak(&mut rules, path_rows::CONTROL_COLOR, |r| r.group("Controls").custom_rows());

    // Drawn elsewhere or not at all: the theme and size keys follow the Appearance row, View › Rulers sets showRulers,
    // and the recent files' open times show on Home.
    // The canvas colour of Standard Screen Mode draws the whole Color / Border grid, a row per screen mode and one for
    // artboards (#25948); Select Custom Color… in a colour list sets that row's custom colour (#25946). The label is
    // what the search reads, as one run of text, so it holds both settings' names whole.
    tweak(&mut rules, super::custom_rows::CANVAS_COLOR, |r| {
        r.label("Canvas Color, Canvas Border: Standard Screen Mode, Full Screen with Menus, Full Screen, Artboards").custom_rows()
    });
    for path in [
        "interface.theme",
        "interface.canvasCustomColor",
        "interface.fullScreenWithMenusCanvasColor",
        "interface.fullScreenWithMenusCanvasCustomColor",
        "interface.fullScreenCanvasColor",
        "interface.fullScreenCanvasCustomColor",
        "interface.artboardsCanvasColor",
        "interface.artboardsCanvasCustomColor",
        "interface.canvasBorder",
        "interface.fullScreenWithMenusCanvasBorder",
        "interface.fullScreenCanvasBorder",
        "interface.artboardsCanvasBorder",
        "interface.lightTheme",
        "interface.darkTheme",
        "interface.favoriteThemes",
        "interface.density",
        "unitsAndRulers.showRulers",
        "rawDefaults.ignoreXmpSidecars",
        // The Content Credentials (Beta): Document Settings group (#16838) is drawn by a later part of the issue; until
        // then prefs.set and Reset Section reach it.
        "historyLog.contentCredentials",
        // #17388: Tooltips is one row on the Notifications page; these two settings stay in the file for
        // the shell's readers and for files written before the move.
        "interface.showTooltips",
        "tools.showTooltips",
        "fileHandling.recentOpened",
    ] {
        tweak(&mut rules, path, |r| r.hidden());
    }
    // The web build has no Agents page (`custom_rows::AGENTS_PAGE`): it shows the settings PhotoCraft had before the
    // ArtCraft Launcher's switch.
    if cfg!(target_arch = "wasm32") {
        for key in ["connectAgents", "readRoot", "writeRoot", "whenAppClosed"] {
            tweak(&mut rules, &format!("integrations.{key}"), |r| r.hidden());
        }
    }
    // The browser presents frames itself: Low-Latency Drawing does nothing there.
    if cfg!(target_arch = "wasm32") {
        tweak(&mut rules, "performance.lowLatencyDrawing", |r| r.hidden());
    }
    // eframe sends the press of a browser touch before its touch event, so the canvas cannot tell it from the mouse's.
    if cfg!(target_arch = "wasm32") {
        tweak(&mut rules, "tools.disableTouchDrawing", |r| r.hidden());
    }
    tweak(&mut rules, "performance.multithreadedCompositing", |r| {
        r.label("Multithreaded compositing")
            .help("Combines the layers on several processor cores at once, which is usually faster. Switch it off if images look wrong. Applies at once.")
    });
    // The web build composites on one thread anyway.
    if cfg!(target_arch = "wasm32") {
        tweak(&mut rules, "performance.multithreadedCompositing", |r| r.hidden());
    }
    tweak(&mut rules, "performance.foregroundCompositeCaching", |r| {
        r.label("Foreground Composite Caching").help("Cache layers above the active layer, for potentially improved compositing performance.")
    });
    tweak(&mut rules, "tools.eraseWithBrushTipOnStylusEraser", |r| {
        r.label("Use Paintbrush Tip to Erase While Using a Stylus Eraser")
            .help("With a pen tablet, use the active paintbrush tip when erasing with the stylus eraser end.")
    });
    tools_page(&mut rules);
    file_handling_page(&mut rules);
    // Preferences › Type (#17392): the reference application's labels in its order (the field order of
    // `prefs::TypePrefs`) inside Type Options, each with its hover text; PhotoCraft's own font menu rows after them,
    // and the display-only text engine note last.
    for (key, label, text) in TYPE_OPTIONS {
        tweak(&mut rules, &format!("type.{key}"), |r| r.label(label).help(text).group(TYPE_OPTIONS_GROUP));
    }
    // The field draws its own hover text: a rule's help would be a line under a row the app draws.
    tweak(&mut rules, RECENT_FONTS, |r| r.label("Number of Recent Fonts to Display").group(TYPE_OPTIONS_GROUP));
    for key in ["type.fontPreview", "type.favoriteFonts"] {
        tweak(&mut rules, key, |r| r.group("Font Menu"));
    }
    // PhotoCraft's own spelling row (#8204), after the font menu rows.
    tweak(&mut rules, "type.checkSpellingAsYouType", |r| {
        r.label("Check Spelling as You Type").help("Underlines misspelled words while you edit a type layer, without changing the image").group("Spelling")
    });
    plugins_page(&mut rules);
    workspace_page(&mut rules);
    enhanced_controls_page(&mut rules);
    tweak(&mut rules, TYPE_ENGINE_NOTE, |r| r.label("Text Engine").group("Text Engine").custom_rows());
    page_tooltips(&mut rules);

    // Preferences › History Log (#25940): one group the app draws whole, titled by the History Log check box, with the
    // destination radios, Choose… and the path, and Edit Log Items inside it.
    use super::custom_rows::{HISTORY_LOG_DESTINATION, HISTORY_LOG_DETAIL, HISTORY_LOG_ENABLED, HISTORY_LOG_FILE};
    tweak(&mut rules, HISTORY_LOG_ENABLED, |r| r.label("History Log").custom_rows());
    for key in [HISTORY_LOG_DESTINATION, HISTORY_LOG_FILE, HISTORY_LOG_DETAIL] {
        tweak(&mut rules, key, |r| r.hidden());
    }
    // Rows the app draws itself (`PrefsCustom`).
    tweak(&mut rules, "scratchDisks.disks", |r| r.group("Scratch Disks").custom_rows());
    tweak(&mut rules, "scratchDisks.sizeLimitMb", |r| r.group("Scratch Disks"));
    for path in ["tools.pressureCurve", "fileHandling.recentFiles", "type.favoriteFonts"] {
        tweak(&mut rules, path, |r| r.custom());
    }
    transparency_gamut_page(&mut rules);
    // RAW Defaults › Resolution handles typed commas and range alerts (#18027) and draws its unit
    // selector alongside the number.
    tweak(&mut rules, "rawDefaults.resolution", |r| r.custom());
    tweak(&mut rules, "rawDefaults.resolutionUnit", |r| r.hidden());
    tweak(&mut rules, RECENT_FONTS, |r| r.custom());
    // History States and Cache Levels alert on a value typed past their range (#25960).
    for path in [super::custom_rows::HISTORY_STATES, super::custom_rows::CACHE_LEVELS] {
        tweak(&mut rules, path, |r| r.custom());
    }
    // Autosave needs background saving, and the interval needs autosave (#25906): the rows draw their disabled state.
    tweak(&mut rules, SAVE_IN_BACKGROUND, |r| r.custom_rows());
    tweak(&mut rules, AUTOSAVE, |r| r.custom_rows());
    tweak(&mut rules, AUTOSAVE_MINUTES, |r| r.custom());
    for path in ["guidesGridAndSlices.gridlineEvery", "guidesGridAndSlices.subdivisions"] {
        tweak(&mut rules, path, |r| r.custom());
    }
    units_rulers_page(&mut rules);
    tweak(&mut rules, "guidesGridAndSlices.gridUnit", |r| r.custom_rows());
    // Hover layer bounds (#18994): all three rows draw themselves - Line Color is a colour dropdown
    // with Custom… and a swatch, Panel Color the same dropdown without them, and width an editable
    // combo whose alerts name the measured limits.
    for key in ["guidesGridAndSlices.hoverLineColor", "guidesGridAndSlices.hoverLineWidth", "guidesGridAndSlices.hoverPanelColor"] {
        tweak(&mut rules, key, |r| r.group("Hover layer bounds").custom());
    }
    // The sharpening checkbox uses the saved medium's None value as off. Its two selects stay visible when off.
    tweak(&mut rules, "rawDefaults.colorSpace", |r| r.custom_rows());
    // Intent and Simulate Paper & Ink are greyed unless Color space is a CMYK one (#17772).
    tweak(&mut rules, super::custom_rows::RAW_INTENT, |r| r.custom_rows());
    tweak(&mut rules, super::custom_rows::RAW_SIMULATE_PAPER_INK, |r| r.custom_rows());
    tweak(&mut rules, "rawDefaults.sharpenFor", |r| r.custom_rows());
    tweak(&mut rules, "rawDefaults.sharpenAmount", |r| r.label("Amount").custom_rows());
    // Rows that draw their own label or heading, so the window adds none: the Appearance page (Appearance Mode, the
    // themes).
    tweak(&mut rules, "interface.appearanceMode", |r| r.custom_rows());
    tweak(&mut rules, "rawDefaults.writeXmpSidecars", |r| r.custom_rows());
    // RAW Defaults › Preset draws its select and the New Workflow Preset prompt; the saved presets have no row of their
    // own, and are the user's library rather than a setting, so a reset keeps them.
    tweak(&mut rules, raw_workflow_presets::WORKFLOW_PRESET, |r| r.custom_rows());
    tweak(&mut rules, raw_workflow_presets::WORKFLOW_PRESETS, |r| r.hidden().keep_on_reset());
    tweak(&mut rules, raw_opening_defaults::GLOBAL, |r| r.group("Develop Defaults").custom_rows());
    tweak(&mut rules, "rawDefaults.applyAutoTone", |r| r.help("Use Auto when a raw has no saved adjustments or selected develop preset."));
    for key in [raw_opening_defaults::OVERRIDE, raw_opening_defaults::CAMERAS] {
        tweak(&mut rules, key, |r| r.hidden());
    }
    tweak(&mut rules, raw_opening_defaults::PRESETS, |r| r.hidden().keep_on_reset());
    // The favourite fonts are the user's library, not a Type setting.
    tweak(&mut rules, "type.favoriteFonts", |r| r.keep_on_reset());
    // #17388: the two older Tooltips keys belong to the Notifications page's one switch, so Reset Section on
    // Interface or Tools must not carry them back to on (their write would turn Tooltips on again).
    for path in ["interface.showTooltips", "tools.showTooltips"] {
        tweak(&mut rules, path, |r| r.keep_on_reset());
    }

    tweak(&mut rules, "export.useLegacyExportAs", |r| {
        r.group("Options").label("Use legacy “Export As”").help("Use compact export controls. Quick Export settings and files are unchanged.")
    });

    // JPEG, PNG and WebP have independent settings; unrelated format controls stay out of view.
    tweak(&mut rules, "export.pngSmallerFile", |r| r.shown_when("export.quickExportFormat", "png"));
    tweak(&mut rules, "export.jpegQuality", |r| r.shown_when("export.quickExportFormat", "jpg"));
    tweak(&mut rules, "export.pngTransparency", |r| r.shown_when("export.quickExportFormat", "png"));
    tweak(&mut rules, "export.webpLossless", |r| r.shown_when("export.quickExportFormat", "webp"));
    tweak(&mut rules, "export.webpQuality", |r| r.shown_when("export.quickExportFormat", "webp").shown_when("export.webpLossless", "false"));
    tweak(&mut rules, "export.convertToSrgb", |r| r.shown_unless("export.quickExportFormat", "exr"));
    tweak(&mut rules, "export.metadata", |r| r.shown_unless("export.quickExportFormat", "exr"));
    // Export › titled groups in the reference order (#13783); the location is two radio buttons and the remembered
    // last folder is not a control. Settings added later come after the groups.
    for (key, group) in [
        ("quickExportFormat", "Quick Export Format"),
        ("pngSmallerFile", "Quick Export Format"),
        ("jpegQuality", "Quick Export Format"),
        ("pngTransparency", "Quick Export Format"),
        ("webpLossless", "Quick Export Format"),
        ("webpQuality", "Quick Export Format"),
        ("quickExportLocation", "Quick Export Location"),
        ("metadata", "Quick Export Metadata"),
        ("convertToSrgb", "Quick Export Color Space"),
    ] {
        tweak(&mut rules, &format!("export.{key}"), |r| r.group(group));
    }
    tweak(&mut rules, EXPORT_LOCATION, |r| r.custom_rows());
    tweak(&mut rules, "export.lastFolder", |r| r.hidden());
    // The pause that bundles arrow-key nudges means nothing with Bundle Arrow-Key Nudges off.
    tweak(&mut rules, "tools.nudgeBundlePauseMs", |r| r.shown_when("tools.bundleNudges", "true"));
    tweak(&mut rules, "tools.layerMaskDoubleClickAnswered", |r| r.hidden());

    tweak(&mut rules, super::custom_rows::SPRING_TIMING, |r| r.label("Timing Sensitivity").custom_rows().shown_when("tools.springLoadedToolShortcuts", "true"));

    tweak(&mut rules, RESET_WARNING_DIALOGS_ROW, |r| r.label(reset_row_label()).custom_rows());
    tweak(&mut rules, RESTORE_DEFAULT_WORKSPACES_ROW, |r| r.label("Restore Default Workspaces").custom_rows());
    performance_page(&mut rules);
    general_page(&mut rules);
    // Preferences › Notifications (#17388): the page's one switch, and the two lines that stand beside it.
    // The intro and the System alerts row have no setting behind them, so the window draws their label and
    // description and no control.
    tweak(&mut rules, NOTIFICATIONS_INTRO, |r| r.label("Set your notification preferences.").group("Notifications").custom_rows());
    tweak(&mut rules, NOTIFICATIONS_SYSTEM_ALERTS, |r| {
        r.label("System alerts (always active)")
            .help("Error messages, legal consent requests and other messages the app needs.")
            .group("Notifications")
            .custom()
    });
    tweak(&mut rules, NOTIFICATIONS_TOOLTIPS, |r| r.label("Tooltips").help("Text-only tool labels on hover.").group("Notifications"));
    // Enable quiet mode and, indented under it, Rich Tooltips (#17389, #17390): the window draws both, so Rich
    // Tooltips can read off and greyed while quiet mode is on. Their labels stay the rows' search text.
    tweak(&mut rules, QUIET_MODE, |r| r.label("Enable quiet mode").group("Notifications").custom_rows());
    tweak(&mut rules, RICH_TOOLTIPS, |r| r.label("Rich Tooltips").group("Notifications").custom_rows());
    rules.into_values().collect()
}

/// Preferences › Tools' rows (#18997, #18999): labels, groups, columns and the Use WinTab stand-in.
fn general_page(rules: &mut BTreeMap<String, SettingRule>) {
    // Preferences › General (#25918): the dropdowns, then the reference application's Options box in two columns,
    // then the Reset All Warning Dialogs button and Automatically Check for Updates below it. The three zoom settings
    // show on Tools instead.
    tweak(rules, "general.hudColorPicker", |r| r.label("HUD Color Picker"));
    tweak(rules, "general.imageInterpolation", |r| r.label("Image Interpolation"));
    for (key, label) in GENERAL_OPTIONS_LEFT {
        tweak(rules, &format!("general.{key}"), |r| r.label(label).group(GENERAL_OPTIONS_GROUP));
    }
    for (key, label) in GENERAL_OPTIONS_RIGHT {
        tweak(rules, &format!("general.{key}"), |r| r.label(label).group(GENERAL_OPTIONS_GROUP).second_column());
    }
    tweak(rules, "general.autoUpdateOpenDocuments", |r| {
        r.help("An open document whose file another program changed is read again by itself. One with unsaved changes asks first.")
    });
    // The web build has no files to watch (#25927).
    if cfg!(target_arch = "wasm32") {
        tweak(rules, "general.autoUpdateOpenDocuments", |r| r.hidden());
    }
    tweak(rules, RESET_WARNING_DIALOGS_ROW, |r| r.untitled_group("below options"));
    tweak(rules, "general.automaticallyCheckUpdates", |r| r.untitled_group("below options"));
    for (shown, stored, label) in TOOLS_ZOOM_ROWS {
        // The stored keys are hidden here, so Reset Section on General must not carry them back to their defaults
        // unseen (and leave the Tools stand-ins showing the old values until Apply); Reset Section on Tools resets
        // them through the stand-in rows.
        tweak(rules, stored, |r| r.hidden().keep_on_reset());
        tweak(rules, shown, |r| r.label(label).group(TOOLS_OPTIONS_GROUP).second_column());
    }
    // Every dropdown of the page has the reference application's measured width (#26366).
    for (path, rule) in rules.iter_mut() {
        if path.starts_with("general.") && matches!(rule.kind, Some(RuleKind::Choice(_))) {
            rule.choice_width = Some(LeastWidth::Points(250));
        }
    }
}

/// Preferences › Plugins: Enable Generator in its own group, the plug-in folder rows in a group after it (#25976).
fn plugins_page(rules: &mut BTreeMap<String, SettingRule>) {
    tweak(rules, "plugIns.generatorEnabled", |r| r.help("Enable Generator Plug-Ins.").group(PLUGINS_GENERATOR_GROUP));
    for key in ["plugIns.useAdditionalPluginsFolder", "plugIns.additionalPluginsFolder"] {
        tweak(rules, key, |r| r.group(PLUGINS_FOLDERS_GROUP));
    }
}

/// Preferences › Workspace (#26014): the panel, tab and menu alignment settings in Options, the narrow options bar in More Options, as in
/// the reference application, and PhotoCraft's own Remember workspace changes untitled below both. Groups show in the
/// order of their first row, so `prefs::Workspace` lists its fields in this order. Each renamed row keeps its old label
/// as a search word: Search matches one run of text, and "Auto collapse icon panels" is not inside the new label.
fn workspace_page(rules: &mut BTreeMap<String, SettingRule>) {
    for (key, old_label, group) in [
        ("autoCollapseIconPanels", "Auto collapse icon panels", "Options"),
        ("autoShowHiddenPanels", "Auto show hidden panels", "Options"),
        ("openDocumentsAsTabs", "Open documents as tabs", "Options"),
        ("enableFloatingDocumentWindowDocking", "Enable floating document window docking", "Options"),
        ("largeTabs", "Large tabs", "Options"),
        ("enableNarrowOptionsBar", "Enable narrow options bar", "More Options"),
    ] {
        tweak(rules, &format!("workspace.{key}"), |r| r.group(group).search_words([Word::plain(old_label)]));
    }
    // Last in Options (#26021): `prefs::Workspace` has it right after Large Tabs.
    tweak(rules, "workspace.alignUiToOsSettings", |r| r.group("Options"));
    tweak(rules, "workspace.rememberWorkspaceChanges", |r| r.untitled_group("below more options"));
}

/// Preferences › Enhanced Controls (#25897): the Haptic Response box with its requirement line and check box, then
/// PhotoCraft's own rows below it. The line's row carries the box's title as its label, which the window doesn't draw,
/// so the search offers Haptic Response.
fn enhanced_controls_page(rules: &mut BTreeMap<String, SettingRule>) {
    const HAPTIC_GROUP: &str = "Haptic Response";
    tweak(rules, HAPTIC_REQUIREMENTS, |r| r.label(HAPTIC_GROUP).group(HAPTIC_GROUP).custom_rows());
    tweak(rules, "enhancedControls.hapticFeedback", |r| {
        r.label("Enable Haptic Feedback").help("Enable haptic feedback for supported pointer devices").group(HAPTIC_GROUP)
    });
    for key in ["zoomWithTrackpadPinch", "rotateViewWithTrackpad"] {
        tweak(rules, &format!("enhancedControls.{key}"), |r| r.untitled_group("below haptic response"));
    }
}

/// Preferences › Transparency & Gamut (#25985): the grid rows in one group, the gamut warning rows in another. The two
/// stored custom colours share the Grid Colors row with the live sample.
fn transparency_gamut_page(rules: &mut BTreeMap<String, SettingRule>) {
    use super::custom_rows::{GAMUT_COLOR, GAMUT_OPACITY, GRID_COLORS, GRID_CUSTOM_DARK, GRID_CUSTOM_LIGHT};
    tweak(rules, "transparencyAndGamut.gridSize", |r| r.label("Grid Size:").group("Transparency Settings"));
    tweak(rules, GRID_COLORS, |r| r.label("Grid Colors:").group("Transparency Settings").custom());
    for path in [GRID_CUSTOM_LIGHT, GRID_CUSTOM_DARK] {
        tweak(rules, path, |r| r.hidden());
    }
    tweak(rules, GAMUT_COLOR, |r| r.label("Color:").group("Gamut Warning").custom());
    tweak(rules, GAMUT_OPACITY, |r| r.label("Opacity:").group("Gamut Warning").custom());
}

/// Preferences › Units & Rulers (#26003): the reference application's four groups and labels, which
/// `dialogs::PageColumns` sets in two columns. The rows the app draws carry their hover text in `custom_rows.rs`.
fn units_rulers_page(rules: &mut BTreeMap<String, SettingRule>) {
    use super::custom_rows::{
        COLUMN_WIDTH, COLUMN_WIDTH_UNIT, GUTTER, GUTTER_UNIT, POINT_SIZE, PRINT_RESOLUTION, PRINT_RESOLUTION_UNIT, SCREEN_RESOLUTION, SCREEN_RESOLUTION_UNIT,
    };
    const RESOLUTIONS: &str = "New Document Preset Resolutions";
    tweak(rules, "unitsAndRulers.rulers", |r| r.label("Rulers:").group("Units"));
    tweak(rules, "unitsAndRulers.typeUnits", |r| r.label("Type:").help("Units to use for type").group("Units"));
    tweak(rules, COLUMN_WIDTH, |r| r.label("Width:").group("Column Size").custom());
    tweak(rules, GUTTER, |r| r.label("Gutter:").group("Column Size").custom());
    // Each number's row draws its unit beside it (#26005, #26007).
    for unit in [COLUMN_WIDTH_UNIT, GUTTER_UNIT, PRINT_RESOLUTION_UNIT, SCREEN_RESOLUTION_UNIT] {
        tweak(rules, unit, |r| r.hidden());
    }
    tweak(rules, PRINT_RESOLUTION, |r| r.label("Print Resolution:").group(RESOLUTIONS).custom());
    tweak(rules, SCREEN_RESOLUTION, |r| r.label("Screen Resolution:").group(RESOLUTIONS).custom());
    tweak(rules, POINT_SIZE, |r| r.label("Point/Pica Size").group("Point/Pica Size").custom_rows());
}

fn tools_page(rules: &mut BTreeMap<String, SettingRule>) {
    // Preferences › Tools (#18997): the reference application's Options box with its labels, the rows in the field
    // order of `prefs::Tools` down the left column, and General's Zoom with Scroll Wheel, Animated Zoom and Zoom Resizes
    // Windows (#25918) above Zoom Clicked Point to Center in the right one. Show Transformation Values stands below
    // the box, and PhotoCraft's own rows follow in a group of their own.
    for (key, label) in TOOLS_OPTIONS {
        tweak(rules, &format!("tools.{key}"), |r| r.label(label).group(TOOLS_OPTIONS_GROUP));
    }
    tweak(rules, "tools.zoomClickedPointToCenter", |r| r.second_column());
    tweak(rules, TRANSFORMATION_VALUES, |r| r.label("Show Transformation Values").choices(&TRANSFORMATION_CHOICES).untitled_group("transformation values"));
    for key in TOOLS_OWN {
        tweak(rules, &format!("tools.{key}"), |r| r.group(TOOLS_OWN_GROUP));
    }
    // Enable Gestures on Tools is the one place of the touch gestures setting.
    tweak(rules, TOUCH_GESTURES, |r| r.hidden());
    // WinTab is a Windows-only opt-in, read when the app starts. Its check box stands in for the stored choice.
    tweak(rules, TABLET_INPUT, |r| r.hidden());
    if cfg!(target_os = "windows") {
        tweak(rules, USE_WIN_TAB, |r| r.restart());
    } else {
        tweak(rules, USE_WIN_TAB, |r| r.hidden());
    }
}

/// Preferences › File Handling's rows (#25903): the reference application's two boxes with its labels and dropdowns,
/// the Recent File List row below them, and PhotoCraft's own rows in a group of their own.
fn file_handling_page(rules: &mut BTreeMap<String, SettingRule>) {
    const SAVING: &str = "File Saving Options";
    const COMPATIBILITY: &str = "File Compatibility";
    let row = |rules: &mut BTreeMap<String, SettingRule>, key: &str, change: &dyn Fn(SettingRule) -> SettingRule| {
        tweak(rules, &format!("fileHandling.{key}"), change);
    };
    row(rules, "imagePreviews", &|r| {
        r.label("Image Previews").choices(&[("never", "Never Save"), ("always", "Always Save"), ("ask", "Ask When Saving")]).group(SAVING)
    });
    tweak(rules, FILE_EXTENSION, |r| r.label("File Extension").choices(&[("lower", "Use Lower Case"), ("upper", "Use Upper Case")]).group(SAVING));
    tweak(rules, LOWERCASE_EXTENSION, |r| r.hidden());
    row(rules, "saveInBackground", &|r| r.label("Save in Background").group(SAVING));
    row(rules, "autosave", &|r| r.label("Automatically Save Recovery Information Every").group(SAVING));
    row(rules, "autosaveMinutes", &|r| r.label("Recovery Interval").group(SAVING));
    row(rules, "doNotAppendCopy", &|r| r.group(SAVING));
    row(rules, "ignoreExifProfileTag", &|r| r.label("Ignore EXIF Profile Tag").group(COMPATIBILITY));
    row(rules, "ignoreRotationMetadata", &|r| r.label("Ignore Rotation Metadata").group(COMPATIBILITY));
    row(rules, "askBeforeSavingLayeredTiff", &|r| r.label("Ask Before Saving Layered TIFF Files").group(COMPATIBILITY));
    row(rules, "disablePsdCompression", &|r| r.group(COMPATIBILITY));
    row(rules, "maximizePsdCompatibility", &|r| {
        r.label("Maximize PSD and PSB File Compatibility").choices(&[("never", "Never"), ("always", "Always"), ("ask", "Ask")]).group(COMPATIBILITY)
    });
    row(rules, "recentFileCount", &|r| r.label("Recent File List Contains").untitled_group("recent file list").custom());
    for key in [
        "recoverOnLaunch",
        "pdfDpi",
        "pdfFirstPage",
        "pdfLastPage",
        "exrAcesCg",
        "pcraftFullComposite",
        "rasterizeSvgGroupsDeeperThan",
        "recentFiles",
        "lutFolder",
        "scriptsFolder",
    ] {
        row(rules, key, &|r| r.group(FILE_HANDLING_OWN_GROUP));
    }
}

/// The group of PhotoCraft's own File Handling rows, under the reference rows (#25903).
const FILE_HANDLING_OWN_GROUP: &str = "More Options";

/// The group of the Tools page's reference rows (#18997).
const TOOLS_OPTIONS_GROUP: &str = "Options";

/// The group of PhotoCraft's own Tools rows, under the reference rows (#18997).
const TOOLS_OWN_GROUP: &str = "More Options";

/// The Tools page's Options box (#18997): key and the reference application's label, in the field order the rows show
/// in. Enable Gestures is the page's own placeholder of `enhancedControls.touchGestures`.
const TOOLS_OPTIONS: [(&str, &str); 16] = [
    ("enableGestures", "Enable Gestures"),
    ("useShiftKeyForToolSwitch", "Use Shift Key for Tool Switch"),
    ("overscroll", "Overscroll"),
    ("enableFlickPanning", "Enable Flick Panning"),
    ("doubleClickLayerMaskLaunchesSelectAndMask", "Double Click Layer Mask Launches Select and Mask Workspace"),
    ("varyRoundBrushHardnessOnHud", "Vary Round Brush Hardness based on HUD vertical movement"),
    ("disableBrushOpacityOnHud", "Disable brush opacity based on HUD vertical movement"),
    ("arrowKeysRotateBrushTip", "Arrow Keys Rotate Brush Tip"),
    ("eraseWithBrushTipOnStylusEraser", "Use Paintbrush Tip to Erase While Using a Stylus Eraser"),
    ("useWinTab", "Use WinTab"),
    ("snapVectorToolsAndTransformsToPixelGrid", "Snap Vector Tools and Transforms to Pixel Grid"),
    ("showReferencePoint", "Show Reference Point when using Transform"),
    ("showToolGroupsOnHoverInToolbar", "Show Tool Groups on Hover in the Toolbar"),
    ("springLoadedToolShortcuts", "Spring-loaded Tool Shortcuts"),
    ("springLoadedTimingMs", "Timing Sensitivity"),
    ("zoomClickedPointToCenter", "Zoom Clicked Point to Center"),
];

/// Preferences › Performance (#25956): the Memory Usage and Graphics Processor Settings boxes side by side, the History &
/// Cache box with the Optimize buttons at its left and the fields at its right, then the other rows without a box.
fn performance_page(rules: &mut BTreeMap<String, SettingRule>) {
    // Each of the two boxes is one row the app draws whole. Its label is what the search reads, so it names every
    // setting and button in the box, and those settings have no row of their own.
    const TOP: &str = "memory and graphics";
    const HISTORY: &str = "History & Cache";
    const OTHERS: &str = "more performance settings";
    tweak(rules, "performance.memoryUsageMb", |r| r.label("Memory Usage: Let PhotoCraft Use, Available RAM and Ideal Range").untitled_group(TOP).custom_rows());
    let graphics = if cfg!(target_arch = "wasm32") {
        "Graphics Processor Settings: Use Graphics Processor"
    } else if prefs::is_hidden("performance.gpuAdapter") {
        "Graphics Processor Settings: Use Graphics Processor, Advanced Settings and GPU Backend"
    } else {
        "Graphics Processor Settings: Use Graphics Processor, Advanced Settings, GPU Backend and GPU Adapter"
    };
    tweak(rules, GRAPHICS_PROCESSOR, |r| r.label(graphics).untitled_group(TOP).second_column().custom_rows());
    for key in ["memoryUsagePercent", "useGpu", "renderingMode", "gpuBackend", "gpuAdapter"] {
        tweak(rules, &format!("performance.{key}"), |r| r.hidden());
    }
    tweak(rules, OPTIMIZE_CACHE, |r| r.label("Optimize Cache Levels and Tile Size for:").group(HISTORY).custom_rows());
    for (key, label) in [("historyStates", "History States:"), ("cacheLevels", "Cache Levels:"), ("cacheTileSize", "Cache Tile Size:")] {
        tweak(rules, &format!("performance.{key}"), |r| r.label(label).group(HISTORY).second_column());
    }
    // No label: the line is not a setting, so the search's suggestions leave it out.
    tweak(rules, CACHE_LEVELS_NOTE, |r| r.label("").group(HISTORY).second_column().custom_rows());
    for (key, label) in
        [("lowResolutionPreviews", "Low Resolution Previews"), ("effectCacheMb", "Effect Cache (MB)"), ("linuxDisplayServer", "Linux Display Server")]
    {
        tweak(rules, &format!("performance.{key}"), |r| r.label(label));
    }
    for key in [
        "lowResolutionPreviews",
        "lowLatencyDrawing",
        "linuxDisplayServer",
        "gpuMemoryMb",
        "effectCacheMb",
        "multithreadedCompositing",
        "foregroundCompositeCaching",
    ] {
        tweak(rules, &format!("performance.{key}"), |r| r.untitled_group(OTHERS));
    }
    // Each row the window draws from its rule gets its [`PERFORMANCE_HELP`] tip.
    for (key, text) in PERFORMANCE_HELP {
        tweak(rules, &format!("performance.{key}"), |r| r.help(text));
    }
}

/// PhotoCraft's own Tools rows (#18997), in the group under the reference rows.
const TOOLS_OWN: [&str; 9] = [
    "showTooltips",
    "showHighlightOnRollover",
    "layerMaskDoubleClickAnswered",
    "rightClickWithPaintingTools",
    "useTabletPressure",
    "disableTouchDrawing",
    "pressureCurve",
    "bundleNudges",
    "nudgeBundlePauseMs",
];

/// Show Transformation Values' menu (#18999): Never, a separator (the empty id), then the four corners.
const TRANSFORMATION_CHOICES: [(&str, &str); 6] =
    [("never", "Never"), ("", ""), ("topLeft", "Top Left"), ("topRight", "Top Right"), ("bottomLeft", "Bottom Left"), ("bottomRight", "Bottom Right")];

/// The English hover text of the Tools rows the window draws, by key.
const TOOLS_HELP: [(&str, &str); 23] = [
    ("enableGestures", "Lets touch gestures on a touch screen or trackpad pan and zoom the document."),
    (
        "useWinTab",
        "Reads the pen through the tablet driver's WinTab instead of Windows Ink; turn off Windows Ink in the tablet's utility first. Takes effect after PhotoCraft restarts.",
    ),
    ("showTooltips", "Shows a short explanation when the pointer rests on a control."),
    ("useShiftKeyForToolSwitch", "Pressing a tool's shortcut again moves to the next tool of its group only while Shift is held."),
    ("zoomClickedPointToCenter", "A click with the Zoom tool also moves the clicked point to the middle of the view."),
    ("zoomWithScrollWheel", "Turning the scroll wheel zooms the document instead of scrolling it."),
    ("animatedZoom", "Zooming with the wheel eases to the new magnification instead of jumping to it."),
    ("zoomResizesWindows", "Zooming in or out with the keyboard shortcuts also resizes the document's window to fit."),
    ("enableFlickPanning", "A quick throw with the Hand tool keeps the document gliding after you let go."),
    ("varyRoundBrushHardnessOnHud", "Dragging up or down while resizing a round brush on the canvas changes its hardness; off, it changes opacity."),
    ("disableBrushOpacityOnHud", "Dragging up or down while resizing a brush on the canvas leaves its opacity as it is."),
    ("snapVectorToolsAndTransformsToPixelGrid", "Points placed by vector tools and transforms land on whole pixels."),
    (
        "showTransformationValues",
        "Whether, and at which corner of the pointer, the size, angle or offset of a drag shows while you draw, move, resize or turn.",
    ),
    ("showReferencePoint", "Shows the point a transform turns and scales around."),
    ("showToolGroupsOnHoverInToolbar", "Opens a toolbar button's group of tools as soon as the pointer is over it."),
    ("showHighlightOnRollover", "With the Move tool's Auto-Select on, outlines the layer a click would pick."),
    ("overscroll", "Lets the document scroll past the edges of the window."),
    ("doubleClickLayerMaskLaunchesSelectAndMask", "Double-clicking a layer mask thumbnail opens Select and Mask; off, it opens the mask's Properties."),
    ("rightClickWithPaintingTools", "Whether a right-click on the canvas opens the brush picker or erases with the Brush and Eraser."),
    ("useTabletPressure", "A pen's pressure, tilt and rotation shape the stroke; off, a pen paints like a mouse."),
    ("disableTouchDrawing", "Fingers no longer use tools on the canvas; the pen and the mouse still do. Two fingers still zoom, pan or rotate the view."),
    ("bundleNudges", "Arrow-key nudges made in quick succession become one History step."),
    ("nudgeBundlePauseMs", "The longest pause between two nudges that still joins them into one History step."),
];

/// English hover text of the General rows the window draws, which the search's results panel shows under their labels
/// (#25898).
const GENERAL_HELP: [(&str, &str); 11] = [
    ("colorPicker", "Which color picker opens when you click a color: the system's or PhotoCraft's own."),
    ("imageInterpolation", "How Image Size and transforms work out new pixels, unless you choose another way there."),
    ("autoShowHomeScreen", "Shows the Home screen whenever no document is open."),
    ("skipTransformWhenPlacing", "Places a file at once, without the transform box to size and turn it first."),
    ("useLegacyFreeTransform", "Dragging a corner handle scales freely, and Shift keeps the proportions; off, it is the other way round."),
    ("beepWhenDone", "Plays a sound when a long operation ends."),
    ("exportClipboard", "Copied pixels can be pasted into other apps too."),
    ("resizeImageDuringPlace", "Fits a placed image that is larger than the document to the document's size."),
    ("alwaysCreateSmartObjectsWhenPlacing", "Placed files become Smart Objects; off, they become pixel layers."),
    ("createNewLayerWhenBrushing", "Painting on a Smart Object or type layer goes into a new layer above it; off, PhotoCraft asks to rasterize it."),
    ("automaticallyCheckUpdates", "Looks for a newer release once each time PhotoCraft starts."),
];

/// English hover text of the Workspace rows the window draws.
const WORKSPACE_HELP: [(&str, &str); 8] = [
    ("autoCollapseIconPanels", "Closes expanded icon panels when you click outside them."),
    ("autoShowHiddenPanels", "Reveals hidden panels when the pointer reaches their edge of the workspace."),
    ("openDocumentsAsTabs", "Opens documents in tabs instead of separate floating windows."),
    (
        "enableFloatingDocumentWindowDocking",
        "A floating document window dropped on the document tabs becomes a tab; hold Ctrl (Cmd on Mac) while dragging for the opposite.",
    ),
    ("largeTabs", "Increases the size of document tabs."),
    ("alignUiToOsSettings", "Opens the menus of the menu bar toward the left when Windows is set to right-handed menus."),
    ("enableNarrowOptionsBar", "Uses compact options bar controls to leave more room in the workspace."),
    ("rememberWorkspaceChanges", "Saves changes to the workspace layout so they can be restored at the next launch."),
];

/// A rule's help is the control's translated hover text and accessible description. Rows the app
/// draws itself (such as Pressure Curve) put their tips on their own controls.
fn page_tooltips(rules: &mut BTreeMap<String, SettingRule>) {
    for (section, rows) in [
        ("general", GENERAL_HELP.as_slice()),
        ("tools", TOOLS_HELP.as_slice()),
        ("workspace", WORKSPACE_HELP.as_slice()),
        ("interface", INTERFACE_HELP.as_slice()),
    ] {
        for (key, text) in rows {
            tweak(rules, &format!("{section}.{key}"), |r| r.help(*text));
        }
    }
}

/// The English hover text of the Interface rows the window draws, by key (#25954).
const INTERFACE_HELP: [(&str, &str); 16] = [
    ("highlightColor", "The colour of the selected rows in lists and panels; Blue changes only the Pro (Medium Gray) theme."),
    ("language", "The language of menus, panels and dialogs; Auto follows the system."),
    ("uiFontSize", "The size of the text in menus, panels and dialogs."),
    ("uiScale", "Makes the whole interface larger or smaller."),
    ("showCanvasDots", "Draws a faint dot pattern on the area around the document; off, it is one flat colour."),
    ("showHomeRecentFiles", "Lists recently opened files on the Home screen; File › Open Recent keeps them either way."),
    ("showChannelsInColor", "Shows each colour channel in its own colour in the Channels panel instead of in grey."),
    ("dynamicColorSliders", "Colour sliders preview the colours each position would give."),
    ("showMenuColors", "Shows the colours given to menu items with Edit › Menus."),
    ("simplifiedLayerMenus", "Shortens the Layers panel's menus for a pixel layer; off, they list every entry."),
    ("clipThumbnailsToLayerBounds", "Layer thumbnails frame the layer's own pixels instead of the whole canvas."),
    ("showBoundingBoxWhenDraggingLayer", "While dragging a layer with the Move tool, shows only its outline until you let go."),
    ("systemTitleBar", "Uses the system's title bar and window buttons instead of PhotoCraft's own."),
    ("showFileNameInTitle", "Shows the active document's file name in the window title."),
    ("notificationAutoHide", "Notices in the corner of the window close by themselves unless the pointer rests on them."),
    ("notificationDurationSeconds", "How long a notice stays on screen before it closes by itself."),
];

/// The group of the Type page's reference rows (#17392).
const TYPE_OPTIONS_GROUP: &str = "Type Options";

/// The Type page's note about the text engine: a display-only row outside the settings struct, so nothing is saved
/// for it.
pub(super) const TYPE_ENGINE_NOTE: &str = "type.textEngineNote";

/// The Type page's check boxes (#17392): key, the reference application's label, and our own hover text.
const TYPE_OPTIONS: [(&str, &str, &str); 8] = [
    ("smartQuotes", "Use Smart Quotes", "Typed straight quotation marks become curly opening and closing marks."),
    ("missingGlyphProtection", "Enable Missing Glyph Protection", "Characters the chosen font has no shape for are drawn with a font that has them."),
    ("showFontNamesInEnglish", "Show Font Names in English", "Fonts made for other scripts are listed by their English name instead of their own."),
    ("useEscToCommit", "Use ESC key to commit text", "On, Esc keeps the text you typed; off, Esc throws the changes away."),
    ("setDefaultFontSizeAutomatically", "Set default font size automatically", "New type starts at a size that suits the document's resolution and the zoom."),
    ("enableGlyphAlternates", "Enable Type layer glyph alternates", "Selecting one character of a type layer offers its other forms in a flyout."),
    ("fillNewTypeLayersWithPlaceholder", "Fill new type layers with placeholder text", "A new type layer starts with sample words you can type over."),
    (
        "autoListDetection",
        "Automatic detection of Bulleted and Numbered lists while typing",
        "Typing 1., a), * or - and a space at the start of a paragraph turns it into a numbered, lettered or bulleted list item.",
    ),
];

/// The Interface group of `key`: Appearance (the mode, its themes and the canvas), Presentation (language, font size,
/// scale) and Options for the rest, as in Photoshop. Groups show in the order of their first row, so
/// `prefs::Interface` lists its fields in this order.
fn interface_group(key: &str) -> &'static str {
    match key {
        "appearanceMode"
        | "darkTheme"
        | "lightTheme"
        | "favoriteThemes"
        | "density"
        | "highlightColor"
        | "canvasColor"
        | "canvasCustomColor"
        | "fullScreenWithMenusCanvasColor"
        | "fullScreenWithMenusCanvasCustomColor"
        | "fullScreenCanvasColor"
        | "fullScreenCanvasCustomColor"
        | "artboardsCanvasColor"
        | "artboardsCanvasCustomColor"
        | "canvasBorder"
        | "fullScreenWithMenusCanvasBorder"
        | "fullScreenCanvasBorder"
        | "artboardsCanvasBorder" => "Appearance",
        "language" | "uiFontSize" | "uiScale" => "Presentation",
        _ => "Options",
    }
}

/// Preferences › Plugins: the group of Enable Generator.
const PLUGINS_GENERATOR_GROUP: &str = "Generator";
/// Preferences › Plugins: the group of the two plug-in folder rows, after the Generator group.
const PLUGINS_FOLDERS_GROUP: &str = "Additional Plug-ins";

/// Changes the rule of `key`, starting one when it has none.
fn tweak(rules: &mut BTreeMap<String, SettingRule>, key: &str, change: impl FnOnce(SettingRule) -> SettingRule) {
    let rule = rules.remove(key).unwrap_or_else(|| SettingRule::new(key));
    rules.insert(key.to_string(), change(rule));
}

/// The English label of the keys that have their own wording; the rest the window spells out from the key.
fn label_override(key: &str) -> Option<&'static str> {
    Some(match key {
        "appearanceMode" => "Appearance Mode",
        // Workspace, as the reference application labels its checkboxes (#26014).
        "autoCollapseIconPanels" => "Auto-Collapse Iconic Panels",
        "autoShowHiddenPanels" => "Auto-Show Hidden Panels",
        "openDocumentsAsTabs" => "Open Documents as Tabs",
        "enableFloatingDocumentWindowDocking" => "Enable Floating Document Window Docking",
        "largeTabs" => "Large Tabs",
        "enableNarrowOptionsBar" => "Enable Narrow Options Bar",
        "highlightColor" => "Highlight Color",
        // Interface › Presentation, as the reference application labels the three rows (#25953). The search still
        // finds them by "Language", "font size" and "scale" (the label's words and the key).
        "language" => "UI Language",
        "uiFontSize" => "UI Font Size",
        "uiScale" => "UI Scaling",
        "arrowKeysRotateBrushTip" => "Arrow Keys Rotate Brush Tip",
        "exrAcesCg" => "Open color-less EXR as ACEScg",
        "darkTheme" => "Dark Theme",
        "lightTheme" => "Light Theme",
        "automaticallyCheckUpdates" => "Automatically Check for Updates",
        "disablePsdCompression" => "Disable Compression of PSD and PSB Files",
        "createNewLayerWhenBrushing" => "Create new layer when brushing",
        // Export › Quick Export Color Space, as the reference application writes it (#13783).
        "convertToSrgb" => "Convert to sRGB",
        // Export › PNG's option, as the reference application labels it (#13785).
        "pngSmallerFile" => "Smaller File (8-bit)",
        // These controls appear only for WebP, so they reuse the translated labels.
        "webpLossless" => "Lossless",
        "webpQuality" => "Quality",
        // Shown only for PNG, under the format (#13784).
        "pngTransparency" => "Transparency",
        "notificationAutoHide" => "Auto Hide Notifications",
        "notificationDurationSeconds" => "Notification Duration (seconds)",
        "disableBrushOpacityOnHud" => "Disable brush opacity based on HUD vertical movement",
        // Interface › Options, the name the Menus tab's hint points to (#25065).
        "showMenuColors" => "Show Menu Colors",
        // Workspace, as the reference application writes it (#26021).
        "alignUiToOsSettings" => "Align UI according to OS settings",
        "simplifiedLayerMenus" => "Show Simplified Right Click And Flyout Menus",
        "bundleNudges" => "Bundle Arrow-Key Nudges",
        "springLoadedToolShortcuts" => "Spring-loaded Tool Shortcuts",
        "nudgeBundlePauseMs" => "Nudge Bundle Pause (ms)",
        "showReferencePoint" => "Show Reference Point when using Transform",
        "showToolGroupsOnHoverInToolbar" => "Show Tool Groups on Hover in the Toolbar",
        "doNotAppendCopy" => "Do not append \"copy\" to filename when saving a copy",
        "pcraftFullComposite" => "Save Full-Size Composite in .pcraft Files",
        "generatorEnabled" => "Enable Generator",
        "lowLatencyDrawing" => "Low-Latency Drawing (vsync off, applies at next launch)",
        "sizeLimitMb" => "Scratch Size Limit (MB, 0 = No Limit)",
        "gpuMemoryMb" => "GPU Memory (MB, 0 = Automatic)",
        "openInCameraRaw" => "Open in RAW Develop",
        "openAsSmartObject" => "Open as Smart Object",
        "writeXmpSidecars" => "Sidecars",
        "simulatePaperInk" => "Simulate Paper & Ink",
        "workflowPreset" => "Preset",
        // Guides, Grid & Slices › Hover layer bounds, the reference's three row labels.
        "hoverLineColor" => "Line Color",
        "hoverLineWidth" => "width",
        "hoverPanelColor" => "Panel Color",
        "pathOptionsColor" => "Path Options",
        "controlColor" => "Control Color",
        _ => return None,
    })
}

/// The English label of a stored choice value (`windowsInk` -> "Windows Ink (default)").
pub(super) fn choice_label(v: &str) -> String {
    match v {
        "windowsInk" => "Windows Ink (default)".into(),
        // General › Color Picker (#25920): the system's picker under the system's name on Windows (elsewhere not
        // measured, so it keeps "System"), and our own picker under ours.
        "system" if cfg!(target_os = "windows") => "Windows".into(),
        "adobe" => "PhotoCraft".into(),
        // General › HUD Color Picker (#25923).
        "hueStripSmall" => "Hue Strip (Small)".into(),
        "hueStripMedium" => "Hue Strip (Medium)".into(),
        "hueStripLarge" => "Hue Strip (Large)".into(),
        "hueWheelSmall" => "Hue Wheel (Small)".into(),
        "hueWheel" => "Hue Wheel".into(),
        "hueWheelMedium" => "Hue Wheel (Medium)".into(),
        "hueWheelLarge" => "Hue Wheel (Large)".into(),
        "winTab" => "WinTab".into(),
        "exr" => "EXR".into(),
        // Edit Log Items entry, in title case (#25939).
        "sessionsOnly" => "Sessions Only".into(),
        // Export › Quick Export Format, as the reference application lists them (#13783).
        "png" => "PNG".into(),
        "jpg" => "JPG".into(),
        "gif" => "GIF".into(),
        "webp" => "WebP".into(),
        // Export › Quick Export Metadata's choice, as the reference application names it (#13788).
        "copyright" => "Copyright and Contact Info".into(),
        "cm" => "Centimeters".into(),
        "mm" => "Millimeters".into(),
        "dashedLines" => "Dashed Lines".into(),
        "75" | "80" | "85" | "90" | "95" | "100" | "105" | "110" | "115" | "120" | "125" | "150" | "175" | "200" | "250" | "300" => format!("{v}%"),
        "8" => "8 Bits/Channel".into(),
        "16" => "16 Bits/Channel".into(),
        "postScript" => "PostScript (72 points/inch)".into(),
        "traditional" => "Traditional (72.27 points/inch)".into(),
        "vulkan" => "Vulkan".into(),
        "dx12" => "DirectX 12".into(),
        "metal" => "Metal".into(),
        "gl" => "OpenGL".into(),
        "ahd" => "AHD (adaptive homogeneity)".into(),
        "mhc" => "Malvar–He–Cutler".into(),
        "cpu" => "CPU (no GPU acceleration)".into(),
        // The print dialog's name for this space, so one catalog key covers both.
        "adobeRgb" => "Adobe RGB (1998) compatible".into(),
        "displayP3" => "Display P3".into(),
        "proPhoto" => "ProPhoto RGB".into(),
        "srgb" => "sRGB IEC61966-2.1".into(),
        "glossy" => "Glossy Paper".into(),
        "matte" => "Matte Paper".into(),
        // Performance › Cache Tile Size, as the reference application lists it (#25958).
        "128K" | "132K" | "1024K" | "1028K" => v.into(),
        v => spelled(v),
    }
}

/// A camelCase id as words (`convertToSrgb` -> "Convert to srgb"), with the acronyms capitalised.
fn spelled(id: &str) -> String {
    let mut s = String::new();
    for (i, ch) in id.chars().enumerate() {
        if i == 0 {
            s.extend(ch.to_uppercase());
        } else if ch.is_uppercase() {
            s.push(' ');
            s.extend(ch.to_lowercase());
        } else {
            s.push(ch);
        }
    }
    s.replace("Psd", "PSD")
        .replace("Gpu", "GPU")
        .replace("Ui ", "UI ")
        .replace("Mb", "(MB)")
        .replace("Exif", "EXIF")
        .replace("Hud", "HUD")
        .replace("Lut ", "LUT ")
}

/// Settings read only when the app starts, which say "Applies at next launch." under their row.
pub(super) fn read_at_launch(path: &str) -> bool {
    match path {
        // Only Windows and Linux draw their own title bar.
        "interface.systemTitleBar" => cfg!(all(not(target_arch = "wasm32"), not(target_os = "macos"))),
        // The WinTab context is opened once, when the window starts.
        "tools.tabletInput" => cfg!(target_os = "windows"),
        // The GPU canvas sizes its tiles once, when it starts.
        "performance.cacheTileSize" => true,
        _ => false,
    }
}

#[cfg(test)]
mod language_label_tests {
    use super::{language_label, rules};

    #[test]
    fn preferences_language_choices_are_safe_before_the_first_pass() {
        let ctx = egui::Context::default();
        assert_eq!(ctx.cumulative_pass_nr(), 0);
        assert_eq!(language_label(&ctx, "தமிழ்", "ta"), "ta");
        assert_eq!(language_label(&ctx, "English", "en"), "English");
        assert!(!rules(&ctx).is_empty());
    }
}

#[cfg(test)]
#[path = "general_page_tests.rs"]
mod general_page_tests;

#[cfg(test)]
#[path = "../color_picker_choice_tests.rs"]
mod color_picker_choice_tests;
#[cfg(test)]
#[path = "../image_interpolation_labels_tests.rs"]
mod image_interpolation_labels_tests;
#[cfg(test)]
#[path = "../raw_defaults_labels_tests.rs"]
mod raw_defaults_labels_tests;

#[cfg(test)]
#[path = "file_handling_layout_tests.rs"]
mod file_handling_layout_tests;
#[cfg(test)]
#[path = "tools_page_layout_tests.rs"]
mod tools_page_layout_tests;

#[cfg(test)]
#[path = "enhanced_controls_haptic_tests.rs"]
mod enhanced_controls_haptic_tests;

#[cfg(test)]
#[path = "plugins_page_groups_tests.rs"]
mod plugins_page_groups_tests;

#[cfg(test)]
#[path = "../raw_workflow_presets_tests.rs"]
mod raw_workflow_presets_tests;

#[cfg(test)]
#[path = "performance_tooltips_tests.rs"]
mod performance_tooltips_tests;

#[cfg(test)]
#[path = "gamut_opacity_field_tests.rs"]
mod gamut_opacity_field_tests;

#[cfg(test)]
#[path = "transparency_grid_colors_menu_tests.rs"]
mod transparency_grid_colors_menu_tests;

#[cfg(test)]
#[path = "performance_cache_presets_tests.rs"]
mod performance_cache_presets_tests;

#[cfg(test)]
#[path = "interface_tooltips_tests.rs"]
mod interface_tooltips_tests;

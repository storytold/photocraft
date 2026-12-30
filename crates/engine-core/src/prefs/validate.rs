use super::shortcuts::normalize_shortcut;
use super::{
    AppearanceMode, Ask, BrushTipOutlineWeight, CacheTileSize, CanvasBorder, CanvasColor, CheckerColors, CheckerSize, ColorPicker, ColumnUnit, ControlColor,
    CredentialsDocuments, ExportLocation, ExportMetadata, FontPreview, GpuBackend, GuideLineStyle, HighlightColor, HudColorPicker, Interpolation, LineStyle,
    LinuxDisplayServer, LogDestination, LogDetail, OtherCursor, PaintingCursor, PathOptionsColor, PlaybackPerformance, PointSize, PresetResolutionUnit,
    PressureCurve, QuickExportFormat, RawColorSpace, RawDemosaic, RawDepth, RawIntent, RawResolutionUnit, RawSharpen, RawSharpenAmount, RenderingMode,
    RightClickPaint, TabletInput, TextEngine, TransformationValues, TypeUnit, UiDensity, UiFontSize, UiScale, Unit, UnitsAndRulers, Value, WhenAppClosed,
};

/// Preferences dialog sections in Photoshop's order: (id, title).
pub const SECTIONS: [(&str, &str); 19] = [
    ("general", "General"),
    ("integrations", "AI Integrations"),
    ("interface", "Interface"),
    ("workspace", "Workspace"),
    ("notifications", "Notifications"),
    ("tools", "Tools"),
    ("historyLog", "History & Content Credentials"),
    ("fileHandling", "File Handling"),
    ("export", "Export"),
    ("performance", "Performance"),
    ("scratchDisks", "Scratch Disks"),
    ("cursors", "Cursors"),
    ("transparencyAndGamut", "Transparency & Gamut"),
    ("unitsAndRulers", "Units & Rulers"),
    ("guidesGridAndSlices", "Guides, Grid & Slices"),
    ("plugIns", "Plugins"),
    ("type", "Type"),
    ("enhancedControls", "Enhanced Controls"),
    ("rawDefaults", "RAW Defaults"),
];

/// Preferences that nothing reads yet, so Edit › Preferences doesn't show them: a control that
/// does nothing is worse than a missing one (https://github.com/storytold/photocraft/issues/204).
/// They still load, save and round-trip through `prefs.get` / `prefs.set` unchanged.
///
/// When you implement one, remove it here; the `prefs_usage` test fails while a listed
/// preference is read anywhere outside the prefs model (`prefs.rs` except its `impl Session`
/// blocks), and while an unlisted one is read nowhere.
pub const HIDDEN_UNTIL_IMPLEMENTED: &[&str] = &[
    "performance.legacyCompositing",
    "plugIns.showExtensionPanels",
    "plugIns.allowScriptsToConnect",
    "type.textEngine",
    "enhancedControls.scrubbySliderAcceleration",
    // Nothing shows new-features content or tours yet (#17390); quiet mode keeps their saved values.
    "notifications.whatsNew",
    "notifications.featureOnboarding",
];

/// Is the preference at `path` (`"section.key"`) hidden from the Preferences dialog?
pub fn is_hidden(path: &str) -> bool {
    HIDDEN_UNTIL_IMPLEMENTED.contains(&path)
        || (!cfg!(target_os = "linux") && LINUX_ONLY.contains(&path))
        || (!cfg!(target_os = "macos") && MAC_ONLY.contains(&path))
        || (!cfg!(target_os = "windows") && WINDOWS_ONLY.contains(&path))
}

/// Preferences that only do something on macOS; the dialog doesn't show them elsewhere.
pub const MAC_ONLY: &[&str] = &["interface.cmdHHidesApp"];

/// Preferences that only do something on Linux; the dialog doesn't show them elsewhere. They
/// still load, save and round-trip on every platform.
pub const LINUX_ONLY: &[&str] = &["performance.linuxDisplayServer", "performance.gpuAdapter"];

/// Preferences that only do something on Windows; the dialog doesn't show them elsewhere. They still
/// load, save and round-trip on every platform. The system Color Picker is the Windows colour dialog:
/// macOS, Linux and the web build have none, so choosing it there would silently keep the app's own. The menu
/// alignment Align UI according to OS settings follows (#26021) is a Windows setting too.
pub const WINDOWS_ONLY: &[&str] = &["general.colorPicker", "workspace.alignUiToOsSettings"];

pub(super) const GRIDLINE_EVERY: &str = "guidesGridAndSlices.gridlineEvery";
pub(super) const GRID_UNIT: &str = "guidesGridAndSlices.gridUnit";

/// Hover layer bounds › width: the px range the reference's field takes.
pub const HOVER_WIDTH_RANGE: (f64, f64) = (0.5, 3.0);
pub(super) const HOVER_WIDTH: &str = "guidesGridAndSlices.hoverLineWidth";

/// Gridline Every bounds depend on the grid unit, independently of the ruler unit.
pub fn gridline_range(unit: Unit) -> (f64, f64) {
    match unit {
        Unit::Pixels | Unit::Points | Unit::Picas => (1.0, 1000.0),
        Unit::Inches => (0.0625, 1000.0),
        Unit::Centimeters => (0.1, 10_000.0),
        Unit::Millimeters => (10.0, 100_000.0),
        Unit::Percent => (1.0, 100.0),
    }
}

pub(super) fn check_gridline_range(grid: &super::GuidesGridAndSlices) -> std::result::Result<(), String> {
    let (lo, hi) = gridline_range(grid.grid_unit);
    let spacing = grid.gridline_every;
    if !(lo..=hi).contains(&spacing) {
        return Err(format!("`{GRIDLINE_EVERY}` must be within {lo}..{hi} for {} (got {spacing})", grid.grid_unit.name()));
    }
    Ok(())
}

/// Normalize Global Light to finite bounds matching `layer.layerStyle.globalLight`:
/// `angle` in `-180..=180` (wrapping 180 as 180) and `altitude` in `0..=90`, falling back
/// to defaults for non-finite numbers.
pub fn normalize_global_light(light: photocraft_doc::GlobalLight) -> photocraft_doc::GlobalLight {
    let def = photocraft_doc::GlobalLight::default();
    let angle = if !light.angle.is_finite() {
        def.angle
    } else if (-180.0..=180.0).contains(&light.angle) {
        light.angle
    } else {
        let raw = f64::from(light.angle);
        let mut wrapped = (raw + 180.0).rem_euclid(360.0) - 180.0;
        if wrapped == -180.0 && raw > 0.0 {
            wrapped = 180.0;
        }
        wrapped as f32
    };
    let altitude = if light.altitude.is_finite() { light.altitude.clamp(0.0, 90.0) } else { def.altitude };
    photocraft_doc::GlobalLight { angle, altitude }
}

/// The Preset row tells workflow presets apart by name, so a list may hold each name once (#17777).
pub(super) fn check_workflow_presets(presets: &[super::RawWorkflowPreset]) -> std::result::Result<(), String> {
    for (i, preset) in presets.iter().enumerate() {
        if presets[..i].iter().any(|p| p.name == preset.name) {
            return Err(format!("`rawDefaults.workflowPresets` names `{}` more than once; give each preset its own name", preset.name));
        }
    }
    Ok(())
}

/// Whether a graphics adapter called `name` is the one `performance.gpuAdapter` (`wanted`) asks
/// for: every whitespace-separated word of `wanted` appears in the name, ignoring case ("nvidia",
/// "arc a370m"). An empty `wanted` matches nothing. Startup and Preferences share this.
pub fn gpu_adapter_matches(name: &str, wanted: &str) -> bool {
    let name = name.to_lowercase();
    let mut words = wanted.split_whitespace().peekable();
    words.peek().is_some() && words.all(|w| name.contains(&w.to_lowercase()))
}

/// Choices of an enumerated preference (dotted path, e.g. `"cursors.painting"`).
pub fn choices(path: &str) -> Option<&'static [&'static str]> {
    Some(match path {
        "general.colorPicker" => ColorPicker::NAMES,
        "general.hudColorPicker" => HudColorPicker::NAMES,
        "general.imageInterpolation" => Interpolation::NAMES,
        "interface.appearanceMode" => AppearanceMode::NAMES,
        "interface.density" => UiDensity::NAMES,
        "interface.highlightColor" => HighlightColor::NAMES,
        "interface.canvasColor" | "interface.fullScreenWithMenusCanvasColor" | "interface.fullScreenCanvasColor" | "interface.artboardsCanvasColor" => {
            CanvasColor::NAMES
        }
        "interface.canvasBorder" | "interface.fullScreenWithMenusCanvasBorder" | "interface.fullScreenCanvasBorder" | "interface.artboardsCanvasBorder" => {
            CanvasBorder::NAMES
        }
        "interface.uiScale" => UiScale::NAMES,
        "interface.uiFontSize" => UiFontSize::NAMES,
        "performance.cacheTileSize" => CacheTileSize::NAMES,
        "historyLog.destination" => LogDestination::NAMES,
        "historyLog.detail" => LogDetail::NAMES,
        "historyLog.contentCredentials.document" => CredentialsDocuments::NAMES,
        "fileHandling.imagePreviews" | "fileHandling.maximizePsdCompatibility" => Ask::NAMES,
        "export.quickExportFormat" => QuickExportFormat::NAMES,
        "export.quickExportLocation" => ExportLocation::NAMES,
        "export.metadata" => ExportMetadata::NAMES,
        "cursors.painting" => PaintingCursor::NAMES,
        "cursors.brushTipOutline" => BrushTipOutlineWeight::NAMES,
        "cursors.other" => OtherCursor::NAMES,
        "tools.rightClickWithPaintingTools" => RightClickPaint::NAMES,
        "tools.tabletInput" => TabletInput::NAMES,
        "tools.showTransformationValues" => TransformationValues::NAMES,
        "transparencyAndGamut.gridSize" => CheckerSize::NAMES,
        "transparencyAndGamut.gridColors" => CheckerColors::NAMES,
        "unitsAndRulers.rulers" | "guidesGridAndSlices.gridUnit" => Unit::NAMES,
        "unitsAndRulers.typeUnits" => TypeUnit::NAMES,
        "unitsAndRulers.pointSize" => PointSize::NAMES,
        "unitsAndRulers.printResolutionUnit" | "unitsAndRulers.screenResolutionUnit" => PresetResolutionUnit::NAMES,
        "unitsAndRulers.columnWidthUnit" | "unitsAndRulers.gutterUnit" => ColumnUnit::NAMES,
        "guidesGridAndSlices.guideStyle" | "guidesGridAndSlices.artboardGuideStyle" | "guidesGridAndSlices.inactiveArtboardGuideStyle" => GuideLineStyle::NAMES,
        "guidesGridAndSlices.gridStyle" => LineStyle::NAMES,
        "guidesGridAndSlices.pathOptionsColor" => PathOptionsColor::listed(),
        "guidesGridAndSlices.controlColor" => ControlColor::NAMES,
        "type.textEngine" => TextEngine::NAMES,
        "type.fontPreview" => FontPreview::NAMES,
        "rawDefaults.colorSpace" => RawColorSpace::NAMES,
        "rawDefaults.bitDepth" => RawDepth::NAMES,
        "rawDefaults.intent" => RawIntent::NAMES,
        "rawDefaults.resolutionUnit" => RawResolutionUnit::NAMES,
        "rawDefaults.sharpenFor" => RawSharpen::NAMES,
        "rawDefaults.sharpenAmount" => RawSharpenAmount::NAMES,
        "rawDefaults.demosaic" => RawDemosaic::NAMES,
        "performance.gpuBackend" => GpuBackend::NAMES,
        "performance.linuxDisplayServer" => LinuxDisplayServer::NAMES,
        "performance.renderingMode" => RenderingMode::NAMES,
        "integrations.whenAppClosed" => WhenAppClosed::NAMES,
        "actions.performance" => PlaybackPerformance::NAMES,
        _ => return None,
    })
}

/// Valid range of a numeric preference.
pub fn range(path: &str) -> Option<(f64, f64)> {
    Some(match path {
        "actions.pauseSeconds" => (1.0, 60.0),
        "fileHandling.recentFileCount" => (0.0, 100.0),
        "tools.nudgeBundlePauseMs" => (100.0, 10_000.0),
        "tools.springLoadedTimingMs" => {
            let (lo, hi) = super::Tools::SPRING_LOADED_TIMING_MS.into_inner();
            (f64::from(lo), f64::from(hi))
        }
        "fileHandling.rasterizeSvgGroupsDeeperThan" => (0.0, photocraft_doc::MAX_GROUP_DEPTH as f64),
        "interface.notificationDurationSeconds" => (1.0, 120.0),
        "export.jpegQuality" | "export.webpQuality" => (1.0, 100.0),
        "performance.memoryUsageMb" => (256.0, 1_048_576.0),
        "performance.gpuMemoryMb" => (0.0, 1_048_576.0),
        "performance.memoryUsagePercent" => (1.0, 100.0),
        "performance.historyStates" => (1.0, 1000.0),
        "performance.cacheLevels" => (1.0, 8.0),
        "performance.effectCacheMb" => (f64::from(super::EFFECT_CACHE_MIN_MB), f64::from(super::effect_cache_max_mb(super::SMALL_ADDRESS_SPACE))),
        "transparencyAndGamut.gamutWarningOpacity" => (1.0, 100.0),
        "unitsAndRulers.columnWidth" => UnitsAndRulers::COLUMN_WIDTH_RANGE,
        "unitsAndRulers.gutter" => UnitsAndRulers::GUTTER_RANGE,
        "unitsAndRulers.printResolution" | "unitsAndRulers.screenResolution" => UnitsAndRulers::RESOLUTION_RANGE,
        "rawDefaults.resolution" => (f64::from(*super::RawDefaults::RESOLUTION.start()), f64::from(*super::RawDefaults::RESOLUTION.end())),
        "guidesGridAndSlices.subdivisions" => (1.0, 100.0),
        "guidesGridAndSlices.hoverLineWidth" => HOVER_WIDTH_RANGE,
        // The path tools' gear Thickness range (`PathOptionsSettings::THICKNESS_RANGE`, which this crate cannot reach);
        // the reference's own range is not measured.
        "guidesGridAndSlices.pathOptionsWidth" => (0.5, 8.0),
        "layerMaskOverlay.opacity" => (0.0, 100.0),
        "type.recentFonts" => (0.0, 100.0),
        "globalLight.angle" => (-180.0, 180.0),
        "globalLight.altitude" => (0.0, 90.0),
        "integrations.controlPort" => (0.0, 65535.0),
        _ => return None,
    })
}

/// Is this preference a `#rrggbb` colour?
pub fn is_color(path: &str) -> bool {
    if choices(path).is_some() || keyed(path).is_some() || path.starts_with("menus.") {
        return false;
    }
    if path == "layerMaskOverlay.color" {
        return true;
    }
    let leaf = path.rsplit('.').next().unwrap_or(path);
    matches!(
        leaf,
        "guideColor"
            | "artboardGuideColor"
            | "inactiveArtboardGuideColor"
            | "smartGuideColor"
            | "gridColor"
            | "sliceColor"
            | "hoverLineColor"
            | "hoverPanelColor"
            | "canvasCustomColor"
            | "fullScreenWithMenusCanvasCustomColor"
            | "fullScreenCanvasCustomColor"
            | "artboardsCanvasCustomColor"
            | "brushPreviewColor"
            | "brushLeashColor"
            | "gamutWarningColor"
            | "customLight"
            | "customDark"
    )
}

pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim();
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let b = |i: usize| s.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok());
    Some([b(0)?, b(2)?, b(4)?])
}

// ------------------------------------------------------------------ JSON paths

/// Free-form map keys, including command ids and folder names that contain dots.
pub(super) fn keyed(path: &str) -> Option<(&str, &str)> {
    for prefix in ["shortcuts.", "alternateShortcuts.", "menus.colors.", "collapsedActionSets."] {
        if let Some(id) = path.strip_prefix(prefix) {
            return Some((&prefix[..prefix.len() - 1], id));
        }
    }
    None
}

pub(super) fn get_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(root);
    }
    if let Some((map, id)) = keyed(path) {
        return get_path(root, map)?.get(id);
    }
    path.split('.').try_fold(root, |v, k| v.get(k))
}

/// Set `value` at `path` (creating keys only inside free-form maps such as `shortcuts`).
pub(super) fn set_path(root: &mut Value, path: &str, value: Value) -> std::result::Result<(), String> {
    if let Some((map, id)) = keyed(path) {
        let mut cur = &mut *root;
        for k in map.split('.') {
            cur = cur.get_mut(k).ok_or_else(|| format!("unknown preference `{path}`"))?;
        }
        cur.as_object_mut().ok_or_else(|| format!("`{map}` is not a map"))?.insert(id.to_string(), value);
        return Ok(());
    }
    let keys: Vec<&str> = path.split('.').filter(|k| !k.is_empty()).collect();
    let Some((last, parents)) = keys.split_last() else { return Err("empty path".into()) };
    let mut cur = root;
    for k in parents {
        cur = cur.get_mut(*k).ok_or_else(|| format!("unknown preference `{path}`"))?;
    }
    let free_map = matches!(parents.first(), Some(&"shortcuts")) || (parents.len() == 2 && parents[0] == "menus" && parents[1] == "colors");
    let obj = cur.as_object_mut().ok_or_else(|| format!("`{path}` is not inside a section"))?;
    if !obj.contains_key(*last) && !free_map {
        return Err(format!("unknown preference `{path}`"));
    }
    obj.insert(last.to_string(), value);
    Ok(())
}

/// Validate one value for `path` before it is stored (choices, ranges, colours): the check `prefs.set` runs on each
/// value, with its message.
pub fn check_value(path: &str, v: &Value) -> std::result::Result<(), String> {
    if path == "tools"
        && let Some(timing) = v.get("springLoadedTimingMs")
    {
        // Use the edit rules before deserialization can normalize the timing as saved data.
        check_value("tools.springLoadedTimingMs", timing)?;
    }
    if path == "general" {
        // Use the edit rules before deserialization turns a stored Preserve Details into Bicubic Automatic. It would
        // also take the section as a list of its values, which names no method to check.
        let section = v.as_object().ok_or("`general` needs an object")?;
        if let Some(method) = section.get("imageInterpolation") {
            check_value("general.imageInterpolation", method)?;
        }
    }
    if path == "performance"
        && let Some(size) = v.get("cacheTileSize")
    {
        // Use the edit rules before deserialization turns any number into the nearest entry.
        check_value("performance.cacheTileSize", size)?;
    }
    if path == "unitsAndRulers"
        && let Some(obj) = v.as_object()
    {
        for key in ["columnWidth", "gutter", "printResolution", "screenResolution"] {
            if let Some(val) = obj.get(key) {
                // Use the edit rules before deserialization clamps saved values.
                check_value(&format!("unitsAndRulers.{key}"), val)?;
            }
        }
    }
    if matches!(path, "interface.darkTheme" | "interface.lightTheme") && v.as_str().and_then(super::theme_ids::parse).is_none() {
        return Err(format!("`{path}` must be a theme id"));
    }
    if path == "interface.favoriteThemes" {
        let items = v.as_array().ok_or("`interface.favoriteThemes` must be a list of theme ids")?;
        if items.len() > super::theme_ids::MAX_FAVORITES {
            return Err("`interface.favoriteThemes` contains too many themes".into());
        }
        let mut seen = Vec::with_capacity(items.len());
        for item in items {
            let (id, _) = item.as_str().and_then(super::theme_ids::parse).ok_or_else(|| format!("unknown favorite theme `{item}`"))?;
            if seen.contains(&id) {
                return Err(format!("duplicate favorite theme `{}`", id.as_str()));
            }
            seen.push(id);
        }
    }
    if matches!(path, "performance.renderingMode" | "performance.memoryUsagePercent") && v.is_null() {
        return Ok(()); // Legacy policy, resolved from useGpu and gpuBackend.
    }
    if path == "rawDefaults.colorSpace" {
        return v
            .as_str()
            .and_then(RawColorSpace::parse)
            .map(|_| ())
            .ok_or_else(|| format!("`{path}` must be a built-in space ({}) or installed:<profile path>", RawColorSpace::NAMES.join("|")));
    }
    if path == "tools.showTransformationValues" && v.is_boolean() {
        return Ok(()); // The on/off of clients written before the corners: on reads as Top Right, off as Never.
    }
    if path == "performance.cacheTileSize" {
        // An entry, or the tile side in pixels that clients wrote before the entries: it selects the nearest entry.
        let entry = v.as_str().is_some_and(|name| CacheTileSize::NAMES.contains(&name));
        if entry || v.as_f64().is_some_and(|side| side.fract() == 0.0 && (256.0..=16384.0).contains(&side)) {
            return Ok(());
        }
        let entries = CacheTileSize::NAMES.join("|");
        return Err(format!("`{path}` must be one of {entries}, or a whole tile side in pixels within 256..16384 (got {v})"));
    }
    if let Some(c) = choices(path) {
        let s = v.as_str().ok_or_else(|| format!("`{path}` must be one of {}", c.join("|")))?;
        // #18995: the page stores a path colour no entry names as `custom`, so prefs.set has to take the value
        // the app itself saved. The dropdown keeps listing `PathOptionsColor::listed()`, the measured ten.
        let stored_only = path == "guidesGridAndSlices.pathOptionsColor" && s == PathOptionsColor::Custom.name();
        if !c.contains(&s) && !stored_only {
            return Err(format!("`{path}` must be one of {} (got `{s}`)", c.join("|")));
        }
    }
    if path == "interface.language" {
        let ok = v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 16 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        if !ok {
            return Err("`interface.language` must be `auto` or a language code such as `en` or `ja`".into());
        }
    }
    if path == "fileHandling.autosaveMinutes" {
        let choices = craft::platform::autosave::INTERVAL_CHOICES_MINUTES;
        if !v.as_u64().is_some_and(|m| choices.iter().any(|c| u64::from(*c) == m)) {
            let list = choices.map(|c| c.to_string()).join("|");
            return Err(format!("`{path}` must be one of {list} (got {v})"));
        }
    }
    if let Some((lo, hi)) = range(path) {
        let x = v.as_f64().ok_or_else(|| format!("`{path}` must be a number"))?;
        if !(lo..=hi).contains(&x) {
            return Err(format!("`{path}` must be within {lo}..{hi} (got {x})"));
        }
        // Loading rounds a saved fraction, so a fraction has to be refused here (#17773).
        if matches!(path, "rawDefaults.resolution" | "tools.springLoadedTimingMs") && x.fract() != 0.0 {
            return Err(format!("`{path}` must be a whole number (got {x})"));
        }
    }
    if is_color(path) && v.as_str().and_then(parse_hex).is_none() {
        return Err(format!("`{path}` must be a #rrggbb colour"));
    }
    if path == "tools.pressureCurve" {
        let pts = v.as_array().ok_or("`tools.pressureCurve` must be a list of [input, output] points")?;
        if !(2..=PressureCurve::MAX_POINTS).contains(&pts.len()) {
            return Err(format!("`tools.pressureCurve` needs 2..={} points (got {})", PressureCurve::MAX_POINTS, pts.len()));
        }
        for p in pts {
            let ok = p.as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x.as_f64().is_some_and(|x| (0.0..=1.0).contains(&x))));
            if !ok {
                return Err(format!("`tools.pressureCurve` points are [input, output] pairs within 0..1 (got {p})"));
            }
        }
    }
    if path == "globalLight" {
        let obj = v.as_object().ok_or("`globalLight` must be an object")?;
        for (k, val) in obj {
            match k.as_str() {
                "angle" => check_value("globalLight.angle", val)?,
                "altitude" => check_value("globalLight.altitude", val)?,
                _ => return Err(format!("unknown preference `globalLight.{k}`")),
            }
        }
    }
    if let Some(sc) = path.strip_prefix("shortcuts.") {
        let s = v.as_str().ok_or_else(|| format!("shortcut for `{sc}` must be a string"))?;
        if !s.is_empty() && normalize_shortcut(s).is_none() {
            return Err(format!("`{s}` is not a valid shortcut (e.g. Cmd+Shift+N, F7)"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_hex;

    #[test]
    fn plus_sign_is_not_hex() {
        assert_eq!(parse_hex("#+f+f+f"), None);
        assert_eq!(parse_hex("##ffffff"), None);
        assert_eq!(parse_hex("#ffffff"), Some([255, 255, 255]));
    }
}

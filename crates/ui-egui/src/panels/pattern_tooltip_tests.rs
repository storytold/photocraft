//! Pattern rows name the full tile even when only a preview is loaded (#31579).

use super::*;
use photocraft_doc::ColorMode;

#[test]
fn a_builtin_tooltip_uses_the_same_translation_as_the_row() {
    let dots = photocraft_engine::pattern_cmds::builtin().into_iter().find(|pattern| pattern.name == "Dots").unwrap();
    let pattern = Arc::new(dots);
    crate::i18n::with_language(crate::i18n::fixture_lang("fr", "\tDots\tPoints\n"), || {
        let swatch = panel_pattern_swatch(&pattern, &PatternLibrary::default());
        assert!(swatch.name.starts_with("Points ("));
    });
}

#[test]
fn pattern_rows_keep_the_name_and_report_size_and_mode() {
    let mut library = PatternLibrary::default();
    let mut tile = library.items[0].clone();
    tile.name = "Sample tile".into();
    let env = Env::of_root(&egui::Context::default());
    for (mode, label) in [(ColorMode::Rgb, "RGB"), (ColorMode::Grayscale, "Gray"), (ColorMode::Indexed, "Indexed")] {
        tile.source_mode = Some(mode);
        let pattern = Arc::new(tile.clone());
        let folder = Folder::new("Tiles".into(), vec![(tile.id.clone(), tile.name.clone())]);
        let swatch = panel_pattern_swatch(&pattern, &library);
        let inputs = PanelInputs::new(&PresetUi::default(), PATTERNS, vec![folder], vec![swatch]);
        let rows = pattern_panel_rows(&inputs, &env);
        assert_eq!(rows[1].label, "Sample tile");
        let (w, h) = if mode == ColorMode::Rgb { (tile.width, tile.height) } else { (800, 600) };
        assert_eq!(rows[1].tooltip, Some(format!("Sample tile ({w} by {h} pixels, {label} mode)")));
        library.stored.insert(tile.id.clone(), (800, 600));
    }
}

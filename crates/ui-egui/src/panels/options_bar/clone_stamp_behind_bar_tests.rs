//! #12602: the Clone Stamp's options-bar Mode list has Behind right after Dissolve, like the
//! Pattern Stamp's and without Clear, and greys it on the Background.

use super::*;

/// The row values, with separators left out.
fn modes(tool: Tool, behind_enabled: bool) -> Vec<PaintMode> {
    mode_entries(tool, behind_enabled, false).iter().filter_map(|e| e.value().copied()).collect()
}

#[test]
fn the_clone_stamp_mode_list_has_behind_after_dissolve() {
    let clone = modes(Tool::CloneStamp, true);
    assert_eq!(clone, modes(Tool::PatternStamp, true), "the same list as the Pattern Stamp");
    let behind = clone.iter().position(|m| *m == PaintMode::Behind).expect("Behind");
    assert_eq!(clone[behind - 1], PaintMode::Blend(BlendMode::Dissolve), "Behind follows Dissolve");
    assert!(!clone.contains(&PaintMode::Clear), "the stamps have no Clear");
    assert!(!modes(Tool::HistoryBrush, true).contains(&PaintMode::Behind), "the History Brush is separate");

    let entries = mode_entries(Tool::CloneStamp, true, false);
    let row = entries.iter().find(|e| e.value() == Some(&PaintMode::Behind)).unwrap();
    assert!(row.is_enabled(), "enabled on a pixel layer");
    let entries = mode_entries(Tool::CloneStamp, false, false);
    let row = entries.iter().find(|e| e.value() == Some(&PaintMode::Behind)).unwrap();
    assert!(!row.is_enabled(), "greyed on the Background");
}

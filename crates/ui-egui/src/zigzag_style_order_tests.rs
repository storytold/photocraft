//! The ZigZag style list has a stable order without changing its default style.
use craft::ui::patterns::form_dialogs::{Param, ParamKind};

#[test]
fn zigzag_style_list_keeps_pond_ripples_as_the_default() {
    let spec = photocraft_engine::commands::find("filter.distort.zigZag").unwrap();
    let style = Param::parse_list(spec.params).into_iter().find(|p| p.key == "style").unwrap();
    let ParamKind::Choice { options, default, .. } = style.kind else { panic!("style must be a choice") };
    let ids: Vec<_> = options.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["aroundCenter", "outFromCenter", "pondRipples"]);
    assert_eq!(default.as_deref(), Some("pondRipples"));
}

//! #28434: a tool's card waits about twice as long as a plain tooltip of the toolbar, and the next tool's card still
//! follows one that shows at once.

use egui::Pos2;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::toolbar_rich_tooltips_tests::{ABOUT, H, texts, toolbar};

/// Rests the pointer on the button whose name starts with `name`.
fn rest_on(h: &mut H, name: &str) {
    let at = h
        .query_all_by_label_contains(name)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with(name)))
        .expect("the button is visible")
        .rect()
        .center();
    h.hover_at(at);
}

fn shows(h: &H, text: &str) -> bool {
    texts(h).iter().any(|(_, drawn)| drawn == text)
}

#[test]
fn a_tool_card_waits_longer_than_a_plain_tooltip() {
    let mut h = toolbar(json!({}));
    let away = Pos2::new(380.0, 1780.0);
    h.hover_at(away);
    h.run_steps(45);

    // 0.9 s: a plain tooltip shows by then, a tool's card does not.
    rest_on(&mut h, "Edit in Quick Mask Mode");
    h.run_steps(54);
    assert!(shows(&h, "Edit in Quick Mask Mode (Q)"), "the plain tooltip shows: {:?}", texts(&h));
    h.hover_at(away);
    h.run_steps(45);
    rest_on(&mut h, "Brush Tool");
    h.run_steps(54);
    assert!(!shows(&h, ABOUT), "the card still waits: {:?}", texts(&h));
    h.run_steps(36);
    assert!(shows(&h, ABOUT), "the card shows: {:?}", texts(&h));

    rest_on(&mut h, "Clone Stamp Tool");
    h.run_steps(6);
    assert!(shows(&h, "Clone Stamp tool"), "the next tool's card follows at once: {:?}", texts(&h));
}

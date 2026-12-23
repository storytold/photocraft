use super::pretty;

#[test]
fn modifier_order_matches_platform_convention() {
    let expected = if cfg!(target_os = "macos") { "⌘⌥⇧K" } else { "Alt+Shift+Ctrl+K" };

    assert_eq!(pretty("Cmd+Alt+Shift+K"), expected);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn modifier_only_hints_are_ordered_too() {
    assert_eq!(pretty("Shift+Alt"), "Alt+Shift");
}

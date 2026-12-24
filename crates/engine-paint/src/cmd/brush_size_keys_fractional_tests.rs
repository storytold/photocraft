use serde_json::json;

#[test]
fn bracket_commands_round_then_step_without_changing_hardness_or_spacing() {
    let mut session = crate::session();
    for (size, smaller, larger) in [
        (2.4, 1.0, 3.0),
        (2.5, 2.0, 4.0),
        (2.6, 2.0, 4.0),
        (0.5, 1.0, 2.0),
        (14.5, 10.0, 20.0),
        (49.5, 45.0, 60.0),
        (1.0, 1.0, 2.0),
        (10.0, 9.0, 15.0),
        (5000.0, 4900.0, 5000.0),
    ] {
        for (command, expected) in [("tools.decreaseBrushSize", smaller), ("tools.increaseBrushSize", larger)] {
            session.execute("tools.setBrush", json!({"brush": {"size": size, "hardness": 0.37, "spacing": 0.42}})).unwrap();
            session.execute(command, json!({})).unwrap();
            assert_eq!(session.tools.brush.size, expected, "{command} from {size}");
            assert_eq!(session.tools.brush.hardness, 0.37);
            assert_eq!(session.tools.brush.spacing, 0.42);
        }
    }
}

//! A missing-face replacement selects the Regular face while preserving separate formatting (#18325).

use serde_json::json;

const MISSING: &str = "PhotoCraft Regression Missing Family";

#[test]
fn both_missing_font_commands_use_the_replacements_regular_face() {
    for (command, params, family, postscript) in [
        ("type.resolveMissingFonts", json!({"map": {MISSING: "JetBrains Mono"}}), "JetBrains Mono", "JetBrainsMono-Regular"),
        ("type.replaceAllMissingFonts", json!({}), photocraft_text::fonts::DEFAULT_FAMILY, "Inter-Regular"),
    ] {
        let mut session = crate::session();
        session.execute("file.new", json!({"width": 320, "height": 160})).unwrap();
        let layer =
            session.execute("type.create", json!({"text": "Åb cd", "x": 20, "y": 70, "font": "Inter", "fontStyle": "Italic", "size": 36})).unwrap()["layer"]
                .clone();
        session
            .execute(
                "type.edit",
                json!({"layer": layer, "runs": [{
                    "start": 0, "end": 2, "font": MISSING, "fontStyle": "Bold Italic", "color": "#aa5500",
                    "postscriptName": "PhotoCraftRegressionMissingFamily-BoldItalic",
                    "variations": {"wght": 750, "ital": 1, "slnt": -12, "wdth": 90}, "fauxBold": true, "fauxItalic": true
                }]}),
            )
            .unwrap();
        let before = session.execute("type.info", json!({"layer": layer})).unwrap();
        assert_eq!(before["runs"][0]["style"]["font_style"], "Bold Italic");
        assert_eq!(before["runs"][0]["style"]["weight"], 700);
        assert_eq!(before["runs"][0]["style"]["italic"], true);
        assert!(before["warnings"][0].as_str().unwrap().contains(MISSING), "{command}");
        let steps = session.active().unwrap().history.past_len();

        assert_eq!(session.execute(command, params).unwrap()["replaced"], 1, "{command}");
        let after = session.execute("type.info", json!({"layer": layer})).unwrap();
        assert_eq!(after["runs"][0]["style"]["font_style"], "Regular", "{command} must select the regular face");
        let mut expected = before["runs"].clone();
        let style = &mut expected[0]["style"];
        style["font_family"] = json!(family);
        style["font_style"] = json!("Regular");
        style["postscript_name"] = json!(postscript);
        style["weight"] = json!(400);
        style["italic"] = json!(false);
        style["variations"] = json!([{"axis": "wdth", "value": 90.0}]);
        assert_eq!(after["runs"], expected, "{command} preserves formatting and the installed text run");
        assert_eq!(after["text"], before["text"]);
        assert_eq!(after["transform"], before["transform"]);
        assert!(after["warnings"].is_null(), "{command} resolved the missing face");
        assert_eq!(session.active().unwrap().history.past_len(), steps + 1);

        session.execute("edit.undo", json!({})).unwrap();
        assert_eq!(session.execute("type.info", json!({"layer": layer})).unwrap(), before, "{command} can be undone in one step");
    }
}

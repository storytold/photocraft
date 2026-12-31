use serde_json::{Map, Value, json};

use super::without_secrets;

fn import_params() -> Value {
    json!({"path": "fixture.pdf", "password": "test-only-password", "page": 2, "metadata": {"password": "keep"}})
}

#[test]
fn import_passwords_are_removed_without_changing_other_parameters() {
    let original = import_params();
    let mut expected = original.clone();
    expected.as_object_mut().unwrap().remove("password");
    for command in ["file.openAs", "file.placeEmbedded", "file.placeLinked"] {
        assert_eq!(without_secrets(command, original.clone()), expected, "{command}");
    }
    assert_eq!(without_secrets("unrelated.command", original.clone()), original);
}

#[test]
fn batch_passwords_follow_inline_and_captured_action_parsers() {
    let original = json!({
        "source": "open", "password": "keep",
        "steps": [
            ["file.automate.batch", {"action": [
                {"command": "file.openAs", "id": "unrelated.command", "params": import_params(), "password": "keep"},
                {"id": "file.placeEmbedded", "params": import_params()},
                ["file.placeLinked", import_params(), {"password": "keep"}],
                {"command": "unrelated.command", "id": "file.openAs", "params": import_params()},
                {"command": null, "id": "file.openAs", "params": import_params()},
                ["unrelated.command", {"steps": [["file.openAs", import_params()]], "password": "keep"}],
                "file.openAs", ["file.openAs"]
            ]}],
            ["unrelated.command", {"password": "keep"}]
        ],
        "action": [["file.openAs", import_params()]],
        "calledActions": [{
            "name": "Captured", "disabled": [0], "steps": [
                ["file.automate.batch", {
                    "steps": [{"id": "file.placeLinked", "params": import_params()}],
                    "calledActions": [{"name": "Deep", "steps": [["file.openAs", import_params()]]}]
                }],
                ["file.placeEmbedded", import_params()]
            ],
            "options": {"steps": [["file.openAs", import_params()]], "password": "keep"}
        }],
        "metadata": {"steps": [["file.openAs", import_params()]]}
    });
    let mut expected = original.clone();
    for path in [
        "/steps/0/1/action/0/params",
        "/steps/0/1/action/1/params",
        "/steps/0/1/action/2/1",
        "/calledActions/0/steps/0/1/steps/0/params",
        "/calledActions/0/steps/0/1/calledActions/0/steps/0/1",
        "/calledActions/0/steps/1/1",
    ] {
        expected.pointer_mut(path).unwrap().as_object_mut().unwrap().remove("password");
    }
    assert_eq!(without_secrets("file.automate.batch", original.clone()), expected);
    assert_eq!(original["steps"][0][1]["action"][0]["params"]["password"], "test-only-password");

    // A present invalid steps value wins over action, too. Captured ActionStep values are
    // exactly two-element pairs, not the object/bare-id/extended-pair forms Batch accepts.
    let invalid = json!({
        "steps": null, "action": [["file.openAs", import_params()]],
        "calledActions": [{"name": "Invalid", "steps": [
            {"command": "file.openAs", "params": import_params()},
            ["file.openAs", import_params(), "tail"]
        ]}]
    });
    assert_eq!(without_secrets("file.automate.batch", invalid.clone()), invalid);
}

#[test]
fn deeply_nested_batch_passwords_are_scrubbed_without_recursion() {
    let depth = 4096;
    let mut params = json!({"steps": [["file.openAs", import_params()]]});
    for level in 0..depth {
        let steps = Value::Array(vec![Value::Array(vec![Value::String("file.automate.batch".into()), params])]);
        params = match level % 3 {
            0 => Value::Object(Map::from_iter([("steps".into(), steps)])),
            1 => Value::Object(Map::from_iter([("action".into(), steps)])),
            _ => Value::Object(Map::from_iter([(
                "calledActions".into(),
                Value::Array(vec![Value::Object(Map::from_iter([("name".into(), Value::String("Captured".into())), ("steps".into(), steps)]))]),
            )])),
        };
    }
    let mut retained = without_secrets("file.automate.batch", params);
    // Unwrap iteratively as well: serde_json::Value's clone, equality and drop recurse.
    for level in (0..depth).rev() {
        let path = match level % 3 {
            0 => "/steps/0/1",
            1 => "/action/0/1",
            _ => "/calledActions/0/steps/0/1",
        };
        retained = retained.pointer_mut(path).unwrap().take();
    }
    let mut expected = import_params();
    expected.as_object_mut().unwrap().remove("password");
    assert_eq!(retained["steps"][0][1], expected);
}

#[test]
fn nested_batch_passwords_are_absent_from_the_real_journal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.png");
    let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgb, vec![100; 12]).unwrap();
    std::fs::write(&path, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    let params = json!({
        "source": "open",
        "steps": [["file.automate.batch", {
            "source": "open", "action": [{"id": "file.openAs", "params": {"path": path, "password": "test-only-password", "page": 1}}],
            "calledActions": [{"name": "Captured", "steps": [
                ["file.placeEmbedded", {"path": "unused.pdf", "password": "test-only-password", "page": 2}],
                ["file.placeLinked", {"path": "unused.pdf", "password": "test-only-password"}]
            ]}]
        }]]
    });
    let mut expected = params.clone();
    for path in ["/steps/0/1/action/0/params", "/steps/0/1/calledActions/0/steps/0/1", "/steps/0/1/calledActions/0/steps/1/1"] {
        expected.pointer_mut(path).unwrap().as_object_mut().unwrap().remove("password");
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2})).unwrap();
    let result = s.execute("file.automate.batch", params.clone()).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(s.journal.last().unwrap(), &("file.automate.batch".into(), expected));
    assert_eq!(params["steps"][0][1]["action"][0]["params"]["password"], "test-only-password");
}

#[test]
fn batch_execution_still_receives_password_parameters_before_journaling() {
    // An invalid password type is an execution probe: if scrubbing moved ahead of the
    // command, Open As would report the missing file instead of rejecting its password.
    for container in ["steps", "action", "calledActions"] {
        let import = json!({"path": "missing-password-probe.pdf", "password": ["test-only-password"], "page": 1});
        let mut params = json!({"source": "open"});
        let password_path = match container {
            "steps" => {
                params["steps"] = json!([["file.openAs", import]]);
                "/steps/0/1"
            }
            "action" => {
                params["action"] = json!([{"command": "file.openAs", "params": import}]);
                "/action/0/params"
            }
            _ => {
                params["steps"] = json!([["actions.play", {"action": "Captured"}]]);
                params["calledActions"] = json!([{"name": "Captured", "steps": [["file.openAs", import]]}]);
                "/calledActions/0/steps/0/1"
            }
        };
        let mut expected = params.clone();
        expected.pointer_mut(password_path).unwrap().as_object_mut().unwrap().remove("password");
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2, "height": 2})).unwrap();
        let result = s.execute("file.automate.batch", params.clone()).unwrap();
        assert!(result["errors"][0]["error"].as_str().unwrap().contains("password: a string"), "{container}: {result}");
        assert_eq!(s.journal.last().unwrap(), &("file.automate.batch".into(), expected), "{container}");
        assert!(params.pointer(password_path).unwrap().get("password").is_some(), "{container}");
    }
}

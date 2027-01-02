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
    for command in ["file.openAs", "file.placeLinked"] {
        assert_eq!(without_secrets(command, original.clone()), expected, "{command}");
    }
    expected["resolution"] = json!(photocraft_io::pdf_import::PdfOpenOptions::default().resolution);
    assert_eq!(without_secrets("file.placeEmbedded", original.clone()), expected);
    assert_eq!(without_secrets("unrelated.command", original.clone()), original);
}

#[test]
fn password_only_imports_keep_explicit_pdf_defaults_without_secrets() {
    let resolution = photocraft_io::pdf_import::PdfOpenOptions::default().resolution;
    for password in ["test-only-password", ""] {
        for nulls in [false, true] {
            let mut params = json!({"path": "fixture.pdf", "password": password});
            if nulls {
                for key in ["page", "resolution", "crop", "mode", "depth", "antiAlias", "name", "image", "suppressWarnings"] {
                    params[key] = Value::Null;
                }
            }
            let mut expected = params.clone();
            expected.as_object_mut().unwrap().remove("password");
            assert_eq!(without_secrets("file.placeLinked", params.clone()), expected);
            let mut opened = expected.clone();
            opened["page"] = json!(1);
            assert_eq!(without_secrets("file.openAs", params.clone()), opened);
            expected["resolution"] = json!(resolution);
            assert_eq!(without_secrets("file.placeEmbedded", params), expected);
        }
    }
    for command in ["file.openAs", "file.placeEmbedded", "file.placeLinked"] {
        assert_eq!(without_secrets(command, json!({"path": "fixture.pdf", "password": null})), json!({"path": "fixture.pdf"}));
    }
}

#[test]
fn password_scrubbing_preserves_other_pdf_answers_and_raw_layouts() {
    for (key, value) in [
        ("resolution", json!(72)),
        ("crop", json!("mediaBox")),
        ("mode", json!("gray")),
        ("depth", json!(16)),
        ("antiAlias", json!(false)),
        ("name", json!("Selected")),
        ("image", json!(1)),
        ("suppressWarnings", json!(false)),
    ] {
        let expected = json!({"path": "fixture.pdf", key: value});
        let mut params = expected.clone();
        params["password"] = json!("test-only-password");
        for command in ["file.openAs", "file.placeEmbedded", "file.placeLinked"] {
            assert_eq!(without_secrets(command, params.clone()), expected, "{command}: {key}");
        }
    }
    for format_key in ["as", "format"] {
        let expected = json!({"path": "fixture.raw", format_key: ".RAW", "width": 2, "height": 2});
        let mut params = expected.clone();
        params["password"] = json!("test-only-password");
        assert_eq!(without_secrets("file.openAs", params), expected, "raw layout ignores PDF answers");
    }
}

#[test]
fn nested_password_only_imports_keep_their_explicit_selection() {
    let params = json!({
        "steps": [
            ["file.openAs", {"path": "fixture.pdf", "password": "test-only-password"}],
            ["file.scripts.browse", {"script": "file.placeEmbedded {\"path\":\"fixture.pdf\",\"page\":2,\"password\":\"\"}"}]
        ],
        "calledActions": [{"name": "Captured", "steps": [
            ["file.openAs", {"path": "fixture.pdf", "password": ""}]
        ]}]
    });
    let resolution = photocraft_io::pdf_import::PdfOpenOptions::default().resolution;
    assert_eq!(
        without_secrets("file.automate.batch", params),
        json!({
            "steps": [
                ["file.openAs", {"path": "fixture.pdf", "page": 1}],
                ["file.scripts.browse", {"steps": [["file.placeEmbedded", {"path": "fixture.pdf", "page": 2, "resolution": resolution}]]}]
            ],
            "calledActions": [{"name": "Captured", "steps": [
                ["file.openAs", {"path": "fixture.pdf", "page": 1}]
            ]}]
        })
    );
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
    for path in ["/steps/0/1/action/1/params", "/calledActions/0/steps/1/1"] {
        expected.pointer_mut(path).unwrap()["resolution"] = json!(photocraft_io::pdf_import::PdfOpenOptions::default().resolution);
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
fn automation_passwords_follow_nested_step_containers() {
    let original = json!({
        "steps": [
            ["file.automate.createDroplet", {"action": [
                {"id": "file.scripts.scriptEventsManager", "params": {"add": {"steps": [
                    ["file.automate.batch", {
                        "steps": [["file.scripts.browse", {
                            "script": format!("file.placeEmbedded {}", import_params()),
                            "steps": [["file.openAs", import_params()]]
                        }]],
                        "calledActions": [{"name": "Captured", "steps": [["file.placeLinked", import_params()]]}]
                    }]
                ]}}}
            ]}],
            ["unrelated.command", import_params()]
        ],
        "metadata": {"script": "keep", "steps": [["file.openAs", import_params()]]}
    });
    let mut expected = original.clone();
    let batch = expected.pointer_mut("/steps/0/1/action/0/params/add/steps/0/1").unwrap();
    batch["steps"][0][1] = json!({"steps": [["file.placeEmbedded", import_params()]]});
    batch.pointer_mut("/steps/0/1/steps/0/1").unwrap().as_object_mut().unwrap().remove("password");
    batch.pointer_mut("/calledActions/0/steps/0/1").unwrap().as_object_mut().unwrap().remove("password");
    batch.pointer_mut("/steps/0/1/steps/0/1").unwrap()["resolution"] = json!(photocraft_io::pdf_import::PdfOpenOptions::default().resolution);
    assert_eq!(without_secrets("file.scripts.browse", original.clone()), expected);
    assert!(original.pointer("/steps/0/1/action/0/params/add/steps/0/1/steps/0/1/script").unwrap().as_str().unwrap().contains("test-only-password"));
}

#[test]
fn browse_inline_sources_follow_execution_precedence() {
    let script = format!("file.openAs {}", import_params());
    let mut retained_import = import_params();
    retained_import.as_object_mut().unwrap().remove("password");
    let expected_steps = json!([["file.openAs", retained_import]]);
    for (params, expected) in [
        (json!({"script": script}), json!({"steps": expected_steps})),
        (json!({"script": script, "steps": [["file.new", {"width": 9, "height": 9}]]}), json!({"steps": expected_steps})),
        (json!({"path": null, "script": script, "steps": null}), json!({"path": null, "steps": expected_steps})),
        (json!({"script": false, "steps": expected_steps}), json!({"steps": expected_steps})),
        (json!({"path": "script.pcscript", "script": script}), json!({"path": "script.pcscript"})),
        (
            json!({"path": "script.pcscript", "script": script, "steps": [["file.openAs", import_params()]]}),
            json!({"path": "script.pcscript", "steps": expected_steps}),
        ),
        (json!({"script": "file.openAs {\"password\":\"test-only-password\","}), json!({})),
        (json!({"script": "[invalid test-only-password", "steps": [["file.new", {"width": 9, "height": 9}]]}), json!({})),
    ] {
        assert_eq!(without_secrets("file.scripts.browse", params), expected);
    }
}

#[test]
fn deeply_nested_automation_passwords_are_scrubbed_without_recursion() {
    let depth = 4096;
    let mut command = "file.scripts.browse";
    let mut params = json!({"script": format!("file.openAs {}", import_params())});
    for level in 0..depth {
        let steps = Value::Array(vec![Value::Array(vec![Value::String(command.into()), params])]);
        (command, params) = match level % 4 {
            0 => ("file.automate.batch", Value::Object(Map::from_iter([("steps".into(), steps)]))),
            1 => ("file.automate.batch", Value::Object(Map::from_iter([("action".into(), steps)]))),
            2 => ("file.scripts.browse", Value::Object(Map::from_iter([("steps".into(), steps)]))),
            _ => (
                "file.automate.batch",
                Value::Object(Map::from_iter([(
                    "calledActions".into(),
                    Value::Array(vec![Value::Object(Map::from_iter([("name".into(), Value::String("Captured".into())), ("steps".into(), steps)]))]),
                )])),
            ),
        };
    }
    let mut retained = without_secrets(command, params);
    // Unwrap iteratively as well: serde_json::Value's clone, equality and drop recurse.
    for level in (0..depth).rev() {
        let path = match level % 4 {
            0 | 2 => "/steps/0/1",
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
    expected.pointer_mut("/steps/0/1/calledActions/0/steps/0/1").unwrap()["resolution"] =
        json!(photocraft_io::pdf_import::PdfOpenOptions::default().resolution);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2})).unwrap();
    let result = s.execute("file.automate.batch", params.clone()).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(s.journal.last().unwrap(), &("file.automate.batch".into(), expected));
    assert_eq!(params["steps"][0][1]["action"][0]["params"]["password"], "test-only-password");
}

#[test]
fn browse_passwords_are_absent_from_the_real_journal_and_recording() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.png");
    let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgb, vec![100; 12]).unwrap();
    std::fs::write(&path, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    let import = json!({"path": path, "password": "test-only-password", "page": 1});
    let steps = json!([["file.openAs", import]]);
    for params in [
        json!({"steps": steps}),
        json!({"script": format!("file.openAs {import}")}),
        json!({"script": serde_json::to_string(&json!({"steps": steps})).unwrap()}),
    ] {
        let mut s = crate::session();
        s.execute("actions.record", json!({"name": "Browse import"})).unwrap();
        let result = s.execute("file.scripts.browse", params.clone()).unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert!(s.active().is_some(), "the import still executes");
        let mut retained_import = import.clone();
        retained_import.as_object_mut().unwrap().remove("password");
        let expected = json!({"steps": [["file.openAs", retained_import]]});
        assert_eq!(s.journal.last().unwrap(), &("file.scripts.browse".into(), expected));
        assert!(!serde_json::to_string(&s.journal).unwrap().contains("test-only-password"));
        s.execute("actions.stop", json!({})).unwrap();
        let recorded = s.execute("actions.get", json!({"action": "Browse import"})).unwrap();
        let mut retained_import = import.clone();
        retained_import.as_object_mut().unwrap().remove("password");
        assert_eq!(recorded["steps"], json!([["file.openAs", retained_import]]));
    }
}

#[test]
fn browse_execution_still_receives_password_parameters_before_journaling() {
    let import = json!({"path": "missing-password-probe.pdf", "password": ["test-only-password"]});
    for params in [json!({"steps": [["file.openAs", import]]}), json!({"script": format!("file.openAs {import}")})] {
        let mut s = crate::session();
        let result = s.execute("file.scripts.browse", params).unwrap();
        assert_eq!(result["ok"], false, "{result}");
        assert!(result["results"][0]["error"].as_str().unwrap().contains("password: a string"), "{result}");
        assert!(!serde_json::to_string(&s.journal).unwrap().contains("test-only-password"));
    }
}

fn retained_automation_steps() -> (Value, Value) {
    let original = json!([
        ["file.openAs", import_params()],
        ["file.automate.batch", {
            "source": "open",
            "action": [{"command": "file.placeEmbedded", "params": import_params()}],
            "calledActions": [{"name": "Captured", "steps": [["file.placeLinked", import_params()]]}]
        }],
        ["file.scripts.browse", {"script": "file.openAs {\"password\":\"test-only-password\"}"}]
    ]);
    let mut expected = original.clone();
    for path in ["/0/1", "/1/1/action/0/params", "/1/1/calledActions/0/steps/0/1"] {
        expected.pointer_mut(path).unwrap().as_object_mut().unwrap().remove("password");
    }
    expected[1][1]["action"][0]["params"]["resolution"] = json!(photocraft_io::pdf_import::PdfOpenOptions::default().resolution);
    expected[2][1] = json!({"steps": [["file.openAs", {"page": 1}]]});
    (original, expected)
}

#[test]
fn droplet_passwords_are_absent_from_the_real_journal_and_recording_but_kept_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (steps, retained_steps) = retained_automation_steps();
    for container in ["steps", "action"] {
        let path = dir.path().join(format!("{container}.pcdroplet"));
        let mut params = json!({"path": path, "shim": false});
        params[container] = steps.clone();
        let mut expected = params.clone();
        expected[container] = retained_steps.clone();
        let mut s = crate::session();
        s.execute("actions.record", json!({"name": "Create droplet"})).unwrap();
        s.execute("file.automate.createDroplet", params.clone()).unwrap();
        assert_eq!(s.journal.last().unwrap(), &("file.automate.createDroplet".into(), expected.clone()));
        let droplet: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(droplet["action"]["steps"], steps, "the saved droplet keeps execution credentials");
        s.execute("actions.stop", json!({})).unwrap();
        let recorded = s.execute("actions.get", json!({"action": "Create droplet"})).unwrap();
        assert_eq!(recorded["steps"], json!([["file.automate.createDroplet", expected]]));
        let played = s.execute("actions.play", json!({"action": "Create droplet"})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
        let replayed: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(replayed["action"]["steps"], retained_steps, "replaying creates a droplet without retained secrets");
        assert_eq!(params[container], steps);
    }
}

#[test]
fn script_event_passwords_are_absent_from_the_real_journal_and_recording_but_kept_in_the_binding() {
    let (steps, retained_steps) = retained_automation_steps();
    let params = json!({"add": {"event": "openDocument", "name": "Import", "steps": steps}});
    let mut expected = params.clone();
    expected["add"]["steps"] = retained_steps.clone();
    let mut s = crate::session();
    s.execute("actions.record", json!({"name": "Bind import"})).unwrap();
    s.execute("file.scripts.scriptEventsManager", params.clone()).unwrap();
    assert_eq!(s.journal.last().unwrap(), &("file.scripts.scriptEventsManager".into(), expected.clone()));
    assert_eq!(s.prefs().script_events.bindings[0].steps.as_ref().unwrap(), &steps, "the live binding keeps execution credentials");
    s.execute("actions.stop", json!({})).unwrap();
    let recorded = s.execute("actions.get", json!({"action": "Bind import"})).unwrap();
    assert_eq!(recorded["steps"], json!([["file.scripts.scriptEventsManager", expected]]));
    s.execute("file.scripts.scriptEventsManager", json!({"removeAll": true})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Bind import"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(s.prefs().script_events.bindings[0].steps.as_ref().unwrap(), &retained_steps, "replaying installs a binding without retained secrets");
    assert_eq!(params["add"]["steps"], steps);
}

#[test]
fn replayed_automation_runs_nested_inline_and_file_browse_commands() {
    use crate::preset_store::PresetStoreExt;

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.png");
    let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgb, vec![100; 12]).unwrap();
    std::fs::write(&input, photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    let script_path = dir.path().join("script.pcscript");
    let make_document = "file.new {\"width\":3,\"height\":2}";
    for command in ["file.automate.createDroplet", "file.scripts.scriptEventsManager"] {
        for browse in [
            json!({"script": make_document}),
            json!({"script": json!({"action": {"steps": [
                {"command": "file.scripts.browse", "params": {"script": make_document}}
            ]}}).to_string()}),
            json!({
                "path": script_path,
                "script": "file.openAs {\"password\":\"test-only-password\"}",
                "steps": [["file.new", {"width": 9, "height": 9}]]
            }),
        ] {
            std::fs::write(&script_path, make_document).unwrap();
            let steps = json!([["file.scripts.browse", browse]]);
            let droplet_path = dir.path().join("replayed.pcdroplet");
            let droplet = command == "file.automate.createDroplet";
            let params = if droplet {
                json!({"path": droplet_path, "shim": false, "steps": steps, "destination": "none"})
            } else {
                json!({"add": {"event": "openDocument", "steps": steps}})
            };
            let mut s = crate::session();
            if droplet {
                s.attach_preset_store(crate::preset_store::open(Box::new(crate::preset_store::MemBackend::default())));
            }
            s.execute("actions.record", json!({"name": "Keep nested Browse"})).unwrap();
            s.execute(command, params).unwrap();
            assert!(!serde_json::to_string(&s.journal).unwrap().contains("test-only-password"));
            s.execute("actions.stop", json!({})).unwrap();
            if !droplet {
                s.execute(command, json!({"removeAll": true})).unwrap();
            }
            let played = s.execute("actions.play", json!({"action": "Keep nested Browse"})).unwrap();
            assert!(played.get("failed").is_none(), "{played}");
            // A path must be reread, not replaced by the unused inline text or steps.
            std::fs::write(&script_path, "file.new {\"width\":4,\"height\":2}").unwrap();
            if droplet {
                let result = s.execute("file.automate.runDroplet", json!({"droplet": droplet_path, "input": [input]})).unwrap();
                assert_eq!(result["errors"], json!([]), "{result}");
            } else {
                assert_eq!(crate::automate_cmds::fire_event(&mut s, "openDocument"), 1);
                let entry = s.file_menu.event_log.last().unwrap();
                assert!(entry["results"][0].get("error").is_none(), "{entry}");
            }
            let expected_width = if browse.get("path").is_some() { 4 } else { 3 };
            assert_eq!(s.active().unwrap().doc.size.width, expected_width, "{command}: {browse}");
        }
    }
}

#[test]
fn malformed_nested_inline_browse_does_not_activate_fallback_steps_on_replay() {
    for script in ["file.new {\"password\":\"test-only-password\",", "[invalid test-only-password"] {
        let mut s = crate::session();
        s.execute("actions.record", json!({"name": "Malformed Browse"})).unwrap();
        s.execute(
            "file.scripts.scriptEventsManager",
            json!({"add": {"event": "openDocument", "steps": [["file.scripts.browse", {
                "script": script, "steps": [["file.new", {"width": 9, "height": 9}]]
            }]]}}),
        )
        .unwrap();
        assert!(!serde_json::to_string(&s.journal).unwrap().contains("test-only-password"));
        s.execute("actions.stop", json!({})).unwrap();
        s.execute("file.scripts.scriptEventsManager", json!({"removeAll": true})).unwrap();
        let played = s.execute("actions.play", json!({"action": "Malformed Browse"})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
        assert_eq!(crate::automate_cmds::fire_event(&mut s, "openDocument"), 1);
        let entry = s.file_menu.event_log.last().unwrap();
        assert!(entry["results"][0]["error"].as_str().unwrap().contains("give \"path\""), "{entry}");
        assert!(s.active().is_none(), "the dormant fallback must not run");
    }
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

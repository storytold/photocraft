//! The documented dialog API answers the import question: the default, Replace and Cancel.
use craft::ui::dialog::DialogId;
use photocraft_engine::presets::PresetsExt;

use super::*;
use crate::control::{ControlRequest, Reply, handle};

#[derive(Clone, Copy, Debug)]
enum Kind {
    Brushes,
    Gradients,
}

struct Fixture {
    app: Box<PhotocraftApp>,
    ctx: egui::Context,
    kind: Kind,
    name: &'static str,
    stem: &'static str,
    bytes: Vec<u8>,
    original: Value,
    edited: Value,
    unrelated: Value,
}

fn call(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (request, _reply) = ControlRequest::new(method, params);
    match handle(app, ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

fn group(app: &PhotocraftApp, kind: Kind, name: &str) -> Value {
    match kind {
        Kind::Brushes => json!(app.session.tools.presets.iter().filter(|p| p.group == name).collect::<Vec<_>>()),
        Kind::Gradients => json!(app.session.presets().gradients.iter().filter(|g| g.name == name).collect::<Vec<_>>()),
    }
}

fn library(app: &PhotocraftApp) -> Value {
    json!({"brushes": app.session.tools.presets.as_ref(), "gradients": app.session.presets().gradients, "selectedBrush": *app.session.tools.brush})
}

impl Fixture {
    /// Import two distinct presets, edit one, and seed a neighboring group with the same file.
    fn new(kind: Kind) -> Self {
        let (name, stem, bytes) = match kind {
            Kind::Brushes => {
                use craft_psd::abr::{LegacyBrush, LegacyTip, write_v12};
                let brush = |diameter| LegacyBrush {
                    name: String::new(),
                    spacing: 25,
                    anti_alias: true,
                    tip: LegacyTip::Computed { diameter, hardness: 100, angle: 0, roundness: 100 },
                };
                ("Kit.abr", "Kit", write_v12(2, &[brush(9), brush(17)], true).unwrap())
            }
            Kind::Gradients => {
                use craft_psd::grd::{GrdColor, GrdGradient, GrdStop, write};
                let gradient = |name: &str, rgb| GrdGradient {
                    name: name.into(),
                    stops: vec![
                        GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Foreground },
                        GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Rgb(rgb) },
                    ],
                    ..Default::default()
                };
                ("Fire.grd", "Fire", write(&[gradient("Ember", [1.0, 0.0, 0.0]), gradient("Tide", [0.0, 0.0, 1.0])]))
            }
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.open_bytes(name, &bytes).unwrap();
        let original = group(&app, kind, stem);
        match kind {
            Kind::Brushes => {
                assert_eq!(original.as_array().unwrap().len(), 2);
                std::sync::Arc::make_mut(&mut *app.session.tools.presets).iter_mut().find(|p| p.group == stem).unwrap().brush.size = 77.0;
            }
            Kind::Gradients => {
                assert_eq!(original[0]["items"].as_array().unwrap().len(), 2);
                app.session.presets_mut().gradients.iter_mut().find(|g| g.name == stem).unwrap().items[0].name = "Edited gradient".into();
            }
        }
        let edited = group(&app, kind, stem);
        assert_ne!(edited, original, "the fixture contains a user's edit");
        app.open_bytes(
            match kind {
                Kind::Brushes => "Unrelated.abr",
                Kind::Gradients => "Unrelated.grd",
            },
            &bytes,
        )
        .unwrap();
        let unrelated = group(&app, kind, "Unrelated");
        let ctx = app.ctx().clone();
        Self { app, ctx, kind, name, stem, bytes, original, edited, unrelated }
    }

    fn open(&mut self) -> DialogId {
        self.app.open_bytes(self.name, &self.bytes).unwrap();
        let id = alerts::prompt_tagged::<PresetClash>(&self.app).expect("the import question opens");
        let response = call(&mut self.app, &self.ctx, "ui.inspect", json!({}));
        assert_eq!(response["ok"], true);
        assert!(response["result"]["dialogs"].as_array().unwrap().iter().any(|d| d["id"] == json!(id.value().to_string())));
        id
    }

    fn answer(&mut self, id: DialogId, choice: &str) {
        let set = call(&mut self.app, &self.ctx, "ui.dialog.set", json!({"dialog":id,"field":"choice","value":choice}));
        assert_eq!(set["ok"], true, "{set}");
        let reply = call(&mut self.app, &self.ctx, "ui.dialog.confirm", json!({"dialog":id}));
        assert_eq!(reply["ok"], true, "{reply}");
        self.check_import(id, choice == "replace");
    }

    /// The name of the n-th group beside the file's: brushes take "Kit 2", gradients "Kit (2)".
    fn numbered(&self, n: u32) -> String {
        match self.kind {
            Kind::Brushes => format!("{} {n}", self.stem),
            Kind::Gradients => format!("{} ({n})", self.stem),
        }
    }

    /// Compare every imported entry and check that a second confirmation cannot replay the import.
    fn check_import(&mut self, id: DialogId, replace: bool) {
        assert!(alerts::prompt_tagged::<PresetClash>(&self.app).is_none(), "the answer closes the question");
        assert_eq!(group(&self.app, self.kind, "Unrelated"), self.unrelated);
        if replace {
            let mut expected = self.original.clone();
            if matches!(self.kind, Kind::Gradients) {
                // The fixture renamed Fire's Ember before importing Unrelated, which now owns
                // Ember. Replace frees only Fire's names, so the new gradient must be Ember 2.
                assert_eq!(self.unrelated[0]["items"][0]["name"], "Ember");
                expected[0]["items"][0]["name"] = json!("Ember 2");
            }
            assert_eq!(group(&self.app, self.kind, self.stem), expected, "only the requested group is replaced with the file's values");
            assert_eq!(group(&self.app, self.kind, &self.numbered(2)), json!([]));
        } else {
            assert_eq!(group(&self.app, self.kind, self.stem), self.edited, "a new group keeps the existing edits");
            let sibling = self.numbered(2);
            let mut expected = self.original.clone();
            match self.kind {
                Kind::Brushes => {
                    // Computed ABR tips get names from their diameters; two groups already own them.
                    expected[0]["name"] = json!("9 px Round 3");
                    expected[1]["name"] = json!("17 px Round 3");
                    expected[0]["group"] = json!(sibling);
                    expected[1]["group"] = json!(sibling);
                }
                Kind::Gradients => {
                    // Fire's renamed Ember leaves its base name to Unrelated; both groups still own a Tide.
                    expected[0]["name"] = json!(sibling);
                    expected[0]["items"][0]["name"] = json!("Ember 2");
                    expected[0]["items"][1]["name"] = json!("Tide 3");
                }
            }
            assert_eq!(group(&self.app, self.kind, &sibling), expected, "every file entry is imported once into the sibling");
            assert_eq!(group(&self.app, self.kind, &self.numbered(3)), json!([]));
        }
        let after = library(&self.app);
        let again = call(&mut self.app, &self.ctx, "ui.dialog.confirm", json!({"dialog":id}));
        assert_eq!(again["ok"], false, "the consumed answer cannot import twice");
        assert_eq!(library(&self.app), after);
    }
}

/// The default answer (Import as New Group), Replace and Cancel all use the dialog API.
#[test]
fn legitimate_preset_choices_use_the_dialog_api() {
    for kind in [Kind::Brushes, Kind::Gradients] {
        for choice in ["default", "replace", "cancel"] {
            let mut f = Fixture::new(kind);
            let id = f.open();
            match choice {
                "default" => {
                    let reply = call(&mut f.app, &f.ctx, "ui.dialog.confirm", json!({"dialog":id}));
                    assert_eq!(reply["ok"], true, "{reply}");
                    f.check_import(id, false);
                }
                "cancel" => {
                    let before = library(&f.app);
                    let reply = call(&mut f.app, &f.ctx, "ui.dialog.cancel", json!({"dialog":id}));
                    assert_eq!(reply["ok"], true, "{reply}");
                    assert_eq!(library(&f.app), before);
                    assert!(alerts::prompt_tagged::<PresetClash>(&f.app).is_none(), "Cancel closes the question");
                }
                _ => f.answer(id, choice),
            }
        }
    }
}

/// A file name over the group-name limit still asks on a second import: the question compares the
/// name the import stores, which is cut to the limit.
#[test]
fn a_file_name_over_the_group_limit_still_asks_on_reimport() {
    use craft_psd::abr::{LegacyBrush, LegacyTip, write_v12};
    let brush =
        LegacyBrush { name: String::new(), spacing: 25, anti_alias: true, tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 } };
    let bytes = write_v12(2, &[brush], true).unwrap();
    let name = format!("{}.abr", "筆".repeat(100));
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.open_bytes(&name, &bytes).unwrap();
    let group = "筆".repeat(85);
    assert_eq!(app.session.tools.presets.iter().filter(|p| !p.builtin && p.group == group).count(), 1);
    app.open_bytes(&name, &bytes).unwrap();
    assert!(alerts::prompt_tagged::<PresetClash>(&app).is_some(), "the import question opens");
}

/// A group stored under the full long name by an earlier version still opens the question.
#[test]
fn a_group_stored_under_the_full_long_name_still_asks() {
    use craft_psd::abr::{LegacyBrush, LegacyTip, write_v12};
    let brush =
        LegacyBrush { name: String::new(), spacing: 25, anti_alias: true, tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 } };
    let bytes = write_v12(2, &[brush], true).unwrap();
    let full = "筆".repeat(100);
    let name = format!("{full}.abr");
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.open_bytes(&name, &bytes).unwrap();
    let mut legacy = app.session.tools.presets.iter().find(|p| !p.builtin).cloned().unwrap();
    legacy.group = full.clone();
    legacy.name = "Legacy".into();
    std::sync::Arc::make_mut(&mut *app.session.tools.presets).retain(|p| p.builtin);
    std::sync::Arc::make_mut(&mut *app.session.tools.presets).push(legacy);
    app.open_bytes(&name, &bytes).unwrap();
    assert!(alerts::prompt_tagged::<PresetClash>(&app).is_some(), "the import question opens");
}

//! #28571: while the target refuses the Pencil's stored Behind or Clear and the bar shows Normal,
//! Shift+Alt+N changes nothing; another mode still replaces the stored one.

use serde_json::json;

use super::*;

fn key(app: &mut PhotocraftApp, shortcut: BlendShortcut) {
    assert!(fired(app, &test_fired(shortcut.into())));
}

fn shown(app: &PhotocraftApp) -> Option<Item> {
    brush_mode_menu::current(app, Tool::Pencil)
}

#[test]
fn the_normal_key_keeps_a_refused_mode_and_dissolve_replaces_it() {
    let normal = Some(Item::Blend(BlendMode::Normal));
    let undo = ("edit.undo", json!({}));
    // The commands to each refusing target from the pixel layer, and the one back.
    let targets = [
        (vec![("image.mode.indexedColor", json!({}))], undo.clone()),
        (vec![("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({"method": "threshold"}))], undo),
        (vec![("channel.new", json!({"name": "Alpha 1"}))], ("channel.target", json!({"channel": "composite"}))),
        (vec![("select.editInQuickMaskMode", json!({"on": true}))], ("select.editInQuickMaskMode", json!({"on": false}))),
    ];
    for (there, (back, back_params)) in targets {
        for (shortcut, stored) in [(BlendShortcut::Behind, Item::Behind), (BlendShortcut::Clear, Item::Clear)] {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
            app.run("layer.new.layer", json!({})).unwrap();
            app.ui.tool = Tool::Pencil;
            key(&mut app, shortcut);
            for (id, params) in &there {
                app.run(id, params.clone()).unwrap();
            }
            assert_eq!(shown(&app), normal, "{there:?} refuses {stored:?}");

            key(&mut app, BlendShortcut::Normal);
            app.run(back, back_params.clone()).unwrap();
            assert_eq!(shown(&app), Some(stored), "{there:?}: the stored mode is back");

            let (id, params) = there.last().unwrap();
            app.run(id, params.clone()).unwrap();
            key(&mut app, BlendShortcut::Dissolve);
            app.run(back, back_params.clone()).unwrap();
            assert_eq!(shown(&app), Some(Item::Blend(BlendMode::Dissolve)), "{there:?}: Dissolve replaces {stored:?}");

            // The pixel layer takes the stored mode, so there the key picks Normal.
            key(&mut app, shortcut);
            key(&mut app, BlendShortcut::Normal);
            assert_eq!(shown(&app), normal);
        }
    }
}

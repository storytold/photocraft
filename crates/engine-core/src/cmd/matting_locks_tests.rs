use super::*;

const COMMANDS: [&str; 4] = [
    "layer.matting.defringe",
    "layer.matting.removeBlackMatte",
    "layer.matting.removeWhiteMatte",
    "layer.matting.colorDecontaminate",
];

fn photo() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
    s.edit("edge", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 8, 16), &[0.2, 0.3, 0.4, 1.0]);
        surface.fill_rect(Rect::new(8, 0, 16, 16), &[0.7, 0.4, 0.3, 0.5]);
        Ok(())
    }).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s
}

fn target(s: &Session) -> &Layer {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap()
}

#[test]
fn matting_ignores_only_the_layers_own_locks() {
    for command in COMMANDS {
        let mut control = photo();
        control.execute(command, json!({})).unwrap();
        for lock in [json!({"all": true}), json!({"pixels": true})] {
            let mut s = photo();
            s.execute("layer.lockLayers", lock).unwrap();
            let locks = target(&s).locks;
            assert!(locks.all || locks.pixels);
            let steps = s.active().unwrap().history.past_len();
            s.execute(command, json!({})).unwrap();
            assert_eq!(target(&s).surface(), target(&control).surface(), "{command}");
            assert_eq!(target(&s).locks, locks);
            assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
            assert!(s.execute("image.adjustments.invert", json!({})).is_err());
        }
    }
}

#[test]
fn inherited_locks_and_generated_pixels_remain_protected() {
    for generated in [false, true] {
        let mut s = photo();
        let id = target(&s).id;
        let message = if generated {
            s.edit("variation", |doc, _| {
                let layer = doc.layer_mut(id).unwrap();
                let pixels = layer.surface().unwrap().clone();
                layer.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("edge", vec![pixels])));
                Ok(())
            }).unwrap();
            crate::generative_cmds::PAINT_REFUSAL
        } else {
            s.execute("layer.groupLayers", json!({})).unwrap();
            s.execute("layer.lockLayers", json!({"all": true})).unwrap();
            crate::layer_multi_cmds::reselect(&mut s, vec![id], Some(id));
            super::super::enabled::GROUP_LOCKED
        };
        let before = s.active().unwrap().doc.clone();
        for command in COMMANDS {
            let err = s.execute(command, json!({})).unwrap_err();
            assert!(err.to_string().contains(message), "{command}: {err}");
            assert_eq!(s.active().unwrap().doc, before);
        }
    }
}

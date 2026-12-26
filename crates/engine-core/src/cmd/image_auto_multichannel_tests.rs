use super::*;

fn bands(flat: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "depth": 8})).unwrap();
    crate::tests::fill_active(&mut s, None, "#504030");
    if !flat {
        crate::tests::fill_active(&mut s, Some(Rect::new(8, 0, 16, 8)), "#a08060");
    }
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

#[test]
fn auto_commands_stretch_the_targeted_inks_in_one_step() {
    for command in ["image.autoTone", "image.autoContrast"] {
        for single in [true, false] {
            let mut s = bands(false);
            if single {
                s.execute("channel.target", json!({"channel": 1})).unwrap();
            }
            let before = s.active().unwrap().doc.clone();
            let steps = s.active().unwrap().history.past_len();
            assert!(s.is_enabled(command));
            s.execute(command, json!({})).unwrap();
            let d = s.active().unwrap();
            assert_eq!(d.history.past_len(), steps + 1);
            assert_eq!(d.doc.layers, before.layers);
            for (index, channel) in d.doc.channels.iter().enumerate() {
                if single && index != 1 {
                    assert_eq!(channel.surface, before.channels[index].surface);
                } else {
                    assert_eq!(channel.surface.pixel(2, 2)[0], 1.0);
                    assert_eq!(channel.surface.pixel(12, 2)[0], 0.0);
                }
            }
            assert!(s.undo());
            assert_eq!(s.active().unwrap().doc, before);
        }
    }
}

#[test]
fn flat_inks_do_not_create_a_history_state() {
    let mut s = bands(true);
    let steps = s.active().unwrap().history.past_len();
    let before = s.active().unwrap().doc.clone();
    for command in ["image.autoTone", "image.autoContrast"] {
        s.execute(command, json!({})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), steps);
        assert_eq!(s.active().unwrap().doc, before);
    }
}

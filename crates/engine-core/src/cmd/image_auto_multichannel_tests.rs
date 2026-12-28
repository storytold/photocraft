use super::*;

fn bands(flat: bool) -> Session {
    bands_at(8, flat)
}

fn bands_at(depth: u32, flat: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "depth": depth})).unwrap();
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
                } else if !single && command == "image.autoContrast" {
                    let low = before.channels[index].surface.pixel(12, 2)[0];
                    let high = before.channels[index].surface.pixel(2, 2)[0];
                    let range = (207.0 - 95.0) / 255.0;
                    let mapped = |v: f32| (v - 95.0 / 255.0) / range;
                    assert!((channel.surface.pixel(12, 2)[0] - mapped(low)).abs() <= 1.0 / 255.0);
                    assert!((channel.surface.pixel(2, 2)[0] - mapped(high)).abs() <= 1.0 / 255.0);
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
    for depth in [8, 16, 32] {
        let mut s = bands_at(depth, true);
        let steps = s.active().unwrap().history.past_len();
        let before = s.active().unwrap().doc.clone();
        for command in ["image.autoTone", "image.autoContrast"] {
            s.execute(command, json!({})).unwrap();
            assert_eq!(s.active().unwrap().history.past_len(), steps, "{command} {depth}");
            assert_eq!(s.active().unwrap().doc, before, "{command} {depth}");
        }
    }
}

#[test]
fn auto_contrast_shares_one_native_range_within_a_byte_bin() {
    let mut s = bands_at(16, true);
    let level = |v: u16| f32::from(v) / 65535.0;
    // Left and right halves of the inks, all in byte bin 128; the third ink is flat.
    let inks = [[32800, 32900], [32850, 32950], [32875, 32875]];
    s.edit("setup", |doc, _| {
        for (channel, [left, right]) in doc.channels.iter_mut().zip(inks) {
            channel.surface.fill_rect(Rect::new(0, 0, 8, 8), &[level(left)]);
            channel.surface.fill_rect(Rect::new(8, 0, 16, 8), &[level(right)]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.autoContrast", json!({})).unwrap();
    let channels = &s.active().unwrap().doc.channels;
    for (channel, halves) in channels.iter().zip(inks) {
        for (x, v) in [2, 12].into_iter().zip(halves) {
            let mapped = (level(v) - level(32800)) / (level(32950) - level(32800));
            // The Levels table is coarse next to so narrow a range.
            assert!((channel.surface.pixel(x, 2)[0] - mapped).abs() <= 0.1, "{v}");
        }
    }
}

#[test]
fn explicit_color_indices_name_every_ink_at_every_depth() {
    for depth in [8, 16, 32] {
        for command in ["image.autoTone", "image.autoContrast"] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 16, "height": 8, "depth": depth})).unwrap();
            crate::tests::fill_active(&mut s, None, "#504030");
            crate::tests::fill_active(&mut s, Some(Rect::new(8, 0, 16, 8)), "#101010");
            s.execute("image.mode.cmyk", json!({})).unwrap();
            s.execute("image.mode.multichannel", json!({})).unwrap();
            let before = s.active().unwrap().doc.clone();
            let params = json!({"target":{"colors":[3]}});
            assert!(s.is_enabled_with(command, &params), "{command} {depth}");
            s.execute(command, params).unwrap();
            let channels = &s.active().unwrap().doc.channels;
            assert_eq!(channels.len(), 4);
            for (index, channel) in channels.iter().enumerate() {
                assert_eq!(channel.surface != before.channels[index].surface, index == 3, "{command} {depth} {index}");
            }
        }
    }
}

#[test]
fn explicit_color_indices_only_stretch_the_named_inks() {
    let mut s = bands(false);
    let before = s.active().unwrap().doc.clone();
    s.execute("image.autoTone", json!({"target":{"colors":[0, 2]}})).unwrap();
    let channels = &s.active().unwrap().doc.channels;
    assert_eq!(channels[1].surface, before.channels[1].surface);
    assert_ne!(channels[0].surface, before.channels[0].surface);
    assert_ne!(channels[2].surface, before.channels[2].surface);
}

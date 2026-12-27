//! #28028: a Levels smart filter saved with Auto holds a flag instead of values. The flags PhotoCraft can compute
//! become the Auto command, the others stay as the file has them, and all of them are written back.

use super::*;

/// The `Adjs` entry of a channel: its flags and, with `values`, input black and white.
fn entry(channel: &[u8; 4], flags: &[&str], values: Option<(i32, i32)>) -> Value {
    let reference = Value::Reference(vec![ReferenceItem::Enumerated {
        class: Class { name: UnicodeString::new_nul(""), class_id: Id::new("Chnl") },
        type_id: Id::new("Chnl"),
        value: Id::Code(*channel),
    }]);
    let mut d = Descriptor::new("LvlA").with("Chnl", reference);
    for flag in flags {
        d = d.with(flag, Value::Boolean(true));
    }
    if let Some((black, white)) = values {
        d = d.with("Inpt", Value::List(vec![Value::Integer(black), Value::Integer(white)])).with("Gmm ", Value::Double(1.0));
    }
    Value::Descriptor(d)
}

/// A Levels entry of a smart filter stack holding `entries`.
fn levels_item(entries: Vec<Value>) -> Descriptor {
    let f = SmartFilter {
        command: "image.adjustments.levels".into(),
        params: json!({"inBlack": 10, "inWhite": 200}),
        blend: BlendMode::Multiply,
        opacity: 0.5,
        visible: true,
    };
    let mut item = item_for_filter(&f).unwrap();
    set(&mut item, "Fltr", Value::Descriptor(Descriptor::new("Lvls").with("Adjs", Value::List(entries))));
    item
}

#[test]
fn the_two_auto_flags_photocraft_computes_load_as_the_auto_command() {
    for (flag, command) in [("autoContrast", "image.autoContrast"), ("auto", "image.autoTone")] {
        let item = levels_item(vec![entry(b"Cmps", &[flag], None)]);
        let f = filter_from_item(&item);
        assert_eq!((f.command.as_str(), &f.params), (command, &json!({})), "{flag}");
        assert_eq!((f.blend, f.opacity, f.visible), (BlendMode::Multiply, 0.5, true));
        assert_eq!(item_for_filter(&f).unwrap(), item, "{flag}: saving again writes the same entry");
        // Its other flags are off, which is the same as not there.
        let mut off = entry(b"Cmps", &[flag], None);
        if let Value::Descriptor(d) = &mut off {
            *d = d.clone().with("autoNeutrals", Value::Boolean(false));
        }
        assert_eq!(filter_from_item(&levels_item(vec![off])).command, command, "{flag}");
    }
}

#[test]
fn auto_flags_photocraft_cannot_compute_stay_as_the_file_has_them() {
    let combinations: [&[&str]; 8] = [
        &["autoMachineLearning", "autoFaces"],
        &["autoBlackWhite"],
        &["autoBlackWhite", "autoNeutrals"],
        &["auto", "autoNeutrals"],
        &["autoContrast", "autoNeutrals"],
        &["auto", "autoContrast"],
        &["autoNeutrals"],
        &["autoFaces"],
    ];
    for flags in combinations {
        let item = levels_item(vec![entry(b"Cmps", flags, None)]);
        let f = filter_from_item(&item);
        assert_eq!(f.command, UNSUPPORTED_FILTER, "{flags:?}");
        assert_eq!(f.params["name"], "Levels...", "a refusal can name the filter");
        assert_eq!(item_for_filter(&f).unwrap(), item, "{flags:?}");
    }
    // A flag on a single channel, or beside another channel's values, has no command either.
    for entries in [vec![entry(b"Rd  ", &["auto"], None)], vec![entry(b"Cmps", &["auto"], None), entry(b"Rd  ", &[], Some((20, 220)))]] {
        let item = levels_item(entries);
        let f = filter_from_item(&item);
        assert_eq!(f.command, UNSUPPORTED_FILTER);
        assert_eq!(item_for_filter(&f).unwrap(), item);
    }
}

/// The Auto command has no place for another key, so the filter that holds one is kept whole.
#[test]
fn an_auto_flag_beside_a_key_photocraft_does_not_know_stays_as_the_file_has_it() {
    for flag in ["auto", "autoContrast"] {
        let mut auto = entry(b"Cmps", &[flag], None);
        let Value::Descriptor(d) = &mut auto else { panic!("an entry is an object") };
        *d = d.clone().with("notKnownHere", Value::Double(0.5));
        let item = levels_item(vec![auto]);
        let f = filter_from_item(&item);
        assert_eq!(f.command, UNSUPPORTED_FILTER, "{flag}");
        assert_eq!(item_for_filter(&f).unwrap(), item, "{flag}: saving again writes the same entry");
    }
}

#[test]
fn levels_with_values_load_as_before() {
    let plain = filter_from_item(&levels_item(vec![entry(b"Cmps", &[], Some((12, 240))), entry(b"Grn ", &[], Some((5, 250)))]));
    assert_eq!(plain.command, "image.adjustments.levels");
    assert_eq!(plain.params, json!({"inBlack": 12, "inWhite": 240, "gamma": 1.0, "green": {"inBlack": 5, "inWhite": 250, "gamma": 1.0}}));
    // Values win over a flag that stands beside them: they are the result the file shows.
    let both = filter_from_item(&levels_item(vec![entry(b"Cmps", &["auto"], Some((12, 240)))]));
    assert_eq!((both.command.as_str(), &both.params), ("image.adjustments.levels", &json!({"inBlack": 12, "inWhite": 240, "gamma": 1.0})));
    // Neither flags nor values: nothing was set.
    let none = filter_from_item(&levels_item(vec![entry(b"Cmps", &[], None)]));
    assert_eq!((none.command.as_str(), &none.params), ("image.adjustments.levels", &json!({})));
}

#[test]
fn an_auto_filter_with_a_setting_the_file_cannot_hold_is_not_written() {
    let f = SmartFilter { command: "image.autoTone".into(), params: json!({"algorithm": "darkLight"}), blend: BlendMode::Normal, opacity: 1.0, visible: true };
    assert!(item_for_filter(&f).is_err());
}

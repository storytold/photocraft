//! #28978: an edited Vibrance layer is written to PSD as the reference application writes it: a key whose value is 0
//! (also one that becomes 0 once rounded to the stored integer) is left out, and the keys come in the order
//! `temperature`, `tint`, `useLegacy`, `vibrance`, `Strt`. A Use Legacy layer never gets a `useLegacy` key, so an
//! all-zero legacy layer is an empty descriptor. Every block reads back as written.

use super::*;

fn vdesc(d: Descriptor) -> Vec<u8> {
    VersionedDescriptor::new(d).to_bytes()
}

fn vibrance(vibrance: f32, saturation: f32, temperature: f32, tint: f32, use_legacy: bool) -> Adjustment {
    Adjustment::Vibrance { vibrance, saturation, temperature, tint, use_legacy }
}

/// The `vibA` block `adj` is written as.
fn block(adj: &Adjustment) -> Vec<u8> {
    let [(key, bytes)] = write(adj).try_into().unwrap_or_else(|w: Vec<_>| panic!("one block, got {}", w.len()));
    assert_eq!(&key, b"vibA");
    bytes
}

/// `adj` is written as `expected` and reads back as `adj`.
fn writes(adj: Adjustment, expected: Descriptor) {
    writes_as(adj.clone(), expected, adj);
}

/// `adj` is written as `expected` and reads back as `read`.
fn writes_as(adj: Adjustment, expected: Descriptor, read: Adjustment) {
    let bytes = block(&adj);
    assert_eq!(bytes, vdesc(expected), "{adj:?}");
    assert_eq!(parse(b"vibA", &bytes, None, Channels::Rgb), read, "reads back");
}

#[test]
fn the_measured_layers_are_written_as_the_reference_writes_them() {
    writes(
        vibrance(40.0, -20.0, 0.0, 0.0, false),
        Descriptor::new("null").with("useLegacy", Value::Boolean(false)).with("vibrance", Value::Integer(40)).with("Strt", Value::Integer(-20)),
    );
    writes(vibrance(40.0, -20.0, 0.0, 0.0, true), Descriptor::new("null").with("vibrance", Value::Integer(40)).with("Strt", Value::Integer(-20)));
    writes(
        vibrance(40.0, 0.0, 30.0, 0.0, false),
        Descriptor::new("null").with("temperature", Value::Integer(30)).with("useLegacy", Value::Boolean(false)).with("vibrance", Value::Integer(40)),
    );
    writes(vibrance(0.0, 0.0, 0.0, 0.0, false), Descriptor::new("null").with("useLegacy", Value::Boolean(false)));
}

#[test]
fn an_all_zero_legacy_layer_is_an_empty_descriptor() {
    writes(vibrance(0.0, 0.0, 0.0, 0.0, true), Descriptor::new("null"));
}

#[test]
fn a_value_that_rounds_to_zero_is_left_out() {
    writes_as(vibrance(0.4, -0.3, 0.2, -0.4, false), Descriptor::new("null").with("useLegacy", Value::Boolean(false)), vibrance(0.0, 0.0, 0.0, 0.0, false));
    writes(vibrance(0.0, 12.0, 0.0, 0.0, true), Descriptor::new("null").with("Strt", Value::Integer(12)));
}

#[test]
fn all_keys_come_in_the_reference_order() {
    writes(
        vibrance(20.0, -5.0, 60.0, -40.0, false),
        Descriptor::new("null")
            .with("temperature", Value::Integer(60))
            .with("tint", Value::Integer(-40))
            .with("useLegacy", Value::Boolean(false))
            .with("vibrance", Value::Integer(20))
            .with("Strt", Value::Integer(-5)),
    );
}

#[test]
fn a_nan_value_is_left_out_and_a_nan_descriptor_number_reads_as_zero() {
    writes_as(
        vibrance(f32::NAN, 12.0, f32::NAN, 0.0, false),
        Descriptor::new("null").with("useLegacy", Value::Boolean(false)).with("Strt", Value::Integer(12)),
        vibrance(0.0, 12.0, 0.0, 0.0, false),
    );
    let bytes = vdesc(Descriptor::new("null").with("vibrance", Value::Double(f64::NAN)).with("Strt", Value::Double(12.0)));
    assert_eq!(parse(b"vibA", &bytes, None, Channels::Rgb), vibrance(0.0, 12.0, 0.0, 0.0, true));
}

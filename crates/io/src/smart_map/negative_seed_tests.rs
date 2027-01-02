//! A render or Add Noise smart filter is written to PSD with the seed the renderer draws with (#29841, #27281).
use super::*;

/// The seed PSD stores for `command`, and the seed that file reads back with.
fn stored_and_reopened(command: &str, key: &str, params: J) -> (Option<i32>, J) {
    let filter = SmartFilter { command: command.into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true };
    let item = Descriptor::from_bytes(&item_for_filter(&filter).unwrap().to_bytes()).unwrap();
    let back = filter_from_item(&item);
    assert_eq!(back.command, command);
    (get_desc(&item, "Fltr").and_then(|f| int(f, key)), back.params["seed"].clone())
}

/// The renderer rounds a fraction and draws with the low 32 bits (engine `filters_ext::seed`);
/// the file keeps those bits, and a seed that is missing or not a number is 0.
#[test]
fn render_filters_keep_the_seed_the_renderer_draws() {
    for (command, key) in
        [("filter.render.fibers", "RndS"), ("filter.render.clouds", "FlRs"), ("filter.render.differenceClouds", "FlRs"), ("filter.noise.addNoise", "FlRs")]
    {
        for (seed, drawn) in [
            (json!(-1), u32::MAX),
            (json!(-123), 4_294_967_173),
            (json!(i32::MIN), 1 << 31),
            (json!(0), 0),
            (json!(7), 7),
            (json!(i32::MAX), 2_147_483_647),
            (json!(4_000_000_000_u32), 4_000_000_000),
            (json!(u32::MAX), u32::MAX),
            (json!(7.0), 7),
            (json!(-2.6), 4_294_967_293),
            // Add Noise draws with the largest `long` instead of the low bits.
            (json!((1_i64 << 32) + 5), if command == "filter.noise.addNoise" { 2_147_483_647 } else { 5 }),
            (json!("x"), 0),
        ] {
            assert_eq!(stored_and_reopened(command, key, json!({"seed": seed})), (Some(drawn as i32), json!(drawn)), "{command}, seed {seed}");
        }
        assert_eq!(stored_and_reopened(command, key, json!({})), (Some(0), json!(0)), "{command}, no seed");
    }
}

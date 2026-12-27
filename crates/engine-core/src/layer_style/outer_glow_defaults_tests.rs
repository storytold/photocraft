//! #14944: the Outer Glow page's factory values (Screen, 35 %, white, Softer, Spread 0, Size 7,
//! Linear, Anti-aliased off, Range 50).

use super::*;
use serde_json::json;

/// #14944: Layer > Layer Style > Outer Glow... on a layer without one starts from the reference
/// application's factory values. The dialog seeds a new instance from `effect_defaults`; the
/// command without params builds the same effect (`fresh_effects_match_the_dialog_factory_defaults`).
#[test]
fn a_new_outer_glow_starts_at_the_factory_values() {
    let d = effect_defaults("outerGlow");
    assert_eq!(d["blend"], json!("Screen"), "blend");
    assert_eq!(d["opacity"], json!(35), "opacity");
    assert_eq!(d["color"], json!("#ffffff"), "colour");
    assert_eq!(d["technique"], json!("softer"), "technique");
    assert_eq!(d["spread"], json!(0), "spread");
    assert_eq!(d["size"], json!(7), "size");
    assert_eq!(d["contour"], json!("Linear"), "contour");
    assert_eq!(d["antiAlias"], json!(false), "anti-aliased");
    assert_eq!(d["range"], json!(50), "range");
    assert_eq!(d["noise"], json!(0), "noise");
}

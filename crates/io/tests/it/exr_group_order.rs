//! EXR channel groups are listed in the order their prefixes first appear among a part's
//! channels, also when a prefix's first channel is not a colour channel.

use photocraft_io::exr_parts::{self, EntryKind};

use crate::exr_open_luminance_rgb_tests::exr;

#[test]
fn a_group_whose_first_channel_is_not_a_colour_keeps_its_place() {
    // In stored (sorted) order `x.0` of group `x` comes first, then every channel of `x.Aa`,
    // then the colour channels of `x`.
    let bytes =
        exr(&[("x.0", 1.0, 1.0), ("x.Aa.B", 0.1, 0.1), ("x.Aa.G", 0.2, 0.2), ("x.Aa.R", 0.3, 0.3), ("x.B", 0.4, 0.4), ("x.G", 0.5, 0.5), ("x.R", 0.6, 0.6)]);
    let groups: Vec<String> = exr_parts::entries(&bytes).unwrap().into_iter().filter(|e| e.kind == EntryKind::Group).map(|e| e.name).collect();
    assert_eq!(groups, ["x", "x.Aa"], "listed by each prefix's first channel");
}

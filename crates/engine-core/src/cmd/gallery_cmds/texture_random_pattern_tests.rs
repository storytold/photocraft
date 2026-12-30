//! #28862: five Texture filters draw a new random pattern on every run, as in the reference application.

use super::sketch_random_pattern_tests::{check_new_patterns, check_repeatable};
use super::*;

#[test]
fn craquelure_mosaic_tiles_patchwork_and_stained_glass_draw_a_new_pattern_on_every_run() {
    for filter in [GalleryFilter::Craquelure, GalleryFilter::MosaicTiles, GalleryFilter::Patchwork, GalleryFilter::StainedGlass] {
        check_new_patterns(filter, &json!({}));
    }
}

#[test]
fn every_type_of_grain_but_speckle_draws_a_new_pattern_on_every_run() {
    let kinds = GalleryFilter::Grain.params().into_iter().find(|p| p.key == "grainType").unwrap().kind;
    let GalleryParamKind::Choice(kinds) = kinds else { panic!("the types are choices") };
    assert_eq!(kinds.len(), 10);
    for kind in kinds {
        let params = json!({"grainType": kind});
        if kind == "speckle" { check_repeatable(GalleryFilter::Grain, &params) } else { check_new_patterns(GalleryFilter::Grain, &params) }
    }
}

#[test]
fn texturizer_stays_repeatable() {
    check_repeatable(GalleryFilter::Texturizer, &json!({}));
}

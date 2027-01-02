//! Extra built-in groups, appended in stable picker order.

use super::{Group, ShapePreset, parse};

mod advanced_arrows;
mod badges_and_banners;
mod buildings;
mod business;
mod decorations;
mod food_and_drinks;
mod frames_and_borders;
mod games;
mod geometry;
mod interface;
mod mathematical_symbols;
mod media;
mod outdoors;
mod social_and_communication;
mod stars_and_bursts;
mod technology;
mod tools;
mod transportation;
mod weather;

fn group(name: &str, entries: &[(&str, &str)]) -> Group<ShapePreset> {
    let items = entries.iter().filter_map(|&(name, source)| parse(source).ok().map(|path| ShapePreset { name: name.into(), path, id: None })).collect();
    Group::new(name, items)
}

type Entries = &'static [(&'static str, &'static str)];
const GROUPS: &[(&str, Entries)] = &[
    ("Geometry", geometry::SHAPES),
    ("Badges and Banners", badges_and_banners::SHAPES),
    ("Interface", interface::SHAPES),
    ("Media", media::SHAPES),
    ("Outdoors", outdoors::SHAPES),
    ("Games", games::SHAPES),
    ("Advanced Arrows", advanced_arrows::SHAPES),
    ("Social and Communication", social_and_communication::SHAPES),
    ("Weather", weather::SHAPES),
    ("Technology", technology::SHAPES),
    ("Transportation", transportation::SHAPES),
    ("Buildings", buildings::SHAPES),
    ("Food and Drinks", food_and_drinks::SHAPES),
    ("Decorations", decorations::SHAPES),
    ("Frames and Borders", frames_and_borders::SHAPES),
    ("Stars and Bursts", stars_and_bursts::SHAPES),
    ("Business", business::SHAPES),
    ("Tools", tools::SHAPES),
    ("Mathematical Symbols", mathematical_symbols::SHAPES),
];

pub(super) fn groups() -> Vec<Group<ShapePreset>> {
    GROUPS.iter().map(|&(name, entries)| group(name, entries)).collect()
}

/// Only checked on an actual name collision. Group indices change on moves
/// and reset, and a user library may reuse a built-in name.
pub(super) fn is_extra_preset(shape: &ShapePreset) -> bool {
    shape.id.is_none()
        && GROUPS.iter().flat_map(|&(_, entries)| entries).any(|&(name, src)| shape.name == name && parse(src).is_ok_and(|path| path == shape.path))
}

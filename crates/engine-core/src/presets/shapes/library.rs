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

pub(super) fn groups() -> Vec<Group<ShapePreset>> {
    vec![
        group("Geometry", geometry::SHAPES),
        group("Badges and Banners", badges_and_banners::SHAPES),
        group("Interface", interface::SHAPES),
        group("Media", media::SHAPES),
        group("Outdoors", outdoors::SHAPES),
        group("Games", games::SHAPES),
        group("Advanced Arrows", advanced_arrows::SHAPES),
        group("Social and Communication", social_and_communication::SHAPES),
        group("Weather", weather::SHAPES),
        group("Technology", technology::SHAPES),
        group("Transportation", transportation::SHAPES),
        group("Buildings", buildings::SHAPES),
        group("Food and Drinks", food_and_drinks::SHAPES),
        group("Decorations", decorations::SHAPES),
        group("Frames and Borders", frames_and_borders::SHAPES),
        group("Stars and Bursts", stars_and_bursts::SHAPES),
        group("Business", business::SHAPES),
        group("Tools", tools::SHAPES),
        group("Mathematical Symbols", mathematical_symbols::SHAPES),
    ]
}

//! Shared labels for asset-picker actions.

use std::borrow::Cow;

const APPEND_DEFAULT: [&str; 8] = [
    "Append Default Brushes…",
    "Append Default Gradients…",
    "Append Default Patterns…",
    "Append Default Swatches…",
    "Append Default Styles…",
    "Append Default Shapes…",
    "Append Default Tool Presets…",
    "Append Default Clone Sources…",
];
const SEARCH: [&str; 8] = [
    "Search Brushes",
    "Search Gradients",
    "Search Patterns",
    "Search Swatches",
    "Search Styles",
    "Search Shapes",
    "Search Tool Presets",
    "Search Clone Sources",
];
const IMPORT: [&str; 8] = [
    "Import Brushes…",
    "Import Gradients…",
    "Import Patterns…",
    "Import Swatches…",
    "Import Styles…",
    "Import Shapes…",
    "Import Tool Presets…",
    "Import Clone Sources…",
];
const EXPORT_SELECTED: [&str; 8] = [
    "Export Selected Brushes…",
    "Export Selected Gradients…",
    "Export Selected Patterns…",
    "Export Selected Swatches…",
    "Export Selected Styles…",
    "Export Selected Shapes…",
    "Export Selected Tool Presets…",
    "Export Selected Clone Sources…",
];
const EXPORT_ALL: [&str; 8] = [
    "Export Brushes…",
    "Export Gradients…",
    "Export Patterns…",
    "Export Swatches…",
    "Export Styles…",
    "Export Shapes…",
    "Export Tool Presets…",
    "Export Clone Sources…",
];
const NEW_PRESET: [&str; 8] = [
    "New Brush Preset…",
    "New Gradient Preset…",
    "New Pattern Preset…",
    "New Swatch Preset…",
    "New Style Preset…",
    "New Shape Preset…",
    "New Tool Preset…",
    "New Clone Source Preset…",
];
const NEW_PRESET_TITLE: [&str; 8] = [
    "New Brush Preset",
    "New Gradient Preset",
    "New Pattern Preset",
    "New Swatch Preset",
    "New Style Preset",
    "New Shape Preset",
    "New Tool Preset",
    "New Clone Source Preset",
];
const NEW_GROUP: [&str; 8] = [
    "New Brush Group…",
    "New Gradient Group…",
    "New Pattern Group…",
    "New Swatch Group…",
    "New Style Group…",
    "New Shape Group…",
    "New Tool Preset Group…",
    "New Clone Source Group…",
];
const RENAME_ONE: [&str; 8] =
    ["Rename Brush…", "Rename Gradient…", "Rename Pattern…", "Rename Swatch…", "Rename Style…", "Rename Shape…", "Rename Tool Preset…", "Rename Clone Source…"];
const RENAME_MANY: [&str; 8] = [
    "Rename Brushes…",
    "Rename Gradients…",
    "Rename Patterns…",
    "Rename Swatches…",
    "Rename Styles…",
    "Rename Shapes…",
    "Rename Tool Presets…",
    "Rename Clone Sources…",
];
const DELETE_ONE: [&str; 8] =
    ["Delete Brush…", "Delete Gradient…", "Delete Pattern…", "Delete Swatch…", "Delete Style…", "Delete Shape…", "Delete Tool Preset…", "Delete Clone Source…"];
const DELETE_MANY: [&str; 8] = [
    "Delete Brushes…",
    "Delete Gradients…",
    "Delete Patterns…",
    "Delete Swatches…",
    "Delete Styles…",
    "Delete Shapes…",
    "Delete Tool Presets…",
    "Delete Clone Sources…",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickerAsset {
    Brush,
    Gradient,
    Pattern,
    Swatch,
    Style,
    Shape,
    ToolPreset,
    CloneSource,
}

impl PickerAsset {
    pub(crate) fn from_panel(panel: &str) -> Option<Self> {
        Some(Self::from_kind(crate::pickers::kind::PickerKind::from_panel(panel)?))
    }

    pub(crate) fn from_kind(kind: crate::pickers::kind::PickerKind) -> Self {
        match kind {
            crate::pickers::kind::PickerKind::Brush => Self::Brush,
            crate::pickers::kind::PickerKind::Gradient => Self::Gradient,
            crate::pickers::kind::PickerKind::Pattern => Self::Pattern,
            crate::pickers::kind::PickerKind::Swatch => Self::Swatch,
            crate::pickers::kind::PickerKind::Style => Self::Style,
            crate::pickers::kind::PickerKind::Shape => Self::Shape,
            crate::pickers::kind::PickerKind::ToolPreset => Self::ToolPreset,
            crate::pickers::kind::PickerKind::CloneSource => Self::CloneSource,
        }
    }

    pub(crate) fn from_singular(singular: &str) -> Option<Self> {
        match singular {
            "brush" => Some(Self::Brush),
            "gradient" => Some(Self::Gradient),
            "pattern" => Some(Self::Pattern),
            "swatch" => Some(Self::Swatch),
            "style" => Some(Self::Style),
            "shape" => Some(Self::Shape),
            "tool preset" => Some(Self::ToolPreset),
            "clone source" => Some(Self::CloneSource),
            _ => None,
        }
    }

    pub(crate) fn display_singular(self) -> &'static str {
        crate::i18n::t(self.singular())
    }

    const fn index(self) -> usize {
        match self {
            Self::Brush => 0,
            Self::Gradient => 1,
            Self::Pattern => 2,
            Self::Swatch => 3,
            Self::Style => 4,
            Self::Shape => 5,
            Self::ToolPreset => 6,
            Self::CloneSource => 7,
        }
    }

    pub(crate) fn singular(self) -> &'static str {
        match self {
            Self::Brush => "Brush",
            Self::Gradient => "Gradient",
            Self::Pattern => "Pattern",
            Self::Swatch => "Swatch",
            Self::Style => "Style",
            Self::Shape => "Shape",
            Self::ToolPreset => "Tool Preset",
            Self::CloneSource => "Clone Source",
        }
    }

    pub(crate) fn plural(self) -> &'static str {
        match self {
            Self::Brush => "Brushes",
            Self::Gradient => "Gradients",
            Self::Pattern => "Patterns",
            Self::Swatch => "Swatches",
            Self::Style => "Styles",
            Self::Shape => "Shapes",
            Self::ToolPreset => "Tool Presets",
            Self::CloneSource => "Clone Sources",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Count {
    One,
    Many,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupAction {
    Rename(Count),
    Delete(Count),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickerAction {
    AppendDefault,
    Search,
    Import,
    ExportSelected,
    ExportAll,
    NewPreset,
    NewPresetTitle,
    NewGroup,
    Rename(Count),
    Delete(Count),
}

impl PickerAction {
    fn english(self, asset: PickerAsset) -> &'static str {
        let index = asset.index();
        match self {
            Self::AppendDefault => APPEND_DEFAULT[index],
            Self::Search => SEARCH[index],
            Self::Import => IMPORT[index],
            Self::ExportSelected => EXPORT_SELECTED[index],
            Self::ExportAll => EXPORT_ALL[index],
            Self::NewPreset => NEW_PRESET[index],
            Self::NewPresetTitle => NEW_PRESET_TITLE[index],
            Self::NewGroup => NEW_GROUP[index],
            Self::Rename(Count::One) => RENAME_ONE[index],
            Self::Rename(Count::Many) => RENAME_MANY[index],
            Self::Delete(Count::One) => DELETE_ONE[index],
            Self::Delete(Count::Many) => DELETE_MANY[index],
        }
    }

    fn template(self, asset: PickerAsset) -> Option<&'static str> {
        if matches!((self, asset), (Self::NewPreset | Self::NewPresetTitle, PickerAsset::ToolPreset)) {
            return None;
        }
        match self {
            Self::AppendDefault => Some("Append Default {assets}…"),
            Self::Search => Some("Search {assets}"),
            Self::Import => Some("Import {assets}…"),
            Self::ExportSelected => Some("Export Selected {assets}…"),
            Self::ExportAll => Some("Export {assets}…"),
            Self::NewPreset => Some("New {asset} Preset…"),
            Self::NewPresetTitle => Some("New {asset} Preset"),
            Self::NewGroup => Some("New {asset} Group…"),
            Self::Rename(_) => Some("Rename {asset}…"),
            Self::Delete(_) => Some("Delete {asset}…"),
        }
    }

    fn noun(self, asset: PickerAsset) -> &'static str {
        match self {
            Self::AppendDefault
            | Self::Search
            | Self::Import
            | Self::ExportSelected
            | Self::ExportAll
            | Self::Rename(Count::Many)
            | Self::Delete(Count::Many) => asset.plural(),
            _ => asset.singular(),
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::AppendDefault | Self::Search | Self::Import | Self::ExportSelected | Self::ExportAll => "assets",
            _ => "asset",
        }
    }
}

/// Resolve in order: complete per-asset translation, reusable template, English source.
/// When a loanword is identical to English, the template may be skipped; the full-string or
/// English fallback remains a valid complete label.
pub(crate) fn label(action: PickerAction, asset: PickerAsset) -> Cow<'static, str> {
    label_for_lang(crate::i18n::current(), action, asset)
}

pub(crate) fn group_label(action: GroupAction) -> Cow<'static, str> {
    group_label_for_lang(crate::i18n::current(), action)
}

fn group_label_for_lang(lang: crate::i18n::Lang, action: GroupAction) -> Cow<'static, str> {
    let (source, template_source, noun_source) = match action {
        GroupAction::Rename(Count::One) => ("Rename Group…", "Rename {asset}…", "Group"),
        GroupAction::Rename(Count::Many) => ("Rename Groups…", "Rename {asset}…", "Groups"),
        GroupAction::Delete(Count::One) => ("Delete Group…", "Delete {asset}…", "Group"),
        GroupAction::Delete(Count::Many) => ("Delete Groups…", "Delete {asset}…", "Groups"),
    };
    let full = crate::i18n::tr(lang, source);
    if full != source {
        return Cow::Owned(full.to_owned());
    }
    let template = crate::i18n::tr(lang, template_source);
    let noun = crate::i18n::tr(lang, noun_source);
    if template != template_source && noun != noun_source {
        return Cow::Owned(crate::i18n::fmt(template, &[("asset", noun)]));
    }
    Cow::Borrowed(source)
}

fn label_for_lang(lang: crate::i18n::Lang, action: PickerAction, asset: PickerAsset) -> Cow<'static, str> {
    let source = action.english(asset);
    let full = crate::i18n::tr(lang, source);
    if full != source {
        return Cow::Owned(full.to_owned());
    }

    if let Some(template_source) = action.template(asset) {
        let noun_source = action.noun(asset);
        let template = crate::i18n::tr(lang, template_source);
        let noun = crate::i18n::tr(lang, noun_source);
        if template != template_source && noun != noun_source {
            return Cow::Owned(crate::i18n::fmt(template, &[(action.placeholder(), noun)]));
        }
    }

    Cow::Borrowed(source)
}

pub(crate) struct MenuLabels {
    pub(crate) append: Cow<'static, str>,
    pub(crate) import: Cow<'static, str>,
    pub(crate) export_selected: Cow<'static, str>,
    pub(crate) export_all: Cow<'static, str>,
}

pub(crate) fn menu_labels(asset: PickerAsset) -> MenuLabels {
    MenuLabels {
        append: label(PickerAction::AppendDefault, asset),
        import: label(PickerAction::Import, asset),
        export_selected: label(PickerAction::ExportSelected, asset),
        export_all: label(PickerAction::ExportAll, asset),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSETS: [PickerAsset; 8] = [
        PickerAsset::Brush,
        PickerAsset::Gradient,
        PickerAsset::Pattern,
        PickerAsset::Swatch,
        PickerAsset::Style,
        PickerAsset::Shape,
        PickerAsset::ToolPreset,
        PickerAsset::CloneSource,
    ];

    const ACTIONS: [PickerAction; 12] = [
        PickerAction::AppendDefault,
        PickerAction::Search,
        PickerAction::Import,
        PickerAction::ExportSelected,
        PickerAction::ExportAll,
        PickerAction::NewPreset,
        PickerAction::NewPresetTitle,
        PickerAction::NewGroup,
        PickerAction::Rename(Count::One),
        PickerAction::Rename(Count::Many),
        PickerAction::Delete(Count::One),
        PickerAction::Delete(Count::Many),
    ];

    #[test]
    fn every_language_and_picker_label_combination_resolves_to_complete_text() {
        for lang in crate::i18n::Lang::all() {
            for action in ACTIONS {
                for asset in ASSETS {
                    let result = label_for_lang(lang, action, asset);
                    assert!(!result.trim().is_empty(), "{}: {action:?} {asset:?}", lang.code());
                    assert!(!result.contains('{'), "unresolved placeholder in {}: {result}", lang.code());
                    if let Some(template_source) = action.template(asset) {
                        let template = crate::i18n::tr(lang, template_source);
                        if template != template_source {
                            assert!(
                                template.contains(&format!("{{{}}}", action.placeholder())),
                                "{}: translated template lost its placeholder: {template}",
                                lang.code()
                            );
                        }
                    }
                }
            }
            for action in [GroupAction::Rename(Count::One), GroupAction::Rename(Count::Many), GroupAction::Delete(Count::One), GroupAction::Delete(Count::Many)]
            {
                let result = group_label_for_lang(lang, action);
                assert!(!result.trim().is_empty(), "{}: {action:?}", lang.code());
                assert!(!result.contains('{'), "unresolved placeholder in {}: {result}", lang.code());
                let template_source = match action {
                    GroupAction::Rename(_) => "Rename {asset}…",
                    GroupAction::Delete(_) => "Delete {asset}…",
                };
                let template = crate::i18n::tr(lang, template_source);
                if template != template_source {
                    assert!(template.contains("{asset}"), "{}: translated group template lost its placeholder: {template}", lang.code());
                }
            }
        }
    }

    #[test]
    fn german_full_strings_override_templates_for_compound_words() {
        let de = crate::i18n::Lang::from_code("de").unwrap();
        for action in ACTIONS {
            for asset in ASSETS {
                let source = action.english(asset);
                assert_ne!(label_for_lang(de, action, asset), source, "German label missing for {action:?} {asset:?}");
            }
        }
        assert_eq!(label_for_lang(de, PickerAction::NewGroup, PickerAsset::ToolPreset), "Neue Werkzeugvorgabengruppe…");
        assert_eq!(label_for_lang(de, PickerAction::NewGroup, PickerAsset::CloneSource), "Neue Klonquellengruppe…");
        assert_eq!(label_for_lang(de, PickerAction::NewPreset, PickerAsset::Gradient), "Neue Verlaufsvorgabe…");
        assert_eq!(label_for_lang(de, PickerAction::AppendDefault, PickerAsset::ToolPreset), "Standardwerkzeugvorgaben hinzufügen…");
        for (action, source) in [
            (GroupAction::Rename(Count::One), "Rename Group…"),
            (GroupAction::Rename(Count::Many), "Rename Groups…"),
            (GroupAction::Delete(Count::One), "Delete Group…"),
            (GroupAction::Delete(Count::Many), "Delete Groups…"),
        ] {
            assert_ne!(group_label_for_lang(de, action), source, "German group label missing: {source}");
        }
    }

    #[test]
    fn german_templates_fill_catalog_gaps_and_group_counts_are_explicit() {
        let de = crate::i18n::Lang::from_code("de").unwrap();
        assert_eq!(crate::i18n::tr(de, "Groups"), "Gruppen");
        assert_eq!(label_for_lang(de, PickerAction::Search, PickerAsset::Brush), "Pinsel suchen");
        assert_eq!(label_for_lang(de, PickerAction::Import, PickerAsset::Brush), "Pinsel importieren…");
        assert_eq!(group_label_for_lang(de, GroupAction::Delete(Count::Many)), "Gruppen löschen…");
        assert_eq!(group_label_for_lang(de, GroupAction::Rename(Count::One)), "Gruppe umbenennen…");
    }
}

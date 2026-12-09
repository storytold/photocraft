//! Generic browser policy shared by picker-specific adapters.

/// Domain policy selected by each panel caller for the shared generic picker executor.
#[derive(Clone, Copy)]
pub(crate) enum GenericBrowserAdapter {
    Gradients,
    Patterns,
    Styles,
    Shapes,
    Swatches,
    ToolPresets,
    OtherPresets,
}

#[derive(Clone, Copy)]
pub(crate) enum GenericGroupAction {
    Rename,
    Delete,
    Create,
}

impl GenericBrowserAdapter {
    fn is_swatches(self) -> bool {
        matches!(self, Self::Swatches)
    }

    pub(crate) fn creation_group(self, destination: Option<String>, selected: Option<String>) -> Option<String> {
        if self.is_swatches() { destination.or(selected) } else { destination }
    }

    pub(crate) fn empty_library(self, app: &crate::PhotocraftApp) -> bool {
        self.is_swatches() && app.session.presets.swatches.iter().all(|group| group.items.is_empty())
    }

    pub(crate) fn rename_item_command(self, edit: &str, group: &str, key: &str, name: &str) -> (String, serde_json::Value) {
        if self.is_swatches() {
            ("swatches.rename".into(), serde_json::json!({"swatch":key, "name":name}))
        } else {
            (edit.into(), serde_json::json!({"action":"rename", "preset":key, "group":group, "name":name}))
        }
    }

    pub(crate) fn delete_item_command(self, edit: &str, group: &str, key: &str) -> (String, serde_json::Value) {
        if self.is_swatches() {
            ("swatches.delete".into(), serde_json::json!({"swatch":key}))
        } else {
            (edit.into(), serde_json::json!({"action":"delete", "preset":key, "group":group}))
        }
    }

    pub(crate) fn move_item_command(self, edit: &str, key: &str, group: Option<&str>, destination: &str, index: Option<usize>) -> (String, serde_json::Value) {
        let mut params = if self.is_swatches() {
            serde_json::json!({"swatch":key, "to":destination})
        } else {
            serde_json::json!({"action":"move", "preset":key, "to":destination})
        };
        if let Some(group) = group {
            params["group"] = serde_json::json!(group);
        }
        if let Some(index) = index {
            params[if self.is_swatches() { "position" } else { "index" }] = serde_json::json!(index);
        }
        (if self.is_swatches() { "swatches.move".into() } else { edit.into() }, params)
    }

    pub(crate) fn new_item_command(
        self,
        prefix: &str,
        mut params: serde_json::Value,
        swatches_empty: bool,
        group: Option<&str>,
        index: Option<usize>,
    ) -> (String, serde_json::Value) {
        if self.is_swatches() {
            if swatches_empty {
                let name = params.get("name").cloned().unwrap_or_else(|| serde_json::json!("Swatch 1"));
                params = serde_json::json!({"name":name, "color":{"model":"rgb", "values":[255,0,0]}});
            }
            if let Some(group) = group {
                params["group"] = serde_json::json!(group);
            }
            if let Some(index) = index {
                params["index"] = serde_json::json!(index);
            }
            ("swatches.add".into(), params)
        } else {
            if let Some(group) = group {
                params["group"] = serde_json::json!(group);
            }
            (format!("{prefix}.new"), params)
        }
    }

    pub(crate) fn moves_created_item(self) -> bool {
        !self.is_swatches()
    }

    pub(crate) fn move_created_item_command(self, edit: &str, key: &str, group: &str, index: usize) -> Option<(String, serde_json::Value)> {
        self.moves_created_item().then(|| self.move_item_command(edit, key, Some(group), group, Some(index)))
    }
    pub(crate) fn renames_created_item(self) -> bool {
        !matches!(self, Self::Patterns)
    }
    pub(crate) fn renames_item_identity(self) -> bool {
        !matches!(self, Self::Patterns)
    }
    pub(crate) fn deletes_item_by_group(self) -> bool {
        self.is_swatches()
    }
    pub(crate) fn append_default_command(self, prefix: &str) -> Option<(String, serde_json::Value)> {
        matches!(self, Self::Styles | Self::Shapes).then(|| (format!("{prefix}.reset"), serde_json::json!({"append":true})))
    }

    pub(crate) fn group_names(self, app: &crate::PhotocraftApp) -> Vec<String> {
        match self {
            Self::Gradients => app.session.presets.gradients.iter().map(|g| g.name.clone()).filter(|n| n != "__photocraft_root_items__").collect(),
            Self::Patterns => app.session.presets.pattern_groups.iter().map(|g| g.name.clone()).collect(),
            Self::Styles => app.session.presets.styles.iter().map(|g| g.name.clone()).collect(),
            Self::Shapes => app.session.presets.shapes.iter().map(|g| g.name.clone()).collect(),
            Self::Swatches => app.session.presets.swatches.iter().map(|g| g.name.clone()).collect(),
            Self::ToolPresets => Vec::new(),
            Self::OtherPresets => Vec::new(),
        }
    }

    pub(crate) fn group_item_keys(self, app: &crate::PhotocraftApp, group: &str) -> Vec<String> {
        match self {
            Self::Gradients => {
                app.session.presets.gradients.iter().find(|g| g.name == group).map(|g| g.items.iter().map(|i| i.name.clone()).collect()).unwrap_or_default()
            }
            Self::Patterns => app.session.presets.pattern_groups.iter().find(|g| g.name == group).map(|g| g.items.clone()).unwrap_or_default(),
            Self::Styles => {
                app.session.presets.styles.iter().find(|g| g.name == group).map(|g| g.items.iter().map(|i| i.name.clone()).collect()).unwrap_or_default()
            }
            Self::Shapes => {
                app.session.presets.shapes.iter().find(|g| g.name == group).map(|g| g.items.iter().map(|i| i.name.clone()).collect()).unwrap_or_default()
            }
            Self::Swatches => {
                app.session.presets.swatches.iter().find(|g| g.name == group).map(|g| g.items.iter().map(|i| i.name.clone()).collect()).unwrap_or_default()
            }
            Self::ToolPresets if group.is_empty() => app.session.presets.tool_presets.iter().map(|p| p.name.clone()).collect(),
            Self::ToolPresets => Vec::new(),
            Self::OtherPresets => Vec::new(),
        }
    }

    pub(crate) fn root_item_group(self, app: &crate::PhotocraftApp) -> Option<String> {
        if matches!(self, Self::Gradients) {
            Some("__photocraft_root_items__".into())
        } else if matches!(self, Self::ToolPresets | Self::OtherPresets) {
            None
        } else {
            self.group_names(app).into_iter().next()
        }
    }
    pub(crate) fn root_item_keys(self, app: &crate::PhotocraftApp) -> Vec<String> {
        if matches!(self, Self::Gradients) {
            app.session
                .presets
                .gradients
                .iter()
                .find(|g| g.name == "__photocraft_root_items__")
                .map(|g| g.items.iter().map(|i| i.name.clone()).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    }
    pub(crate) fn has_hidden_root_group(self) -> bool {
        matches!(self, Self::Gradients)
    }
    pub(crate) fn item_group(self, app: &crate::PhotocraftApp, key: &str) -> Option<String> {
        if matches!(self, Self::ToolPresets) {
            return app.session.presets.tool_presets.iter().any(|preset| preset.name == key).then(String::new);
        }
        self.group_names(app).into_iter().find(|g| self.group_item_keys(app, g).iter().any(|k| k == key))
    }
    pub(crate) fn item_index(self, app: &crate::PhotocraftApp, group: &str, key: &str) -> Option<usize> {
        self.group_item_keys(app, group).iter().position(|k| k == key)
    }
    pub(crate) fn group_len(self, app: &crate::PhotocraftApp, group: &str) -> usize {
        self.group_item_keys(app, group).len()
    }

    pub(crate) fn group_command(self, edit: &str, action: GenericGroupAction, group: Option<&str>, name: Option<&str>) -> (String, serde_json::Value) {
        match self {
            Self::Swatches => super::swatches::generic_group_command(action, group, name),
            _ => {
                let action = match action {
                    GenericGroupAction::Rename => "renameGroup",
                    GenericGroupAction::Delete => "deleteGroup",
                    GenericGroupAction::Create => "newGroup",
                };
                let mut params = serde_json::json!({"action": action});
                if let Some(group) = group {
                    params["group"] = serde_json::json!(group);
                }
                if let Some(name) = name {
                    params["name"] = serde_json::json!(name);
                }
                (edit.to_owned(), params)
            }
        }
    }
}

#[cfg(test)]
mod generic_action_tests {
    use super::{GenericBrowserAdapter, GenericGroupAction};
    use serde_json::json;

    #[test]
    fn group_command_contracts_are_explicit_for_swatches_and_presets() {
        let swatches = GenericBrowserAdapter::Swatches;
        assert_eq!(
            swatches.group_command("ignored", GenericGroupAction::Create, None, Some("Palette")),
            ("swatches.newGroup".into(), json!({"name":"Palette"}))
        );
        assert_eq!(
            swatches.group_command("ignored", GenericGroupAction::Rename, Some("Old"), Some("New")),
            ("swatches.renameGroup".into(), json!({"group":"Old", "name":"New"}))
        );
        assert_eq!(swatches.group_command("ignored", GenericGroupAction::Delete, Some("Old"), None), ("swatches.deleteGroup".into(), json!({"group":"Old"})));

        let presets = GenericBrowserAdapter::Gradients;
        assert_eq!(
            presets.group_command("gradient.presets.edit", GenericGroupAction::Create, None, Some("Palette")),
            ("gradient.presets.edit".into(), json!({"action":"newGroup", "name":"Palette"}))
        );
        assert_eq!(
            presets.group_command("gradient.presets.edit", GenericGroupAction::Rename, Some("Old"), Some("New")),
            ("gradient.presets.edit".into(), json!({"action":"renameGroup", "group":"Old", "name":"New"}))
        );
        assert_eq!(
            presets.group_command("gradient.presets.edit", GenericGroupAction::Delete, Some("Old"), None),
            ("gradient.presets.edit".into(), json!({"action":"deleteGroup", "group":"Old"}))
        );
    }

    #[test]
    fn item_command_contracts_keep_domain_payloads_and_identity_policies() {
        let swatches = GenericBrowserAdapter::Swatches;
        assert_eq!(swatches.rename_item_command("unused", "Dark", "Ink", "Night"), ("swatches.rename".into(), json!({"swatch":"Ink", "name":"Night"})));
        assert_eq!(swatches.delete_item_command("unused", "Dark", "Ink"), ("swatches.delete".into(), json!({"swatch":"Ink"})));
        assert_eq!(
            swatches.move_item_command("unused", "Ink", Some("Dark"), "Light", Some(3)),
            ("swatches.move".into(), json!({"swatch":"Ink", "group":"Dark", "to":"Light", "position":3}))
        );
        assert!(swatches.deletes_item_by_group());

        let patterns = GenericBrowserAdapter::Patterns;
        assert_eq!(
            patterns.rename_item_command("pattern.presets.edit", "Textures", "pattern-id", "Paper"),
            ("pattern.presets.edit".into(), json!({"action":"rename", "preset":"pattern-id", "group":"Textures", "name":"Paper"}))
        );
        assert!(!patterns.renames_item_identity());
        assert!(!patterns.renames_created_item());

        let gradients = GenericBrowserAdapter::Gradients;
        assert_eq!(
            gradients.delete_item_command("gradient.presets.edit", "Basics", "Sunset"),
            ("gradient.presets.edit".into(), json!({"action":"delete", "preset":"Sunset", "group":"Basics"}))
        );
        assert_eq!(
            gradients.move_item_command("gradient.presets.edit", "Sunset", Some("Basics"), "Favorites", Some(2)),
            ("gradient.presets.edit".into(), json!({"action":"move", "preset":"Sunset", "group":"Basics", "to":"Favorites", "index":2}))
        );
        assert_eq!(
            gradients.move_created_item_command("gradient.presets.edit", "New", "Basics", 2),
            Some(("gradient.presets.edit".into(), json!({"action":"move", "preset":"New", "group":"Basics", "to":"Basics", "index":2})))
        );
        assert_eq!(swatches.move_created_item_command("unused", "New", "Basics", 2), None);
        assert_eq!(GenericBrowserAdapter::Styles.append_default_command("style.presets"), Some(("style.presets.reset".into(), json!({"append":true}))));
        assert_eq!(GenericBrowserAdapter::Shapes.append_default_command("shape.presets"), Some(("shape.presets.reset".into(), json!({"append":true}))));
        assert_eq!(GenericBrowserAdapter::Gradients.append_default_command("gradient.presets"), None);
    }

    #[test]
    fn swatch_creation_keeps_empty_library_default_and_insertion_index_in_adapter() {
        let adapter = GenericBrowserAdapter::Swatches;
        assert_eq!(
            adapter.new_item_command("swatches", json!({"name":"Named"}), true, Some("Dark"), Some(4)),
            ("swatches.add".into(), json!({"name":"Named", "color":{"model":"rgb", "values":[255,0,0]}, "group":"Dark", "index":4}))
        );
        assert_eq!(
            adapter.new_item_command("swatches", json!({}), true, None, None),
            ("swatches.add".into(), json!({"name":"Swatch 1", "color":{"model":"rgb", "values":[255,0,0]}}))
        );
        assert!(!adapter.moves_created_item());
        assert!(GenericBrowserAdapter::Gradients.moves_created_item());
        assert_eq!(adapter.creation_group(None, Some("Dark".into())).as_deref(), Some("Dark"));
        assert_eq!(GenericBrowserAdapter::Gradients.creation_group(None, Some("Dark".into())), None);
    }
}

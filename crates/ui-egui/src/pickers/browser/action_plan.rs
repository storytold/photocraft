//! Internal command plan shared by browser action preparation and execution.

/// A domain command prepared independently from the picker-state change it enables.
pub(super) struct PreparedCommand {
    pub(super) id: Option<String>,
    pub(super) params: serde_json::Value,
    pub(super) transition: Option<super::action_transitions::PickerTransition>,
    pub(super) after: Option<PreparedAfterCommand>,
    pub(super) failure_remaining_targets: Option<Vec<super::selection::SelectionTarget>>,
}

pub(super) struct PreparedAction {
    pub(super) commands: Vec<PreparedCommand>,
    pub(super) clear_deleted_group_selection: Option<Vec<String>>,
}

pub(super) enum PreparedAfterCommand {
    CreatedItem {
        adapter: crate::pickers::adapters::GenericBrowserAdapter,
        prefix: String,
        destination_group: Option<String>,
        destination_folder: Vec<String>,
        insertion_index: Option<usize>,
        insertion_anchor: Option<(String, String, Vec<String>)>,
        root_destination: bool,
        selected_root_item: bool,
    },
    CreatedGroup {
        adapter: crate::pickers::adapters::GenericBrowserAdapter,
        prefix: String,
        selection: super::selection::BrowserSelection,
    },
}

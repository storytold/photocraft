//! Shared asset-browser implementation and picker-browser infrastructure.

pub(crate) mod action_plan;
#[cfg(test)]
mod action_tests;
pub(crate) mod action_transitions;
pub(crate) mod asset_browser;
pub(crate) mod browser_actions;
pub(crate) mod browser_interaction;
pub(crate) mod context_menu;
pub(crate) mod data;
pub(crate) mod dragging;
pub(crate) mod dragging_model;
pub(crate) mod group_creation;
pub(crate) mod groups;
pub(crate) mod hierarchy;
pub(crate) mod hierarchy_actions;
pub(crate) mod hierarchy_model;
pub(crate) mod hierarchy_utils;
pub(crate) mod identity;
pub(crate) mod inline_rename;
pub(crate) mod items;
pub(crate) mod labels;
pub(crate) mod panel_menu;
pub(crate) mod path_identity_model;
pub(crate) mod popup_dialogs;
pub(crate) mod projection;
pub(crate) mod render_layout;
pub(crate) mod selection;
pub(crate) mod selection_operations;

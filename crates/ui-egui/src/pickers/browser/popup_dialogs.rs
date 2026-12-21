//! Shared picker dialogs for delete confirmation and group creation.

use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::dialog::Dialog;
use craft::ui::sections::{DialogRole, FooterButton};
use craft::ui::text::TextField;

use crate::pickers::browser::asset_browser::{BrowserAction, GroupView, ItemPaintState, PaintItem};

const PENDING: &str = "picker-delete-confirmation";
const NEW_GROUP: &str = "picker-new-group-dialog";
const NEW_PRESET: &str = "picker-new-preset-dialog";
const RENAME_GROUP: &str = "picker-rename-group-dialog";
const RENAME_CARD: &str = "picker-rename-card-dialog";
const RENAME_HEADERS_AFTER_ITEMS: &str = "picker-rename-headers-after-items";
const RENAME_TARGET: &str = "target";
const RENAME_QUEUE: &str = "queue";

/// Queue the shared New Group dialog from a picker panel menu.
pub(crate) fn request_new_group(ctx: &egui::Context, panel: &str) {
    let request_id = egui::Id::unique((NEW_GROUP, panel));
    ctx.data_mut(|data| {
        // Recompute the suggested unique name each time dialog opens. Keeping a temp name
        // across requests can show a stale or already-used group name after library changes.
        data.remove::<String>(request_id.with("name"));
        data.insert_temp(request_id, true);
    });
}

/// Queue the shared New Preset name dialog for a picker that creates its item through the
/// generic browser action pipeline.
pub(crate) fn request_new_preset(ctx: &egui::Context, panel: &str) {
    let request_id = egui::Id::unique((NEW_PRESET, panel));
    ctx.data_mut(|data| {
        data.insert_temp(request_id, true);
        data.insert_temp(
            request_id.with("name"),
            crate::pickers::browser::labels::PickerAsset::from_panel(panel)
                .map(crate::pickers::browser::labels::PickerAsset::display_singular)
                .unwrap_or("Custom")
                .to_owned(),
        );
    });
}

/// Show the shared New Preset dialog. The returned action is dispatched by the owning adapter,
/// which retains its own domain-specific creation parameters and insertion policy.
pub(crate) fn show_new_preset_dialog(ui: &mut egui::Ui, panel: &str, actions: &mut Vec<BrowserAction>) {
    let ctx = ui.ctx().clone();
    let request_id = egui::Id::unique((NEW_PRESET, panel));
    if actions.iter().any(|action| matches!(action, BrowserAction::New)) {
        actions.retain(|action| !matches!(action, BrowserAction::New));
        if !ctx.data(|data| data.get_temp::<bool>(request_id).unwrap_or(false)) {
            request_new_preset(&ctx, panel);
        }
    }
    if !ctx.data(|data| data.get_temp::<bool>(request_id).unwrap_or(false)) {
        return;
    }
    let name_id = request_id.with("name");
    let mut name = ctx.data(|data| data.get_temp::<String>(name_id)).unwrap_or_else(|| "Custom".to_owned());
    let mut decision = None;
    let title = super::labels::PickerAsset::from_panel(panel)
        .map(|asset| super::labels::label(super::labels::PickerAction::NewPresetTitle, asset))
        .unwrap_or_else(|| "New Preset".into());
    show_group_name_editor(ui, request_id.with(("dialog", ui.scope_id())), &title, &mut name, &mut decision);
    match decision {
        Some(true) if !name.trim().is_empty() => {
            actions.push(BrowserAction::NewNamed(name.trim().to_owned()));
            clear_group_name_dialog(&ctx, request_id, name_id);
        }
        Some(false) => clear_group_name_dialog(&ctx, request_id, name_id),
        _ => {
            ctx.data_mut(|data| data.insert_temp(name_id, name));
        }
    }
}

/// Queue one unified selection rename for the shared card/header workflow.
pub(crate) fn request_rename_selection(ctx: &egui::Context, panel: &str, action: BrowserAction) {
    let request_id = egui::Id::unique((RENAME_CARD, panel, "request"));
    ctx.data_mut(|data| {
        data.insert_temp(request_id, Some(action));
        data.insert_temp(request_id.with("defer"), true);
    });
}

/// Queue a selection deletion for the browser's shared confirmation layer. The panel command
/// only records the request; `confirm_deletions` renders and resolves it on the next browser pass.
pub(crate) fn request_delete_selection(ctx: &egui::Context, panel: &str, actions: Vec<BrowserAction>) {
    let id = egui::Id::unique((PENDING, panel));
    ctx.data_mut(|data| data.insert_temp(id, actions));
}

/// Turn New Group browser actions into a named group creation only after the dialog is accepted.
pub(crate) fn show_new_group_dialog(ui: &mut egui::Ui, panel: &str, groups: &[GroupView], actions: &mut Vec<BrowserAction>) {
    let ctx = ui.ctx().clone();
    let request_id = egui::Id::unique((NEW_GROUP, panel));
    if actions.iter().any(|action| matches!(action, BrowserAction::NewGroup)) {
        actions.retain(|action| !matches!(action, BrowserAction::NewGroup));
        request_new_group(&ctx, panel);
    }
    if !ctx.data(|data| data.get_temp::<bool>(request_id).unwrap_or(false)) {
        return;
    }

    let name_id = request_id.with("name");
    let suggested_name = suggested_group_name(crate::i18n::current(), groups);
    let mut name = ctx.data(|data| data.get_temp::<String>(name_id)).unwrap_or_else(|| suggested_name.clone());
    let mut decision = None;
    show_group_name_editor(ui, request_id.with(("dialog", ui.scope_id())), tl!("Group Name"), &mut name, &mut decision);

    match decision {
        Some(true) if !name.trim().is_empty() => {
            actions.push(BrowserAction::CreateGroup(name.trim().to_owned()));
            clear_group_name_dialog(&ctx, request_id, name_id);
        }
        Some(false) => {
            clear_group_name_dialog(&ctx, request_id, name_id);
        }
        _ => {
            ctx.data_mut(|data| data.insert_temp(name_id, name));
        }
    }
}

/// Render the Rename Group dialogue and translate accepted names into rename actions.
fn show_next_group_rename(ui: &mut egui::Ui, panel: &str, groups: &[GroupView], actions: &mut Vec<BrowserAction>) {
    let ctx = ui.ctx().clone();
    let request_id = egui::Id::unique((RENAME_GROUP, panel));
    let defer = ctx.data_mut(|data| data.remove_temp::<bool>(request_id.with("defer")).unwrap_or(false));
    let queued =
        if defer { None } else { ctx.data_mut(|data| data.remove_temp::<Option<BrowserAction>>(egui::Id::unique((RENAME_GROUP, panel, "request")))).flatten() };
    if let Some(BrowserAction::BeginRenameSelection { targets }) = queued {
        let mut headers = targets.into_iter();
        let (first, remaining) = (headers.next(), headers.collect::<Vec<_>>());
        if let Some(first) = first {
            ctx.data_mut(|data| {
                let name = match &first {
                    super::selection::SelectionTarget::Group(group) => {
                        groups.iter().find(|view| &view.name == group).map(|view| view.display_label().to_owned()).unwrap_or_else(|| group.clone())
                    }
                    super::selection::SelectionTarget::Folder { path, .. } => path.last().cloned().unwrap_or_default(),
                    super::selection::SelectionTarget::Item { .. } => String::new(),
                };
                data.insert_temp(request_id.with(RENAME_TARGET), first.clone());
                data.insert_temp(request_id.with(RENAME_QUEUE), remaining);
                data.insert_temp(request_id.with("name"), name);
                data.insert_temp(request_id, true);
            });
        }
    }
    if !ctx.data(|data| data.get_temp::<bool>(request_id).unwrap_or(false)) {
        return;
    }

    let name_id = request_id.with("name");
    let target = ctx.data(|data| data.get_temp::<super::selection::SelectionTarget>(request_id.with(RENAME_TARGET)));
    let Some(target) = target else { return };
    let target_name = match &target {
        super::selection::SelectionTarget::Group(group) => {
            groups.iter().find(|view| &view.name == group).map(|view| view.display_label().to_owned()).unwrap_or_else(|| group.clone())
        }
        super::selection::SelectionTarget::Folder { path, .. } => path.last().cloned().unwrap_or_default(),
        super::selection::SelectionTarget::Item { .. } => return,
    };
    let mut name = ctx.data(|data| data.get_temp::<String>(name_id)).unwrap_or_else(|| target_name.clone());
    let mut decision = None;
    let title = if matches!(&target, super::selection::SelectionTarget::Folder { .. }) { tl!("Rename Folder") } else { tl!("Rename Group") };
    show_group_name_editor(ui, request_id.with(("dialog", ui.scope_id(), format!("{target:?}"))), title, &mut name, &mut decision);

    match decision {
        Some(true) if !name.trim().is_empty() => {
            actions.push(match target {
                super::selection::SelectionTarget::Group(group) => BrowserAction::RenameGroup(group, name.trim().to_owned()),
                super::selection::SelectionTarget::Folder { group, path } => {
                    BrowserAction::RenameNestedGroup { group, group_path: path, text: name.trim().to_owned() }
                }
                super::selection::SelectionTarget::Item { .. } => return,
            });
            advance_group_rename(&ctx, request_id, name_id, true, groups);
        }
        Some(false) => advance_group_rename(&ctx, request_id, name_id, false, groups),
        _ => {
            ctx.data_mut(|data| data.insert_temp(name_id, name));
        }
    }
}

/// Render the card rename popup, including the adapter's real preset preview in its first column.
fn show_next_item_rename(
    ui: &mut egui::Ui,
    panel: &str,
    groups: &[GroupView],
    actions: &mut Vec<BrowserAction>,
    paint_item: &mut PaintItem<'_>,
    tiny_thumbnail_border: bool,
) {
    let ctx = ui.ctx().clone();
    let request_id = egui::Id::unique((RENAME_CARD, panel, "request"));
    let defer = ctx.data_mut(|data| data.remove_temp::<bool>(request_id.with("defer")).unwrap_or(false));
    let queued = if defer { None } else { ctx.data_mut(|data| data.remove_temp::<Option<BrowserAction>>(request_id)).flatten() };
    let action = if defer {
        None
    } else {
        queued.or_else(|| actions.iter().position(|action| matches!(action, BrowserAction::BeginRenameSelection { .. })).map(|index| actions.remove(index)))
    };
    if let Some(BrowserAction::BeginRenameSelection { targets }) = action {
        let headers = targets.iter().filter(|target| !matches!(target, super::selection::SelectionTarget::Item { .. })).cloned().collect::<Vec<_>>();
        let mut items = targets.into_iter().filter_map(|target| match target {
            super::selection::SelectionTarget::Item { group, path, key } => groups
                .iter()
                .find(|view| view.name == group)
                .and_then(|view| view.items.iter().find(|item| item.key == key && item.group_path == path))
                .map(|item| (group, item.clone())),
            super::selection::SelectionTarget::Group(_) | super::selection::SelectionTarget::Folder { .. } => None,
        });
        if let Some((group, item)) = items.next() {
            let copy = ctx.data(|data| data.get_temp::<bool>(request_id.with("copy")).unwrap_or(false));
            let name = if copy { next_copy_name(&item.name, groups) } else { item.name.clone() };
            ctx.data_mut(|data| {
                if !headers.is_empty() {
                    data.insert_temp(egui::Id::unique((RENAME_HEADERS_AFTER_ITEMS, panel)), headers);
                }
                data.insert_temp(request_id.with("targets"), items.collect::<Vec<_>>());
                data.insert_temp(request_id.with("group"), group);
                data.insert_temp(request_id.with("item"), item);
                data.insert_temp(request_id.with("name"), name);
                data.insert_temp(request_id, true);
            });
        } else if !headers.is_empty() {
            let group_request = egui::Id::unique((RENAME_GROUP, panel, "request"));
            ctx.data_mut(|data| {
                data.insert_temp(group_request, Some(BrowserAction::BeginRenameSelection { targets: headers }));
                data.insert_temp(egui::Id::unique((RENAME_GROUP, panel)).with("defer"), true);
            });
        }
    }
    if !ctx.data(|data| data.get_temp::<bool>(request_id).unwrap_or(false)) {
        return;
    }

    let group = ctx.data(|data| data.get_temp::<String>(request_id.with("group"))).unwrap_or_default();
    let item = ctx.data(|data| data.get_temp::<crate::pickers::browser::asset_browser::ItemView>(request_id.with("item")));
    let Some(item) = item else { return };
    let name_id = request_id.with("name");
    let mut name = ctx.data(|data| data.get_temp::<String>(name_id)).unwrap_or_else(|| item.name.clone());
    let mut decision = None;
    let title = format!("{} Name", card_type_name(panel));
    show_card_name_editor(
        ui,
        request_id.with(("dialog", ui.scope_id(), &group, &item.key, &item.group_path)),
        &title,
        &group,
        &item,
        groups,
        paint_item,
        tiny_thumbnail_border,
        &mut name,
        &mut decision,
    );

    match decision {
        Some(true) if !name.trim().is_empty() => {
            let copy = ctx.data(|data| data.get_temp::<bool>(request_id.with("copy")).unwrap_or(false));
            actions.push(if copy {
                BrowserAction::CopyItem { group: group.clone(), key: item.key.clone(), text: name.trim().to_owned() }
            } else {
                BrowserAction::RenameItem { group: group.clone(), group_path: item.group_path.clone(), key: item.key.clone(), text: name.trim().to_owned() }
            });
            advance_card_rename(&ctx, panel, request_id, name_id, true);
        }
        Some(false) => advance_card_rename(&ctx, panel, request_id, name_id, false),
        _ => {
            ctx.data_mut(|data| data.insert_temp(name_id, name));
        }
    }
}

/// Run the rename workflow for the complete browser selection, regardless of its composition.
/// Group and card editors are merely target-specific presentations within this one batch.
pub(crate) fn show_rename_selection_dialog(
    ui: &mut egui::Ui,
    panel: &str,
    groups: &[GroupView],
    actions: &mut Vec<BrowserAction>,
    paint_item: &mut PaintItem<'_>,
    tiny_thumbnail_border: bool,
) {
    show_next_item_rename(ui, panel, groups, actions, paint_item, tiny_thumbnail_border);
    show_next_group_rename(ui, panel, groups, actions);
}

/// Queue a consumer-owned name dialog while keeping its request identity and title outside the
/// shared browser. This helper owns only the temporary name/focus state.
pub(crate) fn request_named_dialog(ctx: &egui::Context, request_id: egui::Id, initial_name: &str) {
    ctx.data_mut(|data| {
        data.insert_temp(request_id, true);
        data.insert_temp(request_id.with("name"), initial_name.to_owned());
    });
}

/// Present a generic name editor for an adapter-supplied request identity and title. Returns the
/// accepted name, or `None` while editing/cancelled; modal and keyboard behavior stay shared.
pub(crate) fn show_named_dialog(ui: &mut egui::Ui, request_id: egui::Id, title: &str, initial_name: &str) -> Option<String> {
    let ctx = ui.ctx().clone();
    if !ctx.data(|data| data.get_temp::<bool>(request_id).unwrap_or(false)) {
        return None;
    }
    let name_id = request_id.with("name");
    let mut name = ctx.data(|data| data.get_temp::<String>(name_id)).unwrap_or_else(|| initial_name.to_owned());
    let mut decision = None;
    show_group_name_editor(ui, request_id.with(("dialog", ui.scope_id())), title, &mut name, &mut decision);
    match decision {
        Some(true) if !name.trim().is_empty() => {
            clear_group_name_dialog(&ctx, request_id, name_id);
            Some(name.trim().to_owned())
        }
        Some(false) => {
            clear_group_name_dialog(&ctx, request_id, name_id);
            None
        }
        _ => {
            ctx.data_mut(|data| data.insert_temp(name_id, name));
            None
        }
    }
}

fn show_group_name_editor(ui: &mut egui::Ui, id: egui::Id, title: &str, name: &mut String, decision: &mut Option<bool>) {
    let mut open = true;
    let output = Dialog::new(title.to_owned())
        .id_salt(id)
        .opened(Bind::bound(&mut open))
        .close_on_enter(true)
        .buttons([FooterButton::new(tl!("OK"), DialogRole::Accept), FooterButton::new(tl!("Cancel"), DialogRole::Cancel)])
        .show(ui, |ui, _| {
            ui.set_min_width(340.0);
            ui.horizontal(|ui| {
                ui.label(tl!("Name"));
                TextField::new("Name", Bind::bound(name)).select_on_focus().sizing(Sizing::FillWidth).show(ui);
            });
        });
    if output.output.closed.is_some() {
        *decision = Some(output.output.picked == Some(0));
    }
}

#[allow(clippy::too_many_arguments)] // The editor's independent UI, validation, and decision state stays explicit.
fn show_card_name_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    title: &str,
    group: &str,
    item: &crate::pickers::browser::asset_browser::ItemView,
    groups: &[GroupView],
    paint_item: &mut PaintItem<'_>,
    _tiny_thumbnail_border: bool,
    name: &mut String,
    decision: &mut Option<bool>,
) {
    let mut open = true;
    let output = Dialog::new(title.to_owned())
        .id_salt(id)
        .opened(Bind::bound(&mut open))
        .close_on_enter(true)
        .buttons([FooterButton::new(tl!("OK"), DialogRole::Accept), FooterButton::new(tl!("Cancel"), DialogRole::Cancel)])
        .show(ui, |ui, _| {
            ui.set_min_width(420.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let preview_size = egui::vec2(88.0, 88.0);
                let (preview_rect, _) = ui.allocate_exact_size(preview_size, egui::Sense::hover());
                if let Some((group_index, item_index)) = groups.iter().enumerate().find_map(|(group_index, view)| {
                    (view.name == group)
                        .then(|| {
                            view.items
                                .iter()
                                .position(|candidate| candidate.key == item.key && candidate.group_path == item.group_path)
                                .map(|item_index| (group_index, item_index))
                        })
                        .flatten()
                }) {
                    paint_item(ui, preview_rect, group_index, item_index, ItemPaintState::Item { selected: false });
                }
                let middle_width = 220.0;
                ui.allocate_ui_with_layout(egui::vec2(middle_width, ui.available_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(tl!("Name"));
                    TextField::new("Name", Bind::bound(name)).select_on_focus().sizing(Sizing::FillWidth).show(ui);
                });
            });
        });
    if output.output.closed.is_some() {
        *decision = Some(output.output.picked == Some(0));
    }
}

fn card_type_name(panel: &str) -> String {
    crate::pickers::browser::labels::PickerAsset::from_panel(panel)
        .map(crate::pickers::browser::labels::PickerAsset::display_singular)
        .map(str::to_owned)
        .unwrap_or_else(|| tl!("Preset").to_owned())
}

fn next_copy_name(base: &str, groups: &[GroupView]) -> String {
    let names = groups.iter().flat_map(|group| group.items.iter().map(|item| item.name.as_str())).collect::<Vec<_>>();
    let (stem, start) =
        base.rsplit_once(' ').and_then(|(stem, suffix)| suffix.parse::<u32>().ok().map(|number| (stem, number.saturating_add(1)))).unwrap_or((base, 2));
    (start..)
        .map(|index| format!("{stem} {index}"))
        .find(|candidate| !names.iter().any(|name| name.eq_ignore_ascii_case(candidate)))
        .unwrap_or_else(|| base.to_owned())
}

fn advance_card_rename(ctx: &egui::Context, panel: &str, request_id: egui::Id, name_id: egui::Id, confirmed: bool) {
    ctx.data_mut(|data| {
        data.remove::<String>(name_id);
        let mut queue = data.get_temp::<Vec<(String, crate::pickers::browser::asset_browser::ItemView)>>(request_id.with("targets")).unwrap_or_default();
        if confirmed && !queue.is_empty() {
            let (group, item) = queue.remove(0);
            data.insert_temp(request_id.with("group"), group);
            data.insert_temp(name_id, item.name.clone());
            data.insert_temp(request_id.with("item"), item);
            data.insert_temp(request_id.with("targets"), queue);
            data.insert_temp(request_id, true);
        } else {
            data.remove::<Vec<(String, crate::pickers::browser::asset_browser::ItemView)>>(request_id.with("targets"));
            data.remove::<String>(request_id.with("group"));
            data.remove::<crate::pickers::browser::asset_browser::ItemView>(request_id.with("item"));
            data.remove::<bool>(request_id);
            data.remove::<bool>(request_id.with("copy"));
            let pending_headers_id = egui::Id::unique((RENAME_HEADERS_AFTER_ITEMS, panel));
            let pending_headers = data.get_temp::<Vec<super::selection::SelectionTarget>>(pending_headers_id);
            data.remove::<Vec<super::selection::SelectionTarget>>(pending_headers_id);
            if confirmed && let Some(headers) = pending_headers.filter(|headers| !headers.is_empty()) {
                let group_request = egui::Id::unique((RENAME_GROUP, panel, "request"));
                data.insert_temp(group_request, Some(BrowserAction::BeginRenameSelection { targets: headers }));
                data.insert_temp(egui::Id::unique((RENAME_GROUP, panel)).with("defer"), true);
            }
        }
    });
}

fn clear_group_name_dialog(ctx: &egui::Context, request_id: egui::Id, name_id: egui::Id) {
    ctx.data_mut(|data| {
        data.remove::<String>(name_id);
        data.remove::<bool>(request_id);
    });
}

fn advance_group_rename(ctx: &egui::Context, request_id: egui::Id, name_id: egui::Id, confirmed: bool, groups: &[GroupView]) {
    ctx.data_mut(|data| {
        data.remove::<String>(name_id);
        data.remove::<super::selection::SelectionTarget>(request_id.with(RENAME_TARGET));
        let mut queue = data.get_temp::<Vec<super::selection::SelectionTarget>>(request_id.with(RENAME_QUEUE)).unwrap_or_default();
        if confirmed && !queue.is_empty() {
            let next = queue.remove(0);
            let name = match &next {
                super::selection::SelectionTarget::Group(group) => {
                    groups.iter().find(|view| &view.name == group).map(|view| view.display_label().to_owned()).unwrap_or_else(|| group.clone())
                }
                super::selection::SelectionTarget::Folder { path, .. } => path.last().cloned().unwrap_or_default(),
                super::selection::SelectionTarget::Item { .. } => String::new(),
            };
            data.insert_temp(request_id.with(RENAME_TARGET), next.clone());
            data.insert_temp(name_id, name);
            data.insert_temp(request_id.with(RENAME_QUEUE), queue);
            data.insert_temp(request_id, true);
        } else {
            data.remove::<Vec<super::selection::SelectionTarget>>(request_id.with(RENAME_QUEUE));
            data.remove::<bool>(request_id);
        }
    });
}

fn next_group_number(groups: &[GroupView]) -> u64 {
    let prefixes = crate::i18n::Lang::all().map(|lang| format!("{} ", crate::i18n::tr(lang, "Group"))).collect::<Vec<_>>();
    groups
        .iter()
        .filter_map(|group| {
            let label = group.display_label();
            prefixes
                .iter()
                .find_map(|prefix| label.strip_prefix(prefix))
                .or_else(|| group.name.strip_prefix("Group "))
                .and_then(|suffix| suffix.parse::<u64>().ok())
        })
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

fn suggested_group_name(lang: crate::i18n::Lang, groups: &[GroupView]) -> String {
    format!("{} {}", crate::i18n::tr(lang, "Group"), next_group_number(groups))
}

/// Hold delete actions until the user confirms them. The popup is shared by browser context menus,
/// panel menus, and footer controls so none of those entry points can bypass confirmation.
pub(crate) fn confirm_deletions(ui: &mut egui::Ui, panel: &str, groups: &[GroupView], actions: Vec<BrowserAction>) -> Vec<BrowserAction> {
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique((PENDING, panel));
    let has_pending = ctx.data(|data| data.get_temp::<Vec<BrowserAction>>(id).is_some());
    let mut passthrough = Vec::new();
    if !has_pending && actions.iter().any(is_delete) {
        let deletions = actions.iter().filter(|action| is_delete(action)).cloned().collect::<Vec<_>>();
        passthrough.extend(actions.into_iter().filter(|action| !is_delete(action)));
        ctx.data_mut(|data| data.insert_temp(id, deletions));
    } else if !has_pending {
        return actions;
    }

    let Some(pending) = ctx.data(|data| data.get_temp::<Vec<BrowserAction>>(id)) else { return passthrough };
    let (kind, name) = describe(&pending, groups, panel);
    let lang = crate::i18n::current();
    let single_group = pending.len() == 1 && groups_only(&pending);
    let (one, other) = delete_confirmation_messages(&kind, single_group);
    let message = crate::i18n::fmt(&crate::i18n::trn(lang, pending.len() as u64, &one, &other), &[("name", &name)]);

    let decision = show_confirmation_dialog(ui, id.with(("modal", ui.scope_id())), "PhotoCraft", &message);
    match decision {
        Some(true) => {
            let mut confirmed = ctx.data_mut(|data| data.remove_temp::<Vec<BrowserAction>>(id).unwrap_or_default());
            confirmed.extend(passthrough);
            confirmed
        }
        Some(false) => {
            ctx.data_mut(|data| data.remove_temp::<Vec<BrowserAction>>(id));
            Vec::new()
        }
        None => passthrough,
    }
}

/// Display a one-shot error produced by a picker action after its domain operation partially
/// succeeded. Kept in shared picker state so every picker adapter uses the same modal.
pub(crate) fn show_picker_error_dialog(ui: &mut egui::Ui, state: &mut crate::pickers::state::PresetUi, panel: &str) {
    let Some(message) = state.pending_error_dialogs.get(panel).cloned() else { return };
    let mut open = true;
    let output = Dialog::new("PhotoCraft")
        .id_salt(egui::Id::unique(("picker-operation-error", panel, ui.scope_id())))
        .opened(Bind::bound(&mut open))
        .buttons([FooterButton::new(tl!("OK"), DialogRole::Accept)])
        .close_on_enter(true)
        .show(ui, |ui, _| {
            ui.set_min_width(300.0);
            ui.label(message.as_str());
        });
    if output.output.closed.is_some() {
        state.pending_error_dialogs.remove(panel);
    }
}

/// Returns `Some(true)` for OK, `Some(false)` for Cancel/Escape, and `None` while still open.
fn show_confirmation_dialog(ui: &mut egui::Ui, id: egui::Id, title: &str, message: &str) -> Option<bool> {
    let mut open = true;
    let output = Dialog::new(title.to_owned())
        .id_salt(id)
        .opened(Bind::bound(&mut open))
        .close_on_enter(true)
        .buttons([FooterButton::new(tl!("OK"), DialogRole::Accept), FooterButton::new(tl!("Cancel"), DialogRole::Cancel)])
        .show(ui, |ui, _| {
            ui.set_min_width(320.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("⚠").size(20.0));
                ui.add_space(8.0);
                ui.label(message);
            });
        });
    output.output.closed.map(|_| output.output.picked == Some(0))
}

fn is_delete(action: &BrowserAction) -> bool {
    matches!(action, BrowserAction::DeleteItem { .. } | BrowserAction::DeleteGroup(_) | BrowserAction::DeleteNestedGroup { .. })
}

fn describe(actions: &[BrowserAction], groups: &[GroupView], panel: &str) -> (String, String) {
    let kind = crate::pickers::browser::labels::PickerAsset::from_panel(panel).map_or_else(|| "item".to_owned(), |asset| asset.singular().to_lowercase());
    let name = match actions.first() {
        Some(BrowserAction::DeleteGroup(group)) if actions.len() == 1 => {
            groups.iter().find(|view| &view.name == group).map(|view| view.display_label().to_owned()).unwrap_or_else(|| group.clone())
        }
        Some(BrowserAction::DeleteNestedGroup { group_path, .. }) if actions.len() == 1 => group_path.last().cloned().unwrap_or_default(),
        Some(BrowserAction::DeleteItem { group, key, .. }) => groups
            .iter()
            .find(|g| &g.name == group)
            .and_then(|g| g.items.iter().find(|item| &item.key == key))
            .map(|item| item.name.clone())
            .unwrap_or_else(|| key.clone()),
        _ => String::new(),
    };
    (kind, name)
}

fn groups_only(actions: &[BrowserAction]) -> bool {
    !actions.is_empty() && actions.iter().all(|action| matches!(action, BrowserAction::DeleteGroup(_) | BrowserAction::DeleteNestedGroup { .. }))
}

fn delete_confirmation_messages(kind: &str, single_group: bool) -> (String, String) {
    let (singular, plural) = crate::pickers::browser::labels::PickerAsset::from_singular(kind)
        .map(|asset| (asset.singular().to_lowercase(), asset.plural().to_lowercase()))
        .unwrap_or_else(|| ("item".to_owned(), "items".to_owned()));
    if single_group {
        (format!("Delete the group \"{{name}}\" and its {plural}?"), format!("Delete the selected groups and their {plural}?"))
    } else {
        (format!("Delete the {singular} \"{{name}}\"?"), format!("Delete the selected {plural}?"))
    }
}

#[cfg(all(test, feature = "picker-tests-legacy"))]
mod tests {
    use egui::vec2;
    use egui_kittest::{Harness, kittest::Queryable};

    use super::{
        delete_confirmation_messages, describe, next_copy_name, next_group_number, request_new_group, request_new_preset, show_new_group_dialog,
        show_new_preset_dialog, show_rename_selection_dialog,
    };
    use crate::pickers::browser::asset_browser::{BrowserAction, GroupView, ItemView};

    #[test]
    fn copied_swatch_name_uses_the_next_available_number() {
        let groups = [GroupView {
            label: String::new(),
            name: "Basics".into(),
            root_only: false,
            items: vec![
                ItemView { key: "Black".into(), name: "Black".into(), group_path: Vec::new() },
                ItemView { key: "Black 2".into(), name: "Black 2".into(), group_path: Vec::new() },
            ],
        }];
        assert_eq!(next_copy_name("Black", &groups), "Black 3");
        assert_eq!(next_copy_name("White", &groups), "White 2");
        assert_eq!(next_copy_name("Swatch 2", &groups), "Swatch 3");
    }

    #[test]
    fn delete_confirmation_uses_the_exact_format_for_every_picker_type() {
        let cases = [
            ("gradients", "gradient", "gradients"),
            ("patterns", "pattern", "patterns"),
            ("swatches", "swatch", "swatches"),
            ("styles", "style", "styles"),
            ("shapes", "shape", "shapes"),
            ("brushes", "brush", "brushes"),
        ];
        for (panel, expected_kind, plural) in cases {
            let group_actions = vec![BrowserAction::DeleteGroup("Basics".into())];
            let (kind, name) = describe(&group_actions, &[], panel);
            assert_eq!(kind, expected_kind);
            let (one, many) = delete_confirmation_messages(&kind, true);
            assert_eq!(crate::i18n::fmt(&one, &[("name", &name)]), format!("Delete the group \"Basics\" and its {plural}?"));
            assert_eq!(many, format!("Delete the selected groups and their {plural}?"));

            let item_actions = vec![BrowserAction::DeleteItem { group: "Basics".into(), group_path: Vec::new(), key: "asset".into() }];
            let (kind, _) = describe(&item_actions, &[], panel);
            let (one, many) = delete_confirmation_messages(&kind, false);
            assert_eq!(crate::i18n::fmt(&one, &[("name", "asset")]), format!("Delete the {expected_kind} \"asset\"?"));
            assert_eq!(many, format!("Delete the selected {plural}?"));
        }
    }

    #[test]
    fn floating_and_right_click_brush_deletion_text_names_one_brush_and_pluralizes_many() {
        let groups = [GroupView {
            label: "General".into(),
            name: "General".into(),
            root_only: false,
            items: vec![
                ItemView { key: "Hard Round".into(), name: "Hard Round".into(), group_path: Vec::new() },
                ItemView { key: "Soft Round".into(), name: "Soft Round".into(), group_path: Vec::new() },
            ],
        }];

        // Both the floating Brushes panel menu and the canvas right-click popup use this same
        // shared confirmation path and the same persisted browser panel key.
        for surface in ["floating panel", "right-click popup"] {
            let one = vec![BrowserAction::DeleteItem { group: "General".into(), group_path: Vec::new(), key: "Hard Round".into() }];
            let (kind, name) = describe(&one, &groups, "brushes");
            assert_eq!(kind, "brush", "{surface}");
            assert_eq!(name, "Hard Round", "{surface}");
            let (singular, _) = delete_confirmation_messages(&kind, false);
            assert_eq!(crate::i18n::fmt(&singular, &[("name", &name)]), "Delete the brush \"Hard Round\"?", "{surface}");

            let many = vec![
                BrowserAction::DeleteItem { group: "General".into(), group_path: Vec::new(), key: "Hard Round".into() },
                BrowserAction::DeleteItem { group: "General".into(), group_path: Vec::new(), key: "Soft Round".into() },
            ];
            let (kind, _) = describe(&many, &groups, "brushes");
            let (_, plural) = delete_confirmation_messages(&kind, false);
            assert_eq!(plural, "Delete the selected brushes?", "{surface}");
        }
    }

    #[test]
    fn next_group_number_increments_the_highest_exact_group_number() {
        let groups = [
            GroupView { label: String::new(), name: "Group 2".into(), root_only: false, items: Vec::new() },
            GroupView { label: String::new(), name: "Group 10".into(), root_only: false, items: Vec::new() },
            GroupView { label: String::new(), name: "Group 3 backup".into(), root_only: false, items: Vec::new() },
        ];
        assert_eq!(next_group_number(&groups), 11);
        assert_eq!(next_group_number(&[]), 1);
    }

    #[test]
    fn suggested_group_name_uses_the_current_language() {
        let de = crate::i18n::Lang::from_code("de").unwrap();
        assert_eq!(super::suggested_group_name(de, &[]), "Gruppe 1");
    }

    #[test]
    fn next_group_number_recognizes_names_created_in_another_language() {
        let groups = [GroupView { label: String::new(), name: "Gruppe 11".into(), root_only: false, items: Vec::new() }];
        assert_eq!(next_group_number(&groups), 12);
    }

    #[test]
    fn new_group_dialog_shows_name_field_and_stacked_confirmation_buttons() {
        let groups = [GroupView { label: String::new(), name: "Group 4".into(), root_only: false, items: Vec::new() }];
        let mut harness = Harness::builder().with_size(vec2(640.0, 480.0)).build_ui(|ui| {
            request_new_group(ui.ctx(), "test-panel");
            let mut actions = Vec::new();
            show_new_group_dialog(ui, "test-panel", &groups, &mut actions);
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        harness.run_steps(3);

        let name = harness.get_by_label("Name").rect();
        let ok = harness.get_by_label("OK").rect();
        let cancel = harness.get_by_label("Cancel").rect();
        assert!(cancel.top() >= ok.bottom(), "Cancel is below OK: OK={ok:?}, Cancel={cancel:?}");
        assert!(name.left() < ok.left(), "the name field occupies the left column: name={name:?}, buttons={ok:?}");
        let tokens = crate::theme::Tokens::get(&harness.ctx);
        let card = harness
            .output()
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Rect(rect) if rect.fill == tokens.card && rect.rect.width() > 300.0 => Some(rect.rect),
                _ => None,
            })
            .min_by(|a, b| a.width().total_cmp(&b.width()))
            .expect("new group popup frame");
        let title = harness
            .output()
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Rect(rect) if rect.fill == tokens.dock && rect.rect.width() > 300.0 => Some(rect.rect),
                _ => None,
            })
            .max_by(|a, b| a.width().total_cmp(&b.width()))
            .expect("new group title bar");
        assert!((card.height() - 120.0).abs() < 1.0, "new group popup is 120 px high: {card:?}");
        assert!(name.top() - title.bottom() >= 11.0, "new group content is inset below its title bar: title={title:?}, name={name:?}");
    }

    #[test]
    fn reopening_new_group_dialog_recomputes_unique_default_name() {
        let groups = [
            GroupView { label: String::new(), name: "Group 1".into(), root_only: false, items: Vec::new() },
            GroupView { label: String::new(), name: "Group 4".into(), root_only: false, items: Vec::new() },
        ];
        let mut harness = Harness::builder()
            .with_size(vec2(640.0, 480.0))
            .build_ui_state(|ui, actions: &mut Vec<super::BrowserAction>| show_new_group_dialog(ui, "test-panel", &groups, actions), Vec::new());
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        let request_id = egui::Id::unique((super::NEW_GROUP, "test-panel"));
        harness.ctx.data_mut(|data| data.insert_temp(request_id.with("name"), "Group 1".to_owned()));
        request_new_group(&harness.ctx, "test-panel");
        harness.run_steps(3);

        harness.get_by_label("OK").click();
        harness.run_steps(3);

        assert!(harness.state().iter().any(|action| matches!(action, super::BrowserAction::CreateGroup(name) if name == "Group 5")));

        request_new_group(&harness.ctx, "test-panel");
        harness.run_steps(3);
        assert!(harness.query_by_label("Name").is_some(), "the same dialog identity can be opened again after it closes");
    }

    #[test]
    fn shared_named_preset_dialog_emits_a_creation_action_only_after_confirmation() {
        let mut harness = Harness::builder().with_size(vec2(640.0, 480.0)).build_ui_state(
            |ui, actions: &mut Vec<super::BrowserAction>| {
                show_new_preset_dialog(ui, "swatches", actions);
            },
            Vec::new(),
        );
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        request_new_preset(&harness.ctx, "swatches");
        harness.run_steps(3);

        assert!(harness.query_by_label("Name").is_some());
        assert!(
            harness.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "New Swatch Preset"))
        );
        assert!(harness.state().is_empty(), "opening the dialog must not create an item");

        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(matches!(harness.state().as_slice(), [super::BrowserAction::NewNamed(name)] if name == "Swatch"));
    }

    #[test]
    fn new_group_dialog_emits_creation_only_after_confirmation() {
        let groups = [GroupView { label: String::new(), name: "Group 4".into(), root_only: false, items: Vec::new() }];
        let mut harness = Harness::builder().with_size(vec2(640.0, 480.0)).build_ui_state(
            |ui, actions: &mut Vec<super::BrowserAction>| {
                show_new_group_dialog(ui, "test-panel", &groups, actions);
            },
            Vec::new(),
        );
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        request_new_group(&harness.ctx, "test-panel");
        harness.run_steps(3);

        assert!(harness.query_by_label("Name").is_some());
        assert!(harness.state().is_empty(), "opening the dialog must not create a group");
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(matches!(harness.state().as_slice(), [super::BrowserAction::CreateGroup(name)] if name == "Group 5"));
    }

    #[test]
    fn rename_group_opens_the_shared_dialog_with_the_existing_name() {
        let initial =
            vec![super::BrowserAction::BeginRenameSelection { targets: vec![super::super::selection::SelectionTarget::Group("Existing Group".into())] }];
        let mut harness = Harness::builder().with_size(vec2(640.0, 480.0)).build_ui_state(
            |ui, actions: &mut Vec<super::BrowserAction>| {
                let mut paint = |_: &egui::Ui, _: egui::Rect, _: usize, _: usize, _: super::ItemPaintState| {};
                show_rename_selection_dialog(ui, "rename-test", &[], actions, &mut paint, false);
                assert!(actions.is_empty(), "the rename request is consumed by the dialog");
            },
            initial,
        );
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        harness.run_steps(3);

        assert!(harness.query_by_label("Name").is_some(), "the shared name editor is displayed");
        assert!(
            harness.output().shapes.iter().any(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => text.galley.text() == "Rename Group",
                _ => false,
            }),
            "the popup title is Rename Group"
        );
    }

    #[test]
    fn renaming_a_selected_folder_header_targets_only_that_header() {
        let initial = vec![super::BrowserAction::BeginRenameSelection {
            targets: vec![super::super::selection::SelectionTarget::Folder { group: "Parent".into(), path: vec!["Nested".into()] }],
        }];
        let mut harness = Harness::builder().with_size(vec2(640.0, 480.0)).build_ui_state(
            |ui, actions: &mut Vec<super::BrowserAction>| {
                let mut paint = |_: &egui::Ui, _: egui::Rect, _: usize, _: usize, _: super::ItemPaintState| {};
                show_rename_selection_dialog(ui, "folder-rename-test", &[], actions, &mut paint, false);
            },
            initial,
        );
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        harness.run_steps(3);
        assert!(harness.query_by_label("Name").is_some());
        assert!(harness.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Rename Folder")));

        harness.get_by_label("OK").click();
        harness.run_steps(3);

        assert!(harness.state().iter().any(|action| matches!(
            action,
            super::BrowserAction::RenameNestedGroup { group, group_path, text }
                if group == "Parent" && group_path == &["Nested"] && text == "Nested"
        )));
    }

    #[test]
    fn mixed_selection_rename_runs_card_before_parent_group_dialog() {
        use crate::pickers::browser::asset_browser::{BrowserAction, ItemPaintState, ItemView};

        let groups = vec![GroupView {
            label: String::new(),
            name: "A".into(),
            root_only: false,
            items: vec![ItemView { key: "gradient-a".into(), name: "Gradient A".into(), group_path: Vec::new() }],
        }];
        let initial = vec![BrowserAction::BeginRenameSelection {
            targets: vec![
                super::super::selection::SelectionTarget::Group("B".into()),
                super::super::selection::SelectionTarget::Item { group: "A".into(), path: Vec::new(), key: "gradient-a".into() },
            ],
        }];
        let mut harness = Harness::builder().with_size(vec2(640.0, 480.0)).build_ui_state(
            |ui, actions: &mut Vec<BrowserAction>| {
                let mut paint_item = |_: &egui::Ui, _: egui::Rect, _: usize, _: usize, _: ItemPaintState| {};
                show_rename_selection_dialog(ui, "gradients", &groups, actions, &mut paint_item, false);
            },
            initial,
        );
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        harness.run_steps(3);

        assert!(harness.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text().contains("Name"))));
        harness.get_by_label("OK").click();
        harness.run_steps(5);
        assert!(harness.state().iter().any(|action| matches!(action, BrowserAction::RenameItem { group, key, .. } if group == "A" && key == "gradient-a")));
        assert!(harness.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Rename Group")));
        harness.get_by_label("OK").click();
        harness.run_steps(4);
        assert!(harness.state().iter().any(|action| matches!(action, BrowserAction::RenameGroup(group, _) if group == "B")));
    }
}

use super::descriptors::{desc, get_obj, get_ref, jstr};
use super::events::{event_and_descriptor, event_for};
use super::fields::Mapped;
use crate::actions_cmds::{ActionColor, ActionStep};

use super::{Action, AtnAction, AtnEvent, AtnFile, AtnItem, D, DEFAULT_SET, Descriptor, PHOTOSHOP_STEP, ReferenceItem, UnicodeString, Value, atn, json};

// ------------------------------------------------------------------ import

/// A step with no PhotoCraft equivalent.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Unsupported {
    pub action: String,
    pub step: usize,
    pub event: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What a `.atn` file imports to.
#[derive(Clone, Debug, Default)]
pub struct Imported {
    pub set: String,
    pub actions: Vec<Action>,
    /// Function keys the file assigns, as `(action name, key)`.
    pub function_keys: Vec<(String, String)>,
    pub unsupported: Vec<Unsupported>,
    pub warnings: Vec<String>,
    /// The encoding the file's 8-bit step names were read in (`"GBK"`, `"Shift_JIS"`,
    /// `"macintosh"`…); `None` when none needed one.
    pub encoding: Option<String>,
}

/// Largest serialized descriptor retained inside an action step (11 MiB raw -> at most ~14.7 MiB
/// base64, leaving headroom inside `preset_store::MAX_ACTIONS_BYTES` = 16 MiB). Separate from XMP
/// text parsing limits (`MAX_XMP_BYTES` = 4 MiB): an ASCII XMP at `MAX_XMP_BYTES` encodes to ~8 MiB
/// of UTF-16BE plus framing and sibling fields, so valid steps at the text limit still round-trip.
pub(super) const MAX_RETAINED_DESCRIPTOR_BYTES: usize = 11 << 20;

fn descriptor_serialized_len(root: &Descriptor, limit: usize) -> Option<usize> {
    enum Node<'a> {
        Desc(&'a Descriptor),
        Val(&'a D),
    }
    let unicode_len = |s: &UnicodeString| s.0.len().checked_mul(2)?.checked_add(4);
    let id_len = |id: &craft_psd::descriptor::Id| id.as_bytes().len().checked_add(4);
    let class_len = |c: &craft_psd::descriptor::Class| unicode_len(&c.name)?.checked_add(id_len(&c.class_id)?);
    let ref_item_len = |it: &ReferenceItem| -> Option<usize> {
        match it {
            ReferenceItem::Property { class, key } => 4usize.checked_add(class_len(class)?)?.checked_add(id_len(key)?),
            ReferenceItem::Class(c) => 4usize.checked_add(class_len(c)?),
            ReferenceItem::Enumerated { class, type_id, value } => {
                4usize.checked_add(class_len(class)?)?.checked_add(id_len(type_id)?)?.checked_add(id_len(value)?)
            }
            ReferenceItem::Offset { class, .. } | ReferenceItem::Identifier { class, .. } | ReferenceItem::Index { class, .. } => {
                8usize.checked_add(class_len(class)?)
            }
            ReferenceItem::Name { class, name } => 4usize.checked_add(class_len(class)?)?.checked_add(unicode_len(name)?),
        }
    };
    let mut total = 0usize;
    let mut add = |n: usize| -> Option<()> {
        total = total.checked_add(n)?;
        (total <= limit).then_some(())
    };
    let mut stack = vec![Node::Desc(root)];
    while let Some(node) = stack.pop() {
        match node {
            Node::Desc(d) => {
                add(unicode_len(&d.name)?)?;
                add(id_len(&d.class_id)?)?;
                add(4)?;
                for (k, v) in &d.items {
                    add(id_len(k)?)?;
                    stack.push(Node::Val(v));
                }
            }
            Node::Val(v) => {
                add(4)?;
                match v {
                    D::Reference(items) => {
                        add(4)?;
                        for it in items {
                            add(ref_item_len(it)?)?;
                        }
                    }
                    D::Descriptor(sub) | D::GlobalObject(sub) => stack.push(Node::Desc(sub)),
                    D::List(items) => {
                        add(4)?;
                        for it in items {
                            stack.push(Node::Val(it));
                        }
                    }
                    D::Double(_) | D::LargeInteger(_) => add(8)?,
                    D::UnitFloat { .. } => add(12)?,
                    D::UnitFloats { values, .. } => add(values.len().checked_mul(8)?.checked_add(8)?)?,
                    D::Text(s) => add(unicode_len(s)?)?,
                    D::Enumerated { type_id, value } => {
                        add(id_len(type_id)?)?;
                        add(id_len(value)?)?;
                    }
                    D::Integer(_) => add(4)?,
                    D::Boolean(_) => add(1)?,
                    D::Class(c) | D::GlobalClass(c) => add(class_len(c)?)?,
                    D::Alias(b) | D::Path(b) | D::RawData(b) => add(b.len().checked_add(4)?)?,
                    D::ObjectArray(oa) => {
                        add(4)?;
                        stack.push(Node::Desc(&oa.body));
                    }
                }
            }
        }
    }
    Some(total)
}

/// Base64-encoded bytes of `d` when its serialized size fits inside [`MAX_RETAINED_DESCRIPTOR_BYTES`].
pub(super) fn encode_bounded_descriptor(d: &Descriptor) -> Option<String> {
    descriptor_serialized_len(d, MAX_RETAINED_DESCRIPTOR_BYTES)?;
    let raw = d.to_bytes();
    (raw.len() <= MAX_RETAINED_DESCRIPTOR_BYTES).then(|| photocraft_paint::tile::b64_encode(&raw))
}

fn photoshop_step(item: &AtnItem, label: String, reason: Option<&str>) -> (String, Value) {
    let mut unexportable = false;
    let descriptor = match (&item.descriptor, reason) {
        (Some(d), Some(_)) => match encode_bounded_descriptor(d) {
            Some(encoded) => Some(encoded),
            None => {
                unexportable = true;
                None
            }
        },
        (Some(d), None) => Some(photocraft_paint::tile::b64_encode(&d.to_bytes())),
        (None, _) => None,
    };
    let event_kind = match &item.event {
        AtnEvent::Code(_) => "code",
        AtnEvent::Name(_) => "name",
    };
    let mut params = json!({"event": item.event.id(), "eventKind": event_kind, "name": label, "descriptor": descriptor});
    if let Some(reason) = reason {
        params["reason"] = json!(clip_name(reason));
    }
    if unexportable {
        params["unexportable"] = json!(true);
    }
    // The panel name is kept as text in `name`, so a legacy code page's bytes would be written
    // back as UTF-8. Keep the stored bytes, tied to the label they read as, when they differ.
    if item.dictionary != label.as_bytes() {
        params["nameBytes"] = json!(photocraft_paint::tile::b64_encode(&item.dictionary));
        params["nameBytesLabel"] = json!(label);
    }
    (PHOTOSHOP_STEP.into(), params)
}

/// PhotoCraft's event preserves a command step the reference application cannot play. Keep this
/// deliberately separate from the normal event table: it is library metadata, not a Photoshop
/// command and must never be treated as one of the executable Photoshop event adapters.
const PHOTOCRAFT_COMMAND_EVENT: &str = "photocraftCommand";

fn photocraft_command_step(item: &AtnItem) -> Option<(String, Value)> {
    read_native(item).ok()?
}

fn strict_text(text: &UnicodeString) -> Option<String> {
    let content = text.0.strip_suffix(&[0]).unwrap_or(&text.0);
    if content.contains(&0) || text.0.len().checked_mul(2)? > crate::preset_store::MAX_ACTIONS_BYTES as usize {
        return None;
    }
    String::from_utf16(content).ok()
}

/// The command IDs a portable ATN library may preserve without making a new executable surface.
fn portable_native(id: &str) -> bool {
    // Shell commands (`file.open`, `file.exit`, ...) are not in the engine registry. Exclude them
    // before the unknown-future-ID allowance, so nested batch payloads cannot smuggle a shell-only
    // command through as opaque data; only the ones `replayable` allows (save and view) stay.
    let shell_only = id == crate::jobs::OPEN_JOB || crate::shell_commands::SHELL_COMMANDS.iter().any(|row| row.0 == id);
    // Without an installed registry every id looks unknown, which would let any command through
    // (`plugin.install`, `actions.clearAll`, ...) to be played later once it is installed. Only
    // an installed registry can tell a future command from a known one that must stay inert.
    let registry_installed = !crate::registry::command_specs().is_empty();
    id != crate::jobs::OPEN_JOB
        && ((registry_installed && crate::commands::find(id).is_none() && !shell_only)
            || crate::actions_cmds::replayable(id)
            || matches!(id, super::STOP_MESSAGE | PHOTOSHOP_STEP | "actions.conditional"))
}

/// The command IDs a portable ATN library may preserve, given the step's parameters: the ones
/// [`portable_native`] allows and a recorded script file run through Browse…, which `replayable`
/// leaves out but the recorder stores as a step.
fn portable_command(id: &str, params: Option<&Value>) -> bool {
    portable_native(id) || params.is_some_and(|params| crate::actions_cmds::browse_file_step(id, params).is_some())
}

/// Deepest nesting of a PhotoCraft command event's parameters. The library file adds levels of
/// its own around a step and cannot be read back past a fixed depth, so a file may not fill it.
pub(super) const MAX_NATIVE_PARAMS_DEPTH: usize = 32;

fn within_depth(value: &Value, remaining: usize) -> bool {
    match value {
        Value::Array(items) => remaining > 0 && items.iter().all(|item| within_depth(item, remaining - 1)),
        Value::Object(fields) => remaining > 0 && fields.values().all(|item| within_depth(item, remaining - 1)),
        _ => true,
    }
}

fn portable_step(step: &Value) -> Option<(&str, Option<&Value>)> {
    match step {
        Value::Array(parts) => Some((parts.first()?.as_str()?, parts.get(1))),
        Value::Object(object) => Some((object.get("command").or_else(|| object.get("id"))?.as_str()?, object.get("params"))),
        Value::String(id) => Some((id, None)),
        _ => None,
    }
}

/// A portable Batch cannot smuggle a forbidden command into a nested Batch's parameters.
fn portable_batch_step(step: &Value, depth: u8) -> bool {
    let Some((id, params)) = portable_step(step) else { return false };
    if !portable_command(id, params) {
        return false;
    }
    if id != "file.automate.batch" {
        return true;
    }
    if depth >= crate::actions_cmds::MAX_BATCH_DEPTH {
        return false;
    }
    params.is_some_and(|params| portable_native_contents_at_depth(id, params, depth + 1))
}

pub(super) fn portable_native_contents(id: &str, params: &Value) -> bool {
    // Runtime counts the root Batch as level one; at most MAX_BATCH_DEPTH total may execute.
    portable_native_contents_at_depth(id, params, 1)
}

fn portable_native_contents_at_depth(id: &str, params: &Value, depth: u8) -> bool {
    if id != "file.automate.batch" {
        return true;
    }
    if !params.is_object() {
        return false;
    }
    let steps = params.get("steps").or_else(|| params.get("action").filter(|action| action.is_array()));
    if let Some(steps) = steps {
        let Some(steps) = steps.as_array() else { return false };
        if !steps.iter().all(|step| portable_batch_step(step, depth)) {
            return false;
        }
    }
    if let Some(called) = params.get("calledActions") {
        if called.is_null() {
            return true;
        }
        let Some(called) = called.as_array() else { return false };
        if !called
            .iter()
            .all(|action| action.get("steps").and_then(Value::as_array).is_some_and(|steps| steps.iter().all(|step| portable_batch_step(step, depth))))
        {
            return false;
        }
    }
    true
}

fn read_native(item: &AtnItem) -> std::result::Result<Option<(String, Value)>, String> {
    if !item.event.is(PHOTOCRAFT_COMMAND_EVENT) {
        return Ok(None);
    }
    let descriptor = item.descriptor.as_ref().ok_or_else(|| "invalid PhotoCraft command event: missing descriptor".to_string())?;
    if !descriptor.class_id.is("null") || descriptor.items.len() != 2 {
        return Err("invalid PhotoCraft command event descriptor".into());
    }
    let mut command = None;
    let mut params_text = None;
    for (key, value) in &descriptor.items {
        match (key.as_bytes(), value) {
            (b"command", D::Text(text)) if command.is_none() => command = Some(strict_text(text)),
            (b"params", D::Text(text)) if params_text.is_none() => params_text = Some(strict_text(text)),
            _ => return Err("invalid PhotoCraft command event fields".into()),
        }
    }
    let command =
        command.flatten().filter(|command| !command.is_empty() && !command.contains('\0')).ok_or_else(|| "invalid PhotoCraft command ID".to_string())?;
    let params_text = params_text.flatten().ok_or_else(|| "invalid PhotoCraft command parameters text".to_string())?;
    let params: Value = serde_json::from_str(&params_text).map_err(|_| "invalid PhotoCraft command parameters JSON".to_string())?;
    if !params.is_object()
        || !within_depth(&params, MAX_NATIVE_PARAMS_DEPTH)
        || !portable_command(&command, Some(&params))
        || !portable_native_contents(&command, &params)
    {
        return Err("PhotoCraft command event is not permitted in a portable Actions file".into());
    }
    Ok(Some((command, params)))
}

fn native_item(id: &str, params: &Value) -> Option<AtnItem> {
    if id.is_empty() || id.contains('\0') || !params.is_object() || !within_depth(params, MAX_NATIVE_PARAMS_DEPTH) {
        return None;
    }
    let params = serde_json::to_string(params).ok()?;
    if id.encode_utf16().count().checked_mul(2)? > crate::preset_store::MAX_ACTIONS_BYTES as usize
        || params.encode_utf16().count().checked_mul(2)? > crate::preset_store::MAX_ACTIONS_BYTES as usize
    {
        return None;
    }
    let descriptor = Descriptor::new("null").with("command", D::Text(UnicodeString::new_nul(id))).with("params", D::Text(UnicodeString::new_nul(&params)));
    Some(AtnItem { event: AtnEvent::name(PHOTOCRAFT_COMMAND_EVENT), dictionary: id.as_bytes().to_vec(), descriptor: Some(descriptor), ..Default::default() })
}

fn has_photoshop_adapter(id: &str) -> bool {
    super::events::EVENTS.iter().any(|event| event.ids.contains(&id)) || id.starts_with("filter.gallery.") || matches!(id, super::MENU_ITEM | PHOTOSHOP_STEP)
}

/// The panel name bytes a retained step is saved with: the ones it was imported with while its
/// `name` is still the label they read as, else the UTF-8 of the (renamed) `name`.
fn dictionary_bytes(params: &Value) -> Vec<u8> {
    let name = jstr(params, "name").unwrap_or("");
    if let (Some(bytes), Some(label)) = (jstr(params, "nameBytes"), jstr(params, "nameBytesLabel"))
        && label == name
        && let Some(bytes) = photocraft_paint::tile::b64_decode(bytes)
    {
        return bytes;
    }
    name.as_bytes().to_vec()
}

/// Integral floats become integers (`2.0` → `2`), as the commands' own docs and recordings
/// use, so an imported step reads and compares like a recorded one.
pub(super) fn normalise(v: &mut Value) {
    match v {
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && f.fract() == 0.0
                && f.abs() < 9.0e15
                && n.as_i64().is_none()
            {
                *v = Value::from(f as i64);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(normalise),
        Value::Object(o) => o.values_mut().for_each(normalise),
        _ => {}
    }
}

/// Longest action or set name kept (Photoshop's own limit is 255). A file's names are lengths it
/// chooses, and each is copied into every action and every unsupported-step diagnostic.
pub(super) const MAX_NAME_CHARS: usize = 1024;

pub(super) fn clip_name(s: &str) -> String {
    s.chars().take(MAX_NAME_CHARS).collect()
}

/// Retain the explicit set of a named action reference.
fn retain_action_scopes(d: &Descriptor, id: &str, params: &mut Value) {
    let fields: &[(&str, &str)] = match id {
        "actions.play" => &[("null", "set")],
        "actions.conditional" => &[("then", "thenSet"), ("else", "elseSet")],
        _ => return,
    };
    for (reference, scope) in fields {
        if let Some([ReferenceItem::Name { class: action, .. }, set, ..]) = get_ref(d, reference)
            && action.class_id.is("Actn")
        {
            match set {
                ReferenceItem::Name { class, name } if class.class_id.is("ASet") => {
                    params[*scope] = json!(clip_name(&name.to_string_lossy()));
                }
                // An indexed set is explicit, but its archive occurrence is unknown.
                ReferenceItem::Index { class, index } if class.class_id.is("ASet") => {
                    params[*scope] = json!(index);
                }
                _ => {}
            }
        }
    }
}

fn convert_action(file: &AtnFile, a: &AtnAction, set: &str, unsupported: &mut Vec<Unsupported>, replacing: bool) -> Action {
    let name = clip_name(&a.name.to_string_lossy());
    let mut action = Action::new(name.clone(), Vec::new());
    action.set = Some(clip_name(set));
    action.color = ActionColor::ALL.get(usize::from(a.color)).copied().unwrap_or_default();
    for (i, item) in a.items.iter().enumerate() {
        if let Some((command, params)) = photocraft_command_step(item) {
            let idx = action.steps.len();
            action.steps.push((command, params).into());
            if !item.enabled {
                action.disabled.insert(idx);
            }
            if item.with_dialog {
                action.dialogs.insert(idx);
            }
            continue;
        }
        let menu = item.descriptor.is_none().then(|| super::menu_item::from_event(&item.event)).flatten();
        let mapped = match (menu, event_for(&item.event), &item.descriptor) {
            (Some(params), _, _) => Mapped::Steps(vec![(super::MENU_ITEM.into(), params)]),
            (_, Some(e), Some(d)) => (e.from)(d),
            (_, Some(e), None) => (e.from)(&Descriptor::default()),
            _ => Mapped::Unsupported { harmless: false },
        };
        let (new_steps, enabled) = match mapped {
            Mapped::Steps(mut s) => {
                super::steps_gallery::remember_event(item, &mut s);
                super::steps_stack::remember_item(item, &mut s);
                super::steps_work_path::remember_item(item, &mut s);
                super::steps_video::remember(item, &mut s);
                super::steps_image::remember_panel_name(item, &mut s);
                (s, item.enabled)
            }
            Mapped::Unsupported { harmless } => {
                let label = file.item_label(item);
                unsupported.push(Unsupported { action: name.clone(), step: i, event: item.event.id(), name: label.clone(), reason: None });
                (vec![photoshop_step(item, label, None)], item.enabled && !harmless)
            }
            Mapped::UnsupportedReason { reason } => {
                let label = file.item_label(item);
                unsupported.push(Unsupported { action: name.clone(), step: i, event: item.event.id(), name: label.clone(), reason: Some(clip_name(&reason)) });
                (vec![photoshop_step(item, label, Some(&reason))], item.enabled)
            }
        };
        for mut s in new_steps {
            if (replacing || s.0 == "actions.conditional")
                && let Some(descriptor) = &item.descriptor
            {
                retain_action_scopes(descriptor, &s.0, &mut s.1);
            }
            normalise(&mut s.1);
            // A Play step keeps the set it names, this very file's included: another loaded set may
            // hold an action of the same name, which a bare call would reach (#11523, #26172).
            let idx = action.steps.len();
            action.steps.push(s.into());
            if !enabled {
                action.disabled.insert(idx);
            }
            if item.with_dialog {
                action.dialogs.insert(idx);
            }
        }
    }
    action
}

/// Convert a `.atn` file. Fails only when the file is unreadable: every step imports, as a
/// command or as a kept Photoshop step.
pub fn import(bytes: &[u8]) -> std::result::Result<Imported, String> {
    import_with_encoding(bytes, None)
}

/// [`import`], reading 8-bit step names in `encoding` (a label such as `"shift_jis"` or
/// `"gbk"`) instead of working it out. An unknown label fails.
pub fn import_with_encoding(bytes: &[u8], encoding: Option<&str>) -> std::result::Result<Imported, String> {
    let file = atn::parse_with_encoding(bytes, encoding).map_err(|e| e.to_string())?;
    Ok(convert_set(&file, None))
}

pub(super) struct ReplacementSet {
    pub imported: Imported,
    pub keys: Vec<(usize, String)>,
}

pub(super) fn import_first_with_keys(bytes: &[u8], encoding: Option<&str>) -> std::result::Result<ReplacementSet, String> {
    let file = atn::parse_with_encoding(bytes, encoding).map_err(|error| error.to_string())?;
    Ok(convert_with_keys(&file, None))
}

pub(super) fn import_sets(bytes: &[u8], encoding: Option<&str>) -> std::result::Result<Vec<(ReplacementSet, Vec<usize>)>, String> {
    let files = atn::parse_sets_with_encoding(bytes, encoding).map_err(|error| error.to_string())?;
    if bytes.starts_with(&12u32.to_be_bytes()) && files.iter().any(|file| file.warnings.iter().any(|warning| warning.ends_with(" trailing bytes ignored"))) {
        return Err("trailing data after the legacy Actions set".to_string());
    }
    Ok(files
        .iter()
        .map(|file| {
            let mut unsupported_rows = Vec::new();
            let set = convert_with_keys(file, Some(&mut unsupported_rows));
            (set, unsupported_rows)
        })
        .collect())
}

fn convert_with_keys(file: &AtnFile, unsupported_rows: Option<&mut Vec<usize>>) -> ReplacementSet {
    let keys = file
        .actions
        .iter()
        .enumerate()
        .filter(|(_, action)| action.function_key > 0)
        .map(|(index, action)| (index, function_key_name(action.function_key, action.shift, action.command)))
        .collect();
    ReplacementSet { imported: convert_set(file, unsupported_rows), keys }
}

fn convert_set(file: &AtnFile, mut unsupported_rows: Option<&mut Vec<usize>>) -> Imported {
    let set = file.name.to_string_lossy();
    let set = if set.trim().is_empty() { DEFAULT_SET.to_string() } else { clip_name(&set) };
    let mut out = Imported { set: set.clone(), warnings: file.warnings.clone(), encoding: file.encoding.clone(), ..Default::default() };
    for (row, a) in file.actions.iter().enumerate() {
        let action = convert_action(file, a, &set, &mut out.unsupported, unsupported_rows.is_some());
        if let Some(owners) = unsupported_rows.as_deref_mut() {
            owners.resize(out.unsupported.len(), row);
        }
        if a.function_key > 0 {
            out.function_keys.push((action.name.clone(), function_key_name(a.function_key, a.shift, a.command)));
        }
        out.actions.push(action);
    }
    out
}

// ------------------------------------------------------------------ export

/// A step Save Actions could not express as a Photoshop event.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Skipped {
    pub action: String,
    pub step: usize,
    pub id: String,
}

pub(super) fn export_item(id: &str, params: &Value, set: &str) -> Option<AtnItem> {
    if id == super::MENU_ITEM {
        return super::menu_item::export(params);
    }
    if id == PHOTOSHOP_STEP {
        if super::jbool(params, "unexportable").unwrap_or(false) {
            return None;
        }
        let event = jstr(params, "event")?;
        let event = match params.get("eventKind") {
            Some(Value::String(kind)) if kind == "code" => AtnEvent::Code(event.as_bytes().try_into().ok()?),
            Some(Value::String(kind)) if kind == "name" => AtnEvent::name(event),
            Some(_) => return None,
            // Older PhotoCraft action data did not retain the event kind. Keep its previous
            // best-effort export behavior for compatibility.
            None => match event.as_bytes() {
                [a, b, c, d] => AtnEvent::Code([*a, *b, *c, *d]),
                _ => AtnEvent::name(event),
            },
        };
        let descriptor = match params.get("descriptor") {
            Some(Value::String(b64)) => Some(Descriptor::from_bytes(&photocraft_paint::tile::b64_decode(b64)?).ok()?),
            None | Some(Value::Null) => None,
            Some(_) => return None,
        };
        return Some(AtnItem { event, dictionary: dictionary_bytes(params), descriptor, ..Default::default() });
    }
    let mut params = params.clone();
    if (id == "actions.play" || id == "actions.conditional") && params.get("set").is_none_or(Value::is_null) {
        params["set"] = json!(set);
    }
    let (e, descriptor) = event_and_descriptor(id, &params)?;
    // A Filter Gallery effect loaded from its own event saves back as that event (#10592).
    if e.code == "GEfc"
        && let Some((event, name)) = super::steps_gallery::recorded_event(id, &params)
    {
        return Some(AtnItem { event, dictionary: name, descriptor: Some(descriptor), ..Default::default() });
    }
    if let Some((event, dictionary)) = super::steps_work_path::exported_event(id, &params) {
        return Some(AtnItem { event, dictionary, descriptor: Some(descriptor), ..Default::default() });
    }
    let event = if id == "path.set" || e.code.is_empty() { AtnEvent::name(e.name) } else { AtnEvent::Code(e.code.as_bytes().try_into().ok()?) };
    let omit_descriptor = super::steps_stack::without_descriptor(id, &params) || super::steps_video::omitted(id, &params);
    let descriptor = (!omit_descriptor).then_some(descriptor);
    // An imported Camera Raw Filter step saves under the panel name it was recorded with.
    let dictionary =
        (id == crate::lens_cmds::RAW).then(|| super::steps_image::recorded_panel_name(&params)).flatten().unwrap_or_else(|| e.label.as_bytes().to_vec());
    Some(AtnItem { event, dictionary, descriptor, ..Default::default() })
}

/// Photoshop applies only the rename when a Set mixes it with opacity or blend mode (#8304):
/// write each layer property separately, renaming last so named references still resolve. A
/// `.atn` reference is also one target, so a `layer.setProps` step that named `layers` exports
/// as one Set per layer, each referenced by Photoshop's layer id: an edit that accepted the
/// list must not replay on the active layer alone (#7246). The list is split into one-target
/// params before the step maps, so the keyed check that refuses the keys the `.atn` adapters
/// cannot write (#7196) sees a mapped one. A step unable to represent the whole list exactly
/// (an id beyond `Idnt`'s u32; a rename of several layers, which PhotoCraft itself refuses)
/// comes back as `None`, to refuse or skip the source step. `"selectedNonBackground"` (the
/// opacity keys with several layers selected) writes the Set of the target layers, the step
/// Photoshop records for that keystroke and applies to every selected layer.
fn export_items(id: &str, params: &Value, set: &str) -> Option<Vec<AtnItem>> {
    if id == "layer.setProps" {
        match params.get("layers") {
            Some(Value::Array(ids)) => return layer_set_items(ids, params, set),
            Some(Value::String(target)) if target == "selectedNonBackground" && params.get("name").is_none_or(Value::is_null) => {
                let mut p = params.clone();
                let obj = p.as_object_mut()?;
                obj.remove("layers");
                obj.remove("layer");
                return item_property_split(export_item(id, &p, set)?);
            }
            Some(v) if !v.is_null() => return None,
            _ => {}
        }
    }
    let item = export_item(id, params, set)?;
    if id != "layer.setProps" {
        return Some(vec![item]);
    }
    item_property_split(item)
}

/// One Set per layer of an explicit `layers` list, by Photoshop's ever-present layer id.
fn layer_set_items(ids: &[Value], params: &Value, set: &str) -> Option<Vec<AtnItem>> {
    if ids.is_empty() || (params.get("name").is_some() && ids.len() > 1) {
        return None;
    }
    let mut items = Vec::new();
    for v in ids {
        let layer = v.as_u64().filter(|n| *n <= u32::MAX as u64)?;
        let mut p = params.clone();
        let obj = p.as_object_mut()?;
        obj.remove("layers");
        obj.insert("layer".into(), Value::Number(serde_json::Number::from(layer)));
        items.extend(item_property_split(export_item("layer.setProps", &p, set)?)?);
    }
    Some(items)
}

/// One item per property of one `Lyr ` target, renaming last so named references resolve
/// when the whole Set replays (#8304).
fn item_property_split(item: AtnItem) -> Option<Vec<AtnItem>> {
    let descriptor = item.descriptor.as_ref()?;
    let properties = get_obj(descriptor, "T   ")?;
    if properties.items.len() <= 1 {
        return Some(vec![item]);
    }
    let target = descriptor.get("null")?.clone();
    let mut items = Vec::with_capacity(properties.items.len());
    for (key, value) in properties.items.iter().filter(|(k, _)| !k.is("Nm  ")).chain(properties.items.iter().filter(|(k, _)| k.is("Nm  "))) {
        let mut property = properties.clone();
        property.items = vec![(key.clone(), value.clone())];
        let descriptor = desc("null").with("null", target.clone()).with("T   ", D::Descriptor(property));
        items.push(AtnItem { descriptor: Some(descriptor), ..item.clone() });
    }
    Some(items)
}

/// An action's key as a shortcut string: `F5`, with Photoshop's Shift and Command options
/// `Shift+F5`, `Cmd+F5` or `Cmd+Shift+F5` (#7646).
pub fn function_key_name(key: u16, shift: bool, command: bool) -> String {
    format!("{}{}F{key}", if command { "Cmd+" } else { "" }, if shift { "Shift+" } else { "" })
}

/// The `.atn` function key (1…15), Shift and Command of a shortcut string, or `None` for
/// anything else.
pub fn parse_function_key(key: &str) -> Option<(u16, bool, bool)> {
    let (mut shift, mut command) = (false, false);
    let mut rest = key;
    loop {
        if let Some(r) = rest.strip_prefix("Cmd+").filter(|_| !command) {
            (command, rest) = (true, r);
        } else if let Some(r) = rest.strip_prefix("Shift+").filter(|_| !shift) {
            (shift, rest) = (true, r);
        } else {
            break;
        }
    }
    let n = rest.strip_prefix('F')?.parse::<u16>().ok().filter(|n| (1..=15).contains(n))?;
    Some((n, shift, command))
}

/// The exported actions' names, alone and with their sets, so each call is checked once.
struct ExportTargets<'a> {
    names: std::collections::HashSet<&'a str>,
    scopes: std::collections::HashSet<(&'a str, &'a str)>,
}

impl<'a> ExportTargets<'a> {
    fn new(actions: &[&'a Action]) -> Self {
        let mut out = Self { names: Default::default(), scopes: Default::default() };
        for &action in actions {
            out.names.insert(&action.name);
            if let Some(set) = action.set.as_deref() {
                out.scopes.insert((set, &action.name));
            }
        }
        out
    }

    fn internal(&self, name: &str, scope: Option<&str>) -> bool {
        scope.map_or_else(|| self.names.contains(name), |scope| self.scopes.contains(&(scope, name)))
    }
}

/// ATN calls name their action within a set: a call to an action the file holds names the set the
/// file is written as, so it still reaches that action when the file loads elsewhere.
fn export_targeted_items(id: &str, params: &Value, set: &str, targets: &ExportTargets<'_>) -> Option<Vec<AtnItem>> {
    let fields: &[(&str, &str)] = match id {
        "actions.play" => &[("action", "set")],
        "actions.conditional" => &[("then", "thenSet"), ("else", "elseSet")],
        _ => return export_items(id, params, set),
    };
    let mut params = params.clone();
    for (name, scope) in fields {
        if let Some(target) = params.get(*name).and_then(Value::as_str) {
            let explicit = params.get(*scope).filter(|value| !value.is_null()).or_else(|| params.get("set").filter(|value| !value.is_null()));
            // A Conditional can carry an indexed set; exporting a matching name must not turn
            // that explicit index into an unqualified or local call.
            if id == "actions.conditional" && explicit.is_some_and(|value| !value.is_string()) {
                continue;
            }
            let original_scope = explicit.and_then(Value::as_str);
            if targets.internal(target, original_scope) {
                params[*scope] = json!(set);
            }
        }
    }
    export_items(id, &params, set)
}

/// The `.atn` bytes of `actions` as the set `set`. `function_keys` gives an action's key by its
/// index in `actions` (`F1`…`F15`, with `Shift+` and `Cmd+` as [`function_key_name`] writes them). Steps with no
/// Photoshop equivalent are kept as PhotoCraft library events unless `skip_unsupported`.
pub fn export(
    set: &str,
    actions: &[&Action],
    function_keys: &[(usize, String)],
    skip_unsupported: bool,
) -> std::result::Result<(Vec<u8>, Vec<Skipped>), String> {
    let targets = ExportTargets::new(actions);
    let mut skipped = Vec::new();
    let mut file = AtnFile { name: UnicodeString::new_nul(set), expanded: true, actions: Vec::new(), warnings: Vec::new(), ..Default::default() };
    for (at, a) in actions.iter().enumerate() {
        // The shared Button Mode palette is in ATN header order.
        let color = (0u16..)
            .zip(ActionColor::ALL)
            .find_map(|(index, color)| (color == a.color).then_some(index))
            .ok_or_else(|| format!("action `{}` has a color with no ATN index", a.name))?;
        let mut out = AtnAction { name: UnicodeString::new_nul(&a.name), expanded: false, color, ..Default::default() };
        if let Some((n, shift, command)) = function_keys.iter().find(|(index, _)| *index == at).and_then(|(_, key)| parse_function_key(key)) {
            (out.function_key, out.shift, out.command) = (n, shift, command);
        }
        for (i, ActionStep { command: id, params }) in a.steps.iter().enumerate() {
            let items = match export_targeted_items(id, params, set, &targets) {
                Some(items) => items,
                None => {
                    if skip_unsupported {
                        skipped.push(Skipped { action: a.name.clone(), step: i, id: id.clone() });
                        continue;
                    }
                    // A known adapter refusing these parameters means it cannot express the step
                    // faithfully. Keep that error contract; only PhotoCraft-only command IDs use the
                    // library event as a portable representation.
                    if (id == PHOTOSHOP_STEP && super::jbool(params, "unexportable").unwrap_or(false))
                        || (id == crate::lens_cmds::RAW && super::jbool(params, super::CAMERA_RAW_UNEXPORTABLE).unwrap_or(false))
                    {
                        return Err(format!(
                            "step {} of `{}` (`{id}`) omitted an oversized descriptor on import and cannot be exported faithfully; pass \"skipUnsupported\": true to leave it out",
                            i + 1,
                            a.name
                        ));
                    }
                    // A Flame step its recorded text can't hold keeps PhotoCraft's own event (#30317).
                    // So does a Save Selection the Photoshop events can't hold (a custom overlay, another
                    // document, a channel by index): it saved as that event before they were mapped.
                    if has_photoshop_adapter(id)
                        && !super::steps_flame::refused_stays_native(id)
                        && !super::steps_work_path::refused_stays_native(id, params)
                        && id != "select.saveSelection"
                    {
                        let step_name = match params.get("layer") {
                            Some(Value::Number(n)) => format!("`{id}` with numeric layer {n}"),
                            _ => format!("`{id}`"),
                        };
                        return Err(format!(
                            "step {} of `{}` ({step_name}) has no Photoshop equivalent; pass \"skipUnsupported\": true to leave it out",
                            i + 1,
                            a.name
                        ));
                    }
                    if !portable_command(id, Some(params)) {
                        return Err(format!(
                            "native action command `{id}` is not permitted in a portable Actions file; pass \"skipUnsupported\": true to leave it out"
                        ));
                    }
                    vec![native_item(id, params).ok_or_else(|| format!("step {} of `{}` cannot be stored as a PhotoCraft library event", i + 1, a.name))?]
                }
            };
            if let Some(error) = items.iter().find_map(|item| read_native(item).err()) {
                if skip_unsupported {
                    skipped.push(Skipped { action: a.name.clone(), step: i, id: id.clone() });
                    continue;
                }
                return Err(error);
            }
            if skip_unsupported && items.iter().any(|item| item.event.is(PHOTOCRAFT_COMMAND_EVENT)) {
                skipped.push(Skipped { action: a.name.clone(), step: i, id: id.clone() });
                continue;
            }
            for mut item in items {
                item.enabled = a.step_enabled(i);
                item.with_dialog = a.dialogs.contains(&i);
                item.dialog_options = if item.with_dialog { 2 } else { 0 };
                out.items.push(item);
            }
        }
        file.actions.push(out);
    }
    let bytes = atn::write(&file).map_err(|e| e.to_string())?;
    Ok((bytes, skipped))
}

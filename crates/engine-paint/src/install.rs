//! This crate's command tables and hooks, and the install for a process that uses this crate
//! and core (this crate's own tests). `photocraft_engine::install()` installs them with every
//! other engine crate's.

use std::sync::OnceLock;

use photocraft_engine_core::registry::{self, Install, Table};

use crate::{Result, Session};

/// This crate's command tables with their names, in the app's registry order
/// (`crates/engine/src/install/command_ids.txt`).
const TABLES: &[Table] = &[
    ("paint::edit_menu", crate::cmd::table::paint::edit_menu::specs),
    ("paint::stroke", crate::cmd::table::paint::stroke::specs),
    ("brush_cmds", crate::brush_cmds::specs),
    ("eraser_cmds", crate::eraser_cmds::specs),
    ("retouch_cmds", crate::retouch_cmds::specs),
    ("adjustment_brush_cmds", crate::adjustment_brush_cmds::specs),
    ("selection_brush_cmds", crate::selection_brush_cmds::specs),
    ("redeye_cmds", crate::redeye_cmds::specs),
    ("paint_cmds", crate::paint_cmds::specs),
    ("fill_key_cmds", crate::fill_key_cmds::specs),
    ("face_cmds", crate::face_cmds::specs),
    ("sampler_cmds", crate::sampler_cmds::specs),
    ("brush_key_cmds", crate::brush_key_cmds::specs),
    ("stamp_cmds", crate::stamp_cmds::specs),
    ("pick_cmds", crate::pick_cmds::specs),
];

/// This crate's commands whose doc does not yet name every key they read (the engine's own tests
/// pass them more): not checked until their doc is completed. The list may only shrink.
const INCOMPLETE: &[&str] = &[
    "brush.mixer.sample",
    "edit.fill",
    "edit.fillForeground",
    "paint.artHistoryBrush",
    "paint.backgroundEraser",
    "paint.blur",
    "paint.bucket",
    "paint.burn",
    "paint.cloneStamp",
    "paint.colorReplacement",
    "paint.dodge",
    "paint.healingBrush",
    "paint.historyBrush",
    "paint.mixerBrush",
    "paint.patternStamp",
    "paint.pencil",
    "paint.redEye",
    "paint.sharpen",
    "paint.smudge",
    "paint.sponge",
    "paint.spotHealing",
    "paint.stroke",
];

/// This crate's command tables.
pub fn command_tables() -> &'static [Table] {
    TABLES
}

/// This crate's pipeline hooks. Each is the only hook of its stage, so the order the engine
/// crates' `register`s run in doesn't change what they do.
pub fn register(install: &mut Install) {
    install.incomplete.push(INCOMPLETE);
    let hooks = &mut install.hooks;
    hooks.coalesce_journal.push(crate::brush_cmds::coalesce_journal);
    hooks.after_command.push(crate::brush_cmds::wear_tip);
    hooks.check_params.push(crate::adjustment_brush_cmds::check_params);
    // Refuse eraser and Patch targets at admission so an invalid stroke leaves a floating selection in place.
    // The Gradient's Indexed Color (#17536) and RGB 32-bit mode (#17531) refusals are checked there too, for the same reason.
    hooks.admit.push(|s, id, params| {
        // The Magic Eraser in Quick Mask (#31477), on a layer mask or an alpha channel (#34062), likewise.
        if id == "paint.magicEraser"
            && let Some(why) = crate::eraser_cmds::magic_eraser_press_refusal(s, params)
        {
            return Err(crate::EngineError::Other(why.into()));
        }
        // The Red Eye tool's refusals (a mask or channel target, an adjustment layer, several selected
        // layers), likewise (#12574).
        if id == "paint.redEye" {
            return crate::redeye_cmds::target_refusal(s, params);
        }
        // Adjustment Brush's Add new adjustment, for a kind the document can't take, likewise.
        if id == crate::adjustment_brush_cmds::ADD_LAYER {
            return crate::adjustment_brush_cmds::add_layer_admit(s, id, params);
        }
        let refusal = match id {
            // After the mode and target refusals, a locked layer before a generative one, as the commands do.
            "paint.magicEraser" => match s.active().and_then(|st| crate::eraser_cmds::magic_eraser_refusal(&st.doc)) {
                Some(why) => Some(why),
                None => return crate::eraser_cmds::target_layer_refusal(s, params).map_or(Ok(()), Err),
            },
            "paint.backgroundEraser" => match s
                .active()
                .and_then(|st| crate::eraser_cmds::background_eraser_refusal(&st.doc))
                .or_else(|| crate::eraser_cmds::background_eraser_target_refusal(s, params))
            {
                Some(why) => Some(why),
                None => return crate::eraser_cmds::target_layer_refusal(s, params).map_or(Ok(()), Err),
            },
            "paint.gradient" => return crate::paint_cmds::gradient_mode_refusal(s, params),
            "paint.bucket" => return crate::paint_cmds::bucket_mode_refusal(s, &crate::channel_cmds::inject_target(s, id, params.clone())),
            "paint.spotHealing" => return crate::retouch_cmds::spot_healing_admit(s, params),
            "paint.outlineFill" => {
                let params = crate::channel_cmds::inject_target(s, id, params.clone());
                // The `path` form refuses all it can without painting here, the points form its modes and a `historyName` it does not take.
                return if params.get("path").is_some_and(|v| !v.is_null()) {
                    crate::paint_cmds::path_shape_refusal(s, &params)
                } else {
                    crate::paint_cmds::points_history_name_refusal(&params).and_then(|()| crate::paint_cmds::outline_fill_mode_refusal(s, &params))
                };
            }
            // The Patch tool's refusals that need no geometry, before a floating selection drops (CodeRabbit on #16178).
            "paint.patch" => crate::retouch_cmds::patch_admit_refusal(s, &crate::channel_cmds::inject_target(s, id, params.clone())),
            // The Remove tool's Indexed Color refusal (#32973), here so a floating selection stays; planning keeps its own.
            "paint.remove" => return crate::retouch_cmds::remove_indexed_refusal(s, &crate::channel_cmds::inject_target(s, id, params.clone())),
            _ => None,
        };
        refusal.map_or(Ok(()), |why| Err(crate::EngineError::Other(why.into())))
    });
}

/// Install core's commands and this crate's for the process. Later calls return the first call's result.
pub fn install() -> Result<()> {
    static INSTALLED: OnceLock<Result<()>> = OnceLock::new();
    INSTALLED
        .get_or_init(|| {
            let mut install = Install::default();
            install.commands.extend_from_slice(photocraft_engine_core::command_tables());
            install.commands.extend_from_slice(TABLES);
            photocraft_engine_core::register(&mut install);
            register(&mut install);
            registry::install(install)
        })
        .clone()
}

/// A session with core's commands and this crate's installed: what this crate's tests start from.
pub fn session() -> Session {
    // A conflicting install reports itself at the session's first command.
    let _ = install();
    Session::new()
}

#[cfg(test)]
mod tests {
    use photocraft_engine_core::param_schema;

    use super::{INCOMPLETE, install};

    #[test]
    fn incomplete_docs_are_registered_closed_docs() {
        install().unwrap();
        for id in INCOMPLETE {
            let spec = photocraft_engine_core::commands::find(id).unwrap_or_else(|| panic!("{id} is not registered"));
            assert!(param_schema::of(spec).is_some_and(|p| !p.open()), "{id}: open or unparsed docs are not checked anyway");
            assert!(photocraft_engine_core::is_incomplete(id), "{id} is on the installed list");
        }
        assert!(INCOMPLETE.windows(2).all(|w| w[0] < w[1]), "sorted, no duplicates");
    }
}

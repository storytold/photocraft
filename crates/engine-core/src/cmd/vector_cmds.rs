//! Vector commands: shape layers (`shape.*`), document paths (`path.*`, Paths panel), selection ⇄
//! path, and layer vector masks (`layer.vectorMask.*`).
//!
//! Coordinates are document pixels. Paths in parameters and results use a compact JSON form:
//!
//! ```json
//! {"subpaths":[{"closed":true,"op":"combine|subtract|intersect|exclude",
//!               "knots":[[x,y], {"anchor":[x,y],"in":[x,y],"out":[x,y],"smooth":true}, …]}],
//!  "fillRule":"nonzero|evenodd", "inverted":false}
//! ```
//!
//! A knot given as `[x, y]` is a corner with retracted handles; `in`/`out` default to the
//! anchor. The serde form of `photocraft_doc::Path` is accepted too. Colours are `"#rrggbb"`,
//! `"#rrggbbaa"` or `[r,g,b,a]` (0..1); opacities are percentages (0..100).
//!
//! Every edit re-renders the shape layer's cache with `photocraft-vector` in one undoable step.
//! PSD blocks stay byte-identical while they still decode to the model (see `photocraft-io`).

use photocraft_algo::selection::{self as sel, SelectionMode};
use photocraft_color::{BlendMode, Color};
use photocraft_doc::{
    ClippingPath, Document, Fill, FillRule, GradientStyle, Knot, Layer, LayerContent, LayerId, LineCap, LineJoin, LiveShape, NamedPath, Path, PathOp,
    ShapeLayer, ShapeStroke, StrokeAlign, Subpath, VectorMask,
};
use photocraft_geom::{Affine, Point, Rect};
use photocraft_vector as vector;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, parse_blend};
use crate::{EngineError, Result, Session};

/// Keys PSD uses for a shape layer's vector data; dropped when a shape is rasterized.
pub(crate) const SHAPE_BLOCKS: [&[u8; 4]; 8] = [b"vmsk", b"vsms", b"vogk", b"vstk", b"vscg", b"SoCo", b"GdFl", b"PtFl"];

pub fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

pub fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn has_layer(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    d.active_layer.filter(|id| d.doc.layer(*id).is_some()).map(|_| ()).ok_or_else(|| "no active layer".into())
}

fn has_selection(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| d.doc.selection.is_some()).map(|_| ()).ok_or_else(|| "no selection".into())
}

// ---------------------------------------------------------------------------
// Specs
// ---------------------------------------------------------------------------

/// The commands that turn a path into a selection.
pub(crate) const MAKE_SELECTION_IDS: [&str; 4] = ["path.toSelection", "path.addToSelection", "path.subtractFromSelection", "path.intersectWithSelection"];

/// Params of the Layer › Combine Shapes operations.
const COMBINE_PARAMS: &str = r##"{"layer":id?,"subpath":index? (default all but the first)} (no layer/subpath and two or more shape layers selected: merges them into the top-most, whose components above the bottom layer's take the operation)"##;

pub(crate) const PATH_FORM: &str = r##"path: {"subpaths":[{"closed":bool=true,"op":"combine|subtract|intersect|exclude","knots":[[x,y] | {"anchor":[x,y],"in":[x,y],"out":[x,y],"smooth":bool}]}],"fillRule":"nonzero|evenodd","inverted":bool}"##;

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $params:expr, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: None, params: $params, enabled: $en, run: $run, journal: true }
    };
}

mod params;
mod paths;
mod shape;
mod vector_mask;

pub use params::layer_id;
pub use params::nums;
pub use params::op_from;
pub use params::pt;
pub use params::{parse_path, parse_stroke, path_json};
pub use paths::MAKE_SELECTION;
pub use paths::PEN_STEP_NAMES;
pub use paths::STROKE_PATH_TOOLS;
pub(crate) use paths::admit_stroke_tool;
pub(crate) use paths::check_params;
pub use paths::is_work;
pub(crate) use paths::make_selection_subpaths_refusal;
pub use paths::make_selection_values;
pub use paths::names_layer;
pub use paths::path_mut;
use paths::{
    clipping_path_clear, clipping_path_set, path_delete, path_fill, path_rename, path_set, path_stroke, path_to_selection, path_to_selection_with_mode,
    path_transform, paths_list, resolve_path_for, select_to_work_path,
};
pub use shape::MODIFY_COLOR_FILL;
pub use shape::bake_path;
pub(crate) use shape::combine_selection_refusal;
pub use shape::with_shape;
use shape::{
    can_paste_shape_fill, can_paste_shape_stroke, combine_shapes, copy_shape_fill, copy_shape_stroke, has_path_shape, has_shape_fill, has_shape_stroke,
    merge_components, paste_shape_fill, paste_shape_stroke, path_to_shape, round_corners, selection_to_shape, shape_create, shape_edit, shape_info,
    shape_rasterize,
};
pub use shape::{
    line_end_dragged, line_frame_min_size, line_frame_scale, line_frame_size, line_side_dragged, line_sides, preview_shape_stroke, refresh_shape, shape_path,
    transform_shape, translate_vectors,
};
pub(crate) use shape::{map_path, map_shape, shift_shape, translate_vectors_wrapped};
pub use shape::{shape_attributes_paste_refusal, shape_look_locked};
pub(crate) use vector_mask::vector_mask_apply_refusal;
pub use vector_mask::{VectorMaskDropTarget, vector_mask_drop_target};
use vector_mask::{
    toggle_vector_mask, vector_mask_add, vector_mask_apply, vector_mask_delete, vector_mask_edit, vector_mask_info, vector_mask_move, vector_mask_rasterize,
    with,
};

pub fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

pub fn specs() -> Vec<CommandSpec> {
    let stroke = r##""stroke":{"width":px,"color":"#rrggbb"|fill,"opacity":0..100,"align":"inside|center|outside","cap":"butt|round|square","join":"miter|round|bevel","miterLimit":n,"dashes":[multiples of width],"dashOffset":n}|null"##;
    let fill = r##""fill":"#rrggbb"|[r,g,b,a]|{"gradient":{"stops":[[t,"#hex"|[r,g,b,a]|stored Color]],"angle":deg,"scale":%,"aspectRatio":1..20?,"style":"linear|radial|angle|reflected|diamond","reverse":bool,"opacityStops":[[t,0..1]]?,"midpoints":[0..1]?,"offset":[x,y]?,"dither":bool?,"align":bool?}}|{"pattern":name}|null (no fill)"##;
    vec![
        spec!(
            "shape.create",
            "New Shape Layer",
            ["Layer", "New"],
            leak(format!(
                r##"{{"kind":"rect|roundedRect|ellipse|triangle|polygon|star|line|path"="rect","rect":[x,y,w,h] (rect/roundedRect/ellipse/triangle/polygon/star),"radii":[tl,tr,br,bl]|r (roundedRect=10),"sides":3..100=5,"starRatio":0..1 (star=0.5),"cornerRadius":px=0 (triangle and polygon: rounds every vertex, star: its outer points; a triangle fills its rect, apex at the top centre),"from":[x,y],"to":[x,y],"weight":px=1 (line),"arrowStart":bool=false,"arrowEnd":bool=false,"arrowWidth":px=52,"arrowLength":px=50,"arrowConcavity":-50..50=0 (line; rounded to a whole percent),"path":{{…}} (kind path),{fill}=foreground,{stroke}=none,"useAlignedRendering":bool (new layer: false; addTo: preserve target when omitted),"name":str?,"addTo":layerId? + "op":"combine|subtract|intersect|exclude" (append to an existing shape layer)}} → shape.info. {PATH_FORM}"##
            )),
            has_doc,
            shape_create
        ),
        spec!(
            "shape.edit",
            "Edit Shape",
            [],
            leak(format!(
                r##"{{"layer":id?,"path":{{…}}? (replaces; drops live shape),"kind":str?,"rect":[x,y,w,h]?,"radii":[tl,tr,br,bl]|r?,"sides":n?,"starRatio":r?,"cornerRadius":px?,"historyName":str? ("Edit Shape" forces the generic label. Omission or null uses the normal label.),"from":[x,y]?,"to":[x,y]?,"weight":px? (live-shape params regenerate the path),"arrowStart":bool?,"arrowEnd":bool?,"arrowWidth":px?,"arrowLength":px?,"arrowConcavity":-50..50? (line arrows),"scaleLength":{{"factor":n,"keep":"from|to|middle"}}? (makes a live line factor times as long along its own direction, keeping that point; weight and arrowhead width stay, an arrowhead length scales with it; stops at 1 px or the arrowheads' minimum; linked layer and vector masks go with it; a locked position refuses it; not with geometry params, path, move or transform),"scaleThickness":{{"factor":n,"keep":"left|right|middle"}}? (makes a live line factor times as thick across its own direction, keeping that side seen from start to end; an arrowhead's width scales with it, lengths stay; a negative factor passes over to the other side; the weight and the arrowhead width each stop at 0.1 px, or stay when thinner already; linked layer and vector masks go with it; a locked position refuses it; not with scaleLength, geometry params, path, move or transform),"move":[dx,dy]?,"transform":[a,b,c,d,e,f]?,"op":"combine|…"? + "subpath":index? (default all but the first),"fillRule":"nonzero|evenodd"?,{fill}?,{stroke}? (merged into the current stroke),"gradientStop":{{"paint":"fill|stroke","index":n,"color":[r,g,b]}}? (one stop by location, RGB channels 0..1),"useAlignedRendering":bool?,"name":str?,"stepName":"Drag Paths|Transform Path|Modify Color Fill Layer|Freeform Pen"|a Pen step name? (History step name; Path Selection sends Drag Paths when it drags the whole shape, the Curvature Pen its click's name while it draws the shape, the Line tool's handles Transform Path with `scaleLength` or `scaleThickness`, Layer Content Options' colour picker "Modify Color Fill Layer" with a `fill`, a Freeform Pen stroke that continues the shape "Freeform Pen" with a `path`; default "Edit Shape" or the edit's own name; any other value is refused)}} → shape.info"##
            )),
            has_layer,
            shape_edit
        ),
        CommandSpec {
            id: "shape.info",
            label: "Shape Layer Info",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?} → {layer,name,kind,path,fill,stroke,useAlignedRendering,live,bounds:[x,y,w,h]}"##,
            enabled: has_layer,
            run: |s, p| {
                let id = layer_id(s, p)?;
                shape_info(s, id)
            },
            journal: false,
        },
        // No menu path: Layer › Rasterize has its own Shape entry, `layer.rasterize.shape` (#30594).
        spec!("shape.rasterize", "Rasterize Shape", [], r##"{"layer":id?}"##, has_layer, shape_rasterize),
        CommandSpec {
            id: "path.list",
            label: "List Paths",
            menu: &[],
            shortcut: None,
            params: r##"{} → {paths:[{name,knots,subpaths}],workPath,clippingPath,layerPath (active layer's shape path / vector mask),typePath (active type layer's Type Path, if it is on a path)}"##,
            enabled: has_doc,
            run: |s, _| paths_list(s),
            journal: false,
        },
        CommandSpec {
            id: "path.info",
            label: "Path Info",
            menu: &[],
            shortcut: None,
            params: r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work"} → {name,path}"##,
            enabled: has_doc,
            run: |s, p| {
                let name = p.get("name").and_then(Value::as_str);
                let path = resolve_path_for(s, p)?;
                Ok(json!({ "name": name.unwrap_or("work"), "path": path_json(&path) }))
            },
            journal: false,
        },
        spec!(
            "path.set",
            "Set Path",
            [],
            leak(format!(
                r##"{{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"="work","path":{{…}},"op":"combine|subtract|intersect|exclude"? (append to the existing path with this op instead of replacing),"historyName":str? (a Pen step or drawing tool label, or "Drag Paths", which Path Selection sends when it drags a whole saved path)}}. {PATH_FORM}"##
            )),
            has_doc,
            path_set
        ),
        spec!(
            "path.delete",
            "Delete Path",
            [],
            r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"="work" (with "layer": the layer's vector mask),"layer":id? (with "name":"layer"),"historyName":"Delete Selection"? (the step Edit > Clear makes; not with "layer")}"##,
            has_doc,
            path_delete
        ),
        spec!(
            "path.transform",
            "Free Transform Path",
            [],
            r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work","layer":id? (with layer target),"vectorMask":bool=false (with the layer target: its vector mask's path, not a shape layer's path),"anchors":[[subpath,knot]×…] (Free Transform Points: only these anchors, each with its own handles, follow the map, and translate/scale/angle and the Distort/Warp frame use their bounds; one "Transform Points" step unless `stepName` names it),"matrix":[a,b,c,d,e,f] | "quad":[[x,y]×4] (Distort/Perspective: where the frame's corners go, clockwise from top-left) | "style"|"mesh"|"warp":… (Warp, as edit.transform.warp) | "translateX":px?,"translateY":px?,"scaleX":factor?,"scaleY":factor?,"angle":degrees?,"rect":[x0,y0,x1,y1]? (the quad's or warp's frame; default = the bounds of what is transformed),"stepName":"Rotate"|"Transform Path"? (History step name: "Rotate" for a whole path's rotation, "Transform Path" also with `anchors`, as for a whole component; default "Transform Path", with `anchors` "Transform Points"; any other value is refused)} (numeric transforms pivot on those bounds' center)"##,
            has_doc,
            path_transform
        ),
        spec!(
            "path.clippingPath.set",
            "Clipping Path",
            [],
            r##"{"name":savedPathName,"flatness":0..100=0} (PSD export clipping path)"##,
            has_doc,
            clipping_path_set
        ),
        spec!("path.clippingPath.clear", "Clear Clipping Path", [], r##"{}"##, has_doc, clipping_path_clear),
        spec!("path.style.copyFill", "Copy Fill", [], r##"{} (copies active shape layer fill)"##, has_shape_fill, copy_shape_fill),
        spec!("path.style.copyStroke", "Copy Complete Stroke", [], r##"{} (copies active shape layer stroke)"##, has_shape_stroke, copy_shape_stroke),
        spec!(
            "path.style.pasteFill",
            "Paste Fill",
            [],
            r##"{"layer":id?} (pastes copied fill onto active shape layer)"##,
            can_paste_shape_fill,
            paste_shape_fill
        ),
        spec!(
            "path.style.pasteStroke",
            "Paste Complete Stroke",
            [],
            r##"{"layer":id?} (pastes copied stroke onto active shape layer)"##,
            can_paste_shape_stroke,
            paste_shape_stroke
        ),
        spec!(
            "path.rename",
            "Rename Path",
            [],
            r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"="work","to":str} (renaming the work path saves it)"##,
            has_doc,
            path_rename
        ),
        // ⌘↩ / Ctrl+Enter, as in Photoshop (the UI loads the path selected in the Paths panel, #306).
        CommandSpec {
            id: "path.toSelection",
            label: "Make Selection from Path",
            menu: &[],
            shortcut: Some("Cmd+Enter"),
            params: r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work","subpaths":[int]? (select only these subpaths of the path, by index; default all),"feather":px=0,"antiAlias":bool=true,"mode":"replace|add|subtract|intersect"="replace","remember":bool=true (feather left out: the last one used; values given are kept)}"##,
            enabled: has_doc,
            run: path_to_selection,
            journal: true,
        },
        // ⌘⇧↩ / Ctrl+Shift+Enter adds the path to the selection, ⌘⌥↩ / Ctrl+Alt+Enter subtracts it.
        CommandSpec {
            id: "path.addToSelection",
            label: "Add Path to Selection",
            menu: &[],
            shortcut: Some("Cmd+Shift+Enter"),
            params: r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work","subpaths":[int]? (select only these subpaths of the path, by index; default all),"feather":px=0,"antiAlias":bool=true,"mode":json?} (uses "add" and ignores any supplied mode)"##,
            enabled: has_doc,
            run: |s, p| path_to_selection_with_mode(s, p, "add"),
            journal: true,
        },
        CommandSpec {
            id: "path.subtractFromSelection",
            label: "Subtract Path from Selection",
            menu: &[],
            shortcut: Some("Cmd+Alt+Enter"),
            params: r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work","subpaths":[int]? (select only these subpaths of the path, by index; default all),"feather":px=0,"antiAlias":bool=true,"mode":json?} (uses "subtract" and ignores any supplied mode)"##,
            enabled: has_doc,
            run: |s, p| path_to_selection_with_mode(s, p, "subtract"),
            journal: true,
        },
        // ⇧⌥⌘↩ / Ctrl+Alt+Shift+Enter intersects the path with the selection (#7726).
        CommandSpec {
            id: "path.intersectWithSelection",
            label: "Intersect Path with Selection",
            menu: &[],
            shortcut: Some("Cmd+Alt+Shift+Enter"),
            params: r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work","subpaths":[int]? (select only these subpaths of the path, by index; default all),"feather":px=0,"antiAlias":bool=true,"mode":json?} (uses "intersect" and ignores any supplied mode)"##,
            enabled: has_doc,
            run: |s, p| path_to_selection_with_mode(s, p, "intersect"),
            journal: true,
        },
        spec!(
            "path.toShape",
            "Make Shape from Path",
            [],
            leak(format!(
                r##"{{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work" (the Work Path becomes the shape's path; a saved path stays),"path":{{…}}? (inline; not with name),"consumeWorkPath":bool=false (with path: it was drawn into the Work Path, which goes),{fill}=foreground,{stroke}=none,"useAlignedRendering":bool=false,"layerName":str?}} → shape.info"##
            )),
            has_doc,
            path_to_shape
        ),
        spec!("select.toWorkPath", "Make Work Path", [], r##"{"tolerance":0.5..10 px=2} → {subpaths,knots}"##, has_selection, select_to_work_path),
        spec!(
            "path.fill",
            "Fill Path",
            [],
            r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work","subpaths":[int]? (fill only these subpaths of the path, by index; default all),"layer":id? (pixel layer, default active),"contents":"foreground|background|color|contentAware|pattern|history|black|gray|white"="color","color":"#rrggbb"=foreground (contents color),"colorAdaptation":bool=true (contents contentAware: fills the part of the selection inside the path from the selection's surroundings; needs a selection),"pattern":str? (contents pattern: id or name; default the first library pattern),"scale":1..1000=100 (pattern, %),"angle":deg=0 (pattern),"script":"brickFill|crossWeave|placeAlongPath|randomFill|spiral|symmetryFill"? (pattern: lays the tiles out as Edit › Fill would over the selection or the canvas; the path shows its part),"path":str? (script placeAlongPath|randomFill: the path the tiles follow, "work"|"layer"|a saved path's name),"seed":int=1 (script, contentAware),"patternScale":num?,"spacing":num?,"offsetBetweenRows":num?,"colorRandomness":0..1?,"brightnessRandomness":0..1?,"patternRotateAngle":num?,"density":num?,"minimumScaleFactor":num?,"maximumScaleFactor":num?,"maxDistanceFromPath":num?,"rotatePattern":bool?,"ringSpacing":num?,"patternSpacing":num?,"keepUpright":bool?,"adjustSpacingToFit":bool?,"angleFromPath":num?,"distanceFromPath":num?,"alternatePatterns":bool?,"scaleProgression":num?,"skipSymbolRotation":bool?,"symmetryType":1..33?,"translationAlongWidth":num?,"translationAlongHeight":num? (the script's values, as in edit.fill),"state":int? (contents history: a History panel row),"snapshot":int? (contents history: a snapshot; else the History panel's source),"opacity":0..100=100,"mode":"normal|multiply|…"="normal","preserveTransparency":bool=false,"feather":px=0,"antiAlias":bool=true}"##,
            has_layer,
            path_fill
        ),
        spec!(
            "path.stroke",
            "Stroke Path",
            [],
            r##"{"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"|"layer"="work","subpaths":[int]? (stroke only these subpaths of the path, by index; default all),"layer":id? (pixel layer),"tool":"brush|pencil|eraser|backgroundEraser|cloneStamp|patternStamp|healingBrush|spotHealingBrush|historyBrush|blur|sharpen|smudge|dodge|burn|sponge|colorReplacement|mixerBrush"="brush","simulatePressure":bool=false (taper both ends when the brush follows pen pressure),"size":0.5..5000 px?,"hardness":0..1?,"opacity":0..100?,"color":"#rrggbb"=foreground} (current brush settings otherwise; tools past the Eraser run their paint.* command along the path and take its params)"##,
            has_layer,
            path_stroke
        ),
        spec!(
            "layer.vectorMask.add",
            "Add Vector Mask",
            ["Layer", "Vector Mask"],
            r##"{"layer":id?,"path":{…}? | "saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"? (copy a document path),"hide":bool=false (Hide All = inverted)} → vector mask info. Without a path the mask reveals all."##,
            has_layer,
            |s, p| vector_mask_add(s, p, false)
        ),
        spec!(
            "layer.vectorMask.fromPath",
            "Vector Mask from Current Path",
            ["Layer", "Vector Mask"],
            r##"{"layer":id?,"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"="work"}"##,
            has_layer,
            |s, p| vector_mask_add(s, p, true)
        ),
        spec!(
            "layer.vectorMask.edit",
            "Edit Vector Mask",
            [],
            leak(format!(
                r##"{{"layer":id?,"path":{{…}}?,"enabled":bool?,"linked":bool?,"density":0..100?,"feather":0..1000? (pixels),"invert":true?}}. On a shape layer (whose path is its vector mask) only density and feather apply: they soften its fill, which shows beyond the path at 100 − density %. {PATH_FORM}"##
            )),
            has_layer,
            vector_mask_edit
        ),
        spec!(
            "layer.vectorMask.moveTo",
            "Move Vector Mask",
            [],
            r##"{"layer":id?, "to":id|str, "toOccurrence":int?, "copy":bool=false, "replace":bool=false} (a pixel, text or shape layer; existing masks and shape paths require replace) → {layer,to,copy}"##,
            has_layer,
            vector_mask_move
        ),
        spec!("layer.vectorMask.delete", "Delete Vector Mask", ["Layer", "Vector Mask"], r##"{"layer":id?}"##, has_layer, vector_mask_delete),
        spec!(
            "layer.vectorMask.apply",
            "Apply Vector Mask",
            [],
            r##"{"layer":id?} (bakes the vector mask, with its density and feather, into the pixels' transparency and removes it; a layer mask stays; pixel layers only, refused for a disabled vector mask, Lock All, a generative or video layer, a mask that hides the layer's effects, an aligned Gradient Overlay and effects or a knockout with Transparency Shapes Layer off)"##,
            has_layer,
            vector_mask_apply
        ),
        spec!(
            "layer.rasterize.vectorMask",
            "Rasterize Vector Mask",
            [],
            r##"{"layer":id?} (multiplied into the layer mask)"##,
            has_layer,
            vector_mask_rasterize
        ),
        // Menu ids of Photoshop's Layer › Vector Mask / Rasterize / Combine Shapes.
        spec!("layer.vectorMask.revealAll", "Vector Mask: Reveal All", [], r##"{"layer":id?}"##, has_layer, |s, p| vector_mask_add(
            s,
            &with(p, "hide", json!(false)),
            false
        )),
        spec!("layer.vectorMask.hideAll", "Vector Mask: Hide All", [], r##"{"layer":id?}"##, has_layer, |s, p| vector_mask_add(
            s,
            &with(p, "hide", json!(true)),
            false
        )),
        spec!(
            "layer.vectorMask.currentPath",
            "Vector Mask: Current Path",
            [],
            r##"{"layer":id?,"saved":bool=false (with name "layer": a saved path called layer),"name":str|"work"="work","hide":bool=false (Hide All: the path inverted; the Layers panel's Alt-click)}"##,
            has_layer,
            |s, p| { vector_mask_add(s, p, true) }
        ),
        spec!("layer.vectorMask.enabled", "Enable Vector Mask", [], r##"{"layer":id?,"enabled":bool? (default: toggle)}"##, has_layer, |s, p| {
            toggle_vector_mask(s, p, "enabled")
        }),
        spec!("layer.vectorMask.linked", "Link Vector Mask", [], r##"{"layer":id?,"linked":bool? (default: toggle)}"##, has_layer, |s, p| toggle_vector_mask(
            s, p, "linked"
        )),
        // Without `layer`, every selected shape layer (the shared Rasterize logic calls back here with one).
        spec!("layer.rasterize.shape", "Rasterize Shape", [], r##"{"layer":id?} (no layer: every selected shape layer)"##, has_layer, |s, p| {
            if p.get("layer").is_some() { shape_rasterize(s, p) } else { crate::extra_cmds::rasterize(s, p, Some("shape")) }
        }),
        // With two or more shape layers selected (and no `layer`/`subpath`), these merge them into
        // the top-most one, as in Photoshop; with one, they set the operation of its components.
        spec!("layer.combineShapes.unite", "Unite Shapes", [], COMBINE_PARAMS, has_layer, |s, p| combine_shapes(s, p, "combine", "Unite Shapes")),
        spec!("layer.combineShapes.subtractFrontShape", "Subtract Front Shape", [], COMBINE_PARAMS, has_layer, |s, p| combine_shapes(
            s,
            p,
            "subtract",
            "Subtract Front Shape"
        )),
        spec!("layer.combineShapes.intersectShapeAreas", "Unite Shapes at Overlap", [], COMBINE_PARAMS, has_layer, |s, p| combine_shapes(
            s,
            p,
            "intersect",
            "Unite Shapes at Overlap"
        )),
        spec!("layer.combineShapes.excludeOverlappingShapes", "Subtract Shapes at Overlap", [], COMBINE_PARAMS, has_layer, |s, p| {
            combine_shapes(s, p, "exclude", "Subtract Shapes at Overlap")
        }),
        spec!(
            "layer.combineShapes.mergeShapeComponents",
            "Merge Shape Components",
            [],
            r##"{"layer":id?,"tolerance":px=0.1} (bakes the path operations into plain combined outlines, traced from the exact coverage; no layer and several shape layers selected: merges them into the top-most first)"##,
            has_layer,
            merge_components
        ),
        // Layer › Round Corners… (#9820): not in the reference application, which rounds only live shapes.
        spec!(
            "shape.roundCorners",
            "Round Corners…",
            ["Layer"],
            r##"{"radius":1..10000 px (required),"layer":id? (default: every selected shape layer drawn as a path)} → {layers:[id],corners:n} (every corner anchor becomes an arc tangent to both of its segments, each capped at half of the shorter segment, with this radius on straight and curved segments alike unless capped; smooth anchors and the ends of open subpaths stay; every live shape is refused, a live rectangle, polygon, star or triangle keeps its own corner radius in Properties)"##,
            has_path_shape,
            round_corners
        ),
        spec!(
            "select.convertToShape",
            "Convert to Shape",
            [],
            leak(format!(
                r##"{{"tolerance":0.5..10 px=2,"simplifyTolerance":px? (alias when tolerance is omitted),{fill}?,{stroke}?,"name":str?}} → shape.info"##
            )),
            has_selection,
            selection_to_shape
        ),
        CommandSpec {
            id: "layer.vectorMask.info",
            label: "Vector Mask Info",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?} → {layer,path,enabled,linked,density,feather}"##,
            enabled: has_layer,
            run: |s, p| {
                let id = layer_id(s, p)?;
                vector_mask_info(s, id)
            },
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod line_tool_history_name_tests;

#[cfg(test)]
mod fill_stroke_subpaths_tests;

#[cfg(test)]
mod make_selection_subpaths_tests;

#[cfg(test)]
mod triangle_history_names_tests;

#[cfg(test)]
mod make_selection_off_canvas_tests;

#[cfg(test)]
mod line_arrowhead_history_names_tests;

#[cfg(test)]
mod ellipse_tool_history_name_tests;

#[cfg(test)]
mod combine_shapes_history_names_tests;

#[cfg(test)]
mod polygon_history_names_tests;

#[cfg(test)]
mod round_corners_tests;

#[cfg(test)]
mod stroke_path_color_mode_tests;

#[cfg(test)]
mod make_selection_script_values_tests;

#[cfg(test)]
mod stroke_path_refusal_tests;

#[cfg(test)]
mod stroke_path_pencil_hard_tests;

#[cfg(test)]
mod paste_fill_history_name_tests;

#[cfg(test)]
mod path_transform_step_tests;

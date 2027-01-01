//! The Pattern contents of a fill, shared by Edit › Fill (`edit.fill`) and Fill Path (`path.fill`, #29287): the
//! chosen pattern as a tile, repeated from the canvas origin or laid out tile by tile by one of the pattern scripts.
//! Every function takes the command it works for, which its errors name.

use photocraft_color::ColorMode;
use photocraft_compose::pattern::{Placement, Tile};
use photocraft_compose::scripted_pattern::{Area, Polyline};
use photocraft_doc::pattern::Pattern;
use photocraft_geom::Rect;
use serde_json::Value;

use crate::{EngineError, Result, Session};

/// What Fill does when the selected pattern cannot fill an Indexed Color document: it was not made from one (#17476).
pub const PATTERN_MODE_REFUSAL: &str = "Fill can't use this pattern: it was made in another color mode than this image.";

/// Most bytes of the one buffer a pattern fill renders its area into (16 per pixel): 4 GiB, so the
/// 20,000 x 20,000 px (6.4 GB) area of #22563 is refused rather than asked of the allocator; less
/// where the target allows less ([`pattern_render_limit`]).
pub const MAX_PATTERN_RENDER_BYTES: u64 = pattern_render_limit(crate::allocation::MAX_DENSE_BYTES, photocraft_io::memory::MAX_SINGLE_ALLOCATION);

/// The pattern render budget on a target whose commands hold `dense` bytes of dense buffers and
/// whose one allocation holds `single_allocation`: never above either, so on wasm32 (2 GiB and
/// 2 GiB - 1) the render is refused before `Vec::with_capacity` or `vec!` would abort.
pub const fn pattern_render_limit(dense: u64, single_allocation: u64) -> u64 {
    let limit = if dense < 4 << 30 { dense } else { 4 << 30 };
    if single_allocation < limit { single_allocation } else { limit }
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// The pattern a fill paints with, ready to render.
pub struct PatternFill {
    /// The pattern `pattern` named.
    pub pattern: Pattern,
    tile: Tile,
    scale: f32,
    angle: f32,
}

/// The pattern of `p` (`pattern`: an id or a name, the first library pattern without one; `scale` and `angle`) for
/// the active document. A pattern that was not made in an Indexed Color document is refused in one.
pub fn pattern(s: &Session, cmd: &str, p: &Value) -> Result<PatternFill> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let pat = crate::pattern_cmds::resolve_param(s, cmd, p)?;
    // A pattern from an Indexed document keeps filling one (not measured, today's behaviour).
    if st.doc.mode == ColorMode::Indexed && pat.source_mode != Some(ColorMode::Indexed) {
        return Err(EngineError::Other(PATTERN_MODE_REFUSAL.into()));
    }
    // Fill has no pattern phase: one a script or a recorded step carries is ignored,
    // malformed or not, and the tiles start at the canvas origin (#17468).
    let mut no_phase = p.clone();
    if let Some(o) = no_phase.as_object_mut() {
        o.remove("phase");
    }
    let (scale, angle, _, _) = crate::pattern_cmds::placement(cmd, &no_phase)?;
    // Where a pattern fill layer and a Pattern Overlay paint the pattern through the grey
    // profile (an 8- or 16-bit Grayscale document in the default grey space), so does
    // Edit › Fill (#14975).
    let space = photocraft_compose::pattern::PatternSpace::of_pixels(&st.doc);
    // A CMYK pattern from a file holds the file's inks, which are read with the document's profile as the fill
    // writes them. Define Pattern (it records the source mode) stores inks of the built-in conversion.
    let cmyk = if pat.source_mode.is_none() { photocraft_color::convert::CmykSpace::for_profile(st.doc.icc_profile.as_ref()) } else { None };
    let tile = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || Tile::new_in(&pat, space))
        .ok_or_else(|| bad(cmd, "the pattern is empty or too large to paint"))?;
    Ok(PatternFill { pattern: pat, tile, scale, angle })
}

/// How a pattern fill lays its tiles out: repeated, or by a script, along a path where the script keeps to one.
pub struct Layout {
    /// The script of `script`, none for a plain pattern.
    pub script: Option<&'static str>,
    path: Option<Vec<Polyline>>,
}

/// The layout `p` asks for: its `script`, and the `path` a script follows.
pub fn layout(s: &Session, cmd: &str, p: &Value) -> Result<Layout> {
    use photocraft_compose::scripted_pattern::{needs_path, path_lines, uses_path};
    let Some(script) = script(cmd, p)? else { return Ok(Layout { script: None, path: None }) };
    let path = if needs_path(script) {
        Some(path_lines(&selected_path(s, cmd, p)?))
    } else if uses_path(script) {
        script_path(s, cmd, p)?
    } else {
        None
    };
    Ok(Layout { script: Some(script), path })
}

impl PatternFill {
    /// The pattern is rendered over the whole area at once (straight RGBA f32, one allocation that aborts the app
    /// when it fails): refused over a budget below the dense one.
    pub fn check_area(&self, area: Rect) -> Result<()> {
        crate::allocation::check_dense_within(area, 16, MAX_PATTERN_RENDER_BYTES, "filling with a pattern")
    }

    /// The pixels of `area`, row-major straight RGBA. A plain pattern repeats from the canvas origin, as Photoshop's
    /// Fill does. A script lays the tiles out over `area` on `canvas`, a symmetry about `centre`, with its values
    /// from `p`.
    pub fn render(&self, cmd: &str, p: &Value, layout: &Layout, area: Rect, canvas: Rect, centre: (f64, f64)) -> Result<Vec<[f32; 4]>> {
        match layout.script {
            Some(script) => {
                let place = Area { rect: area, canvas, centre, path: layout.path.as_deref() };
                scripted(cmd, p, script, &self.tile, &self.pattern, place)
            }
            None => {
                let place = Placement::new(Rect::EMPTY, false, (0.0, 0.0), self.scale, self.angle);
                Ok(photocraft_compose::pattern::render(&self.tile, &place, area))
            }
        }
    }
}

/// The `script` param of a pattern fill: a [`SCRIPTS`](photocraft_compose::scripted_pattern::SCRIPTS) key, or none.
fn script(cmd: &str, p: &Value) -> Result<Option<&'static str>> {
    use photocraft_compose::scripted_pattern::{SCRIPTS, script_key};
    match p.get("script") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => {
            let names = SCRIPTS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("|");
            script_key(name).map(Some).ok_or_else(|| bad(cmd, format!("unknown script `{name}` ({names})")))
        }
        Some(v) => Err(bad(cmd, format!("`script` must be a script name, not {v}"))),
    }
}

/// The scripted pattern `script` laid out over `area`, with its values from `p` (each clamped to its range, the factory
/// value when missing; a check box takes true or false) and an optional whole-number `seed` for the per-tile randomness.
fn scripted(cmd: &str, p: &Value, script: &str, tile: &Tile, pat: &Pattern, area: Area) -> Result<Vec<[f32; 4]>> {
    use photocraft_compose::scripted_pattern::{MAX_PATH_TILES, SUPPORTED, ScriptError, controls, render};
    let unsupported = || bad(cmd, format!("the `{script}` script is not supported yet; only {} paint today", SUPPORTED.join(", ")));
    let controls = controls(script, pat.width, pat.height).ok_or_else(unsupported)?;
    let mut values = std::collections::HashMap::new();
    for c in &controls {
        let v = match p.get(c.key) {
            None | Some(Value::Null) => c.default,
            Some(Value::Bool(on)) if c.toggle => f64::from(u8::from(*on)),
            Some(v) if c.toggle => return Err(bad(cmd, format!("`{}` must be true or false, not {v}", c.key))),
            Some(v) => v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, format!("`{}` must be a number {}..{}, not {v}", c.key, c.min, c.max)))?,
        };
        values.insert(c.key, c.clamp(v));
    }
    let seed = match p.get("seed") {
        None | Some(Value::Null) => 1,
        Some(v) => v.as_u64().ok_or_else(|| bad(cmd, format!("`seed` must be a whole number, not {v}")))?,
    };
    let get = |k: &str| values.get(k).copied().unwrap_or_default();
    render(script, &get, seed, tile, (pat.width, pat.height), area).map_err(|e| match e {
        ScriptError::Unsupported => unsupported(),
        // Nothing painted rather than a path tiled only part of the way.
        ScriptError::TooManyTiles => EngineError::Other(format!(
            "the path takes more than {MAX_PATH_TILES} tiles over the area at this Pattern Scale and Spacing; nothing was filled. Use a larger pattern, scale or spacing, or a shorter path"
        )),
    })
}

/// The `path` param of a script that keeps to the selected path: the Paths panel's selection by name (`work`, `layer`
/// or a saved path's name), flattened; none without one.
fn script_path(s: &Session, cmd: &str, p: &Value) -> Result<Option<Vec<Polyline>>> {
    match p.get("path") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => {
            let path = crate::actions_edit_cmds::selected_recording_path(s, name).map_err(|_| bad(cmd, format!("no path named `{name}`")))?;
            Ok(Some(photocraft_compose::scripted_pattern::path_lines(path)))
        }
        Some(v) => Err(bad(cmd, format!("`path` must be a path name, not {v}"))),
    }
}

/// The path Place Along Path follows: the one `path` names, as the Paths panel selected it ("work", "layer" for the
/// active layer's shape path or vector mask, or a saved path's name). Without one nothing is filled.
fn selected_path(s: &Session, cmd: &str, p: &Value) -> Result<photocraft_doc::Path> {
    const NONE: &str = "No path selected. Please select at least one path";
    let name = match p.get("path") {
        // A plain message, as it is the user's to act on: the reference application's alert names no parameter.
        None | Some(Value::Null) => return Err(EngineError::Other(NONE.into())),
        Some(Value::String(name)) => name.as_str(),
        Some(v) => return Err(bad(cmd, format!("`path` must be a path name, not {v}"))),
    };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let path = match name {
        "work" => st.doc.work_path.as_ref(),
        "layer" => st.active_layer.and_then(|id| st.doc.layer(id)).and_then(|l| match &l.content {
            photocraft_doc::LayerContent::Shape(shape) => Some(&shape.path),
            _ => l.vector_mask.as_ref().map(|v| &v.path),
        }),
        name => st.doc.paths.iter().find(|q| q.name == name).map(|q| &q.path),
    };
    path.cloned().ok_or_else(|| EngineError::Other(NONE.into()))
}

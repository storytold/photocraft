//! Filter › Render › Flame…, Picture Frame… and Tree…: procedural renderers
//! (`photocraft_algo::render2`). They draw onto the active pixel layer (or a
//! new layer with `newLayer: true`, or for eligible non-pixel targets),
//! inside the selection, as one undo step.
//! Results report what was drawn (`layer`, `bounds`, `primitives`) so agents
//! can verify them without screenshots.

use photocraft_algo::render2::{self, FlameSpec, FrameSpec, Prim, TreeSpec};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Map, Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// `[r, g, b(, a)]` (0–1) or `#rrggbb` → `[r, g, b, a]`.
fn parse_colour(v: &Value) -> Option<[f32; 4]> {
    match v {
        Value::Array(a) if a.len() >= 3 => {
            let c = |j: usize, d: f64| a.get(j).and_then(Value::as_f64).unwrap_or(d) as f32;
            Some([c(0, 0.0), c(1, 0.0), c(2, 0.0), c(3, 1.0)])
        }
        Value::String(h) if h.len() == 7 && h.starts_with('#') => {
            let ch = |j: usize| h.get(j..j + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).map_or(0.0, |v| v as f32 / 255.0);
            Some([ch(1), ch(3), ch(5), 1.0])
        }
        _ => None,
    }
}

/// Params as an object with the named colour keys normalized to arrays (invalid ones dropped).
fn normalized(p: &Value, colours: &[&str]) -> Map<String, Value> {
    let mut m = p.as_object().cloned().unwrap_or_default();
    m.remove("layer");
    m.remove("newLayer");
    m.remove("path");
    for k in colours {
        if let Some(v) = m.remove(*k)
            && let Some(c) = parse_colour(&v)
        {
            m.insert((*k).to_string(), json!(c));
        }
    }
    m
}

/// Integer fields of a spec (`u32` in [`FlameSpec`], [`TreeSpec`], [`FrameSpec`]) given as JSON
/// floats: dialogs send every number as a float (`1.0`) and agents may too, which serde refuses
/// for a `u32` ("invalid type: floating point `1.0`, expected u32", #2501). Finite floats round to
/// the nearest integer, like [`crate::commands::int`]; a negative or too-large result is then
/// still refused by `spec_from`. Strings (names) and other types are left alone.
fn whole_numbers(m: &mut Map<String, Value>, keys: &[&str]) {
    for k in keys {
        if let Some(Value::Number(n)) = m.get(*k)
            && !(n.is_u64() || n.is_i64())
            && let Some(f) = n.as_f64().filter(|f| f.is_finite())
        {
            m.insert((*k).to_string(), json!(f.round() as i64));
        }
    }
}

fn spec_from<T: serde::de::DeserializeOwned>(m: Map<String, Value>) -> Result<T> {
    serde_json::from_value(Value::Object(m)).map_err(|e| EngineError::Other(format!("invalid parameters: {e}")))
}

/// Accepts a 1-based number or a name (camelCase) for an enumerated option.
fn index_param(m: &mut Map<String, Value>, k: &str, names: &[&str]) {
    if let Some(Value::String(n)) = m.get(k) {
        let lower = n.to_ascii_lowercase().replace([' ', '-', '_'], "");
        let i = names.iter().position(|s| s.to_ascii_lowercase().replace([' ', '-', '_'], "") == lower).map_or(1, |i| i + 1);
        m.insert(k.to_string(), json!(i));
    }
}

/// A saved path named by Flame must exist, including on playback (#30270). An omitted or blank
/// name, `"work"` (case-insensitive), or `"Work Path"` chooses the nonempty work path, then the
/// first saved path, unless a saved path has exactly that name (PSD import keeps such names),
/// which then wins. `run_flame` uses its built-in path when that choice yields no polyline.
pub(crate) fn flame_path<'a>(s: &'a Session, p: &Value) -> Result<Option<&'a photocraft_doc::Path>> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let name = p.get("path").and_then(Value::as_str).filter(|name| !name.is_empty());
    // A saved path that is really called "work" or "Work Path" is found by its name first; the alias
    // applies only when no saved path has that exact name.
    let saved = name.and_then(|name| doc.paths.iter().find(|sp| sp.name == name));
    if let Some(sp) = saved {
        return Ok(Some(&sp.path));
    }
    match name.filter(|name| !crate::vector_cmds::is_work(Some(name))) {
        Some(name) => Err(EngineError::Other(format!("no path named \"{name}\""))),
        None => Ok(doc.work_path.as_ref().filter(|path| !path.is_empty()).or_else(|| doc.paths.first().map(|sp| &sp.path))),
    }
}

/// Flatten the selected path into the polylines Flame follows.
fn flame_paths(path: &photocraft_doc::Path) -> Option<Vec<Vec<(f32, f32)>>> {
    let polys: Vec<Vec<(f32, f32)>> = photocraft_vector::flatten_path(path, 0.5)
        .into_iter()
        .map(|pl| {
            let mut v: Vec<(f32, f32)> = pl.pts.iter().map(|&(x, y)| (x as f32, y as f32)).collect();
            if pl.closed
                && let Some(&f) = v.first()
            {
                v.push(f);
            }
            v
        })
        .filter(|v| !v.is_empty())
        .collect();
    (!polys.is_empty()).then_some(polys)
}

/// Draws `prims` onto the target layer as one undo step.
fn draw(s: &mut Session, label: &str, p: &Value, prims: Vec<Prim>, extra: Value) -> Result<Value> {
    let want_new = p.get("newLayer").and_then(Value::as_bool).unwrap_or(false);
    let target = p.get("layer").map(|_| crate::commands::layer_param(s, p)).transpose()?;
    let count = prims.len();
    let (layer, created, used) = s.edit(label, |doc, active| {
        let id = target.or(*active);
        let raster = id.and_then(|i| doc.layer(i)).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)));
        let (id, created) = if want_new || !raster {
            let l = Layer::new(label.trim_end_matches('…'), LayerContent::Raster(Surface::new(doc.pixel_format())));
            let nid = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::AutoEditable);
            *active = Some(nid);
            (nid, true)
        } else {
            (id.ok_or(EngineError::Other("no active layer".into()))?, false)
        };
        let selection = doc.selection.clone();
        let mut clip = doc.bounds();
        if let Some(sel) = &selection {
            clip = clip.intersect(&sel.content_bounds());
        }
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let used = render2::composite(surf, &prims, clip, selection.as_ref());
        surf.prune();
        Ok((id, created, used))
    })?;
    let mut r = json!({
        "layer": layer.0,
        "newLayer": created,
        "bounds": if used.is_empty() { Value::Null } else { json!([used.x0, used.y0, used.x1, used.y1]) },
        "primitives": count,
    });
    if let (Value::Object(m), Value::Object(e)) = (&mut r, extra) {
        m.extend(e);
    }
    Ok(r)
}

fn canvas(s: &Session) -> Result<Rect> {
    Ok(s.active().ok_or(EngineError::NoDocument)?.doc.bounds())
}

/// The swatch Flame's custom colour starts from: RGB 255, 110, 28 (`#ff6e1c`).
const FLAME_ORANGE: [f32; 4] = [1.0, 110.0 / 255.0, 28.0 / 255.0, 1.0];

/// The Flame command's id.
pub const FLAME: &str = "filter.render.flame";

/// Steps recorded before #30294 name Flame's fifth type `multipleFlamesVariousLength`; the Flame Type
/// row only lists `multipleFlamesVariousAngle`, so a dialog must be given the current name.
pub fn current_flame_type(name: &str) -> &str {
    if name == "multipleFlamesVariousLength" { "multipleFlamesVariousAngle" } else { name }
}

/// `values` of a Flame step with the fifth flame type under its current name; other commands' values and
/// a Flame step without a `flameType` text stay as they are.
pub fn current_flame_values(command: &str, values: &mut Map<String, Value>) {
    if command != FLAME {
        return;
    }
    if let Some(name) = values.get("flameType").and_then(Value::as_str).map(current_flame_type).map(str::to_owned) {
        values.insert("flameType".into(), json!(name));
    }
}

fn run_flame(s: &mut Session, p: &Value) -> Result<Value> {
    smart_object_refusal(s, "filter.render.flame", p)?;
    let mut m = normalized(p, &["color"]);
    current_flame_values(FLAME, &mut m);
    let custom = m.get("useCustomColor").and_then(Value::as_bool).unwrap_or(m.contains_key("color"));
    if !custom {
        m.remove("color");
    } else if !p.as_object().is_some_and(|o| o.contains_key("color")) {
        // Ticking the custom colour without picking one starts from the reference's orange (#30283).
        m.insert("color".into(), json!(FLAME_ORANGE));
    }
    m.remove("useCustomColor");
    if let Some(Value::Number(q)) = m.get("quality").cloned() {
        m.insert("quality".into(), json!(q.as_f64().unwrap_or(2.0).clamp(0.0, 4.0) as u32));
    } else if let Some(Value::String(q)) = m.get("quality").cloned() {
        let i = ["draft", "low", "medium", "high", "fine"].iter().position(|n| *n == q).unwrap_or(2);
        m.insert("quality".into(), json!(i));
    }
    whole_numbers(&mut m, &["seed"]);
    let spec: FlameSpec = spec_from(m)?;
    let found = flame_path(s, p)?.and_then(flame_paths);
    let used_path = found.is_some();
    let paths = found.unwrap_or_else(|| {
        let c = canvas(s).unwrap_or(Rect::new(0, 0, 1, 1));
        if spec.flame_type == render2::FlameType::CandleLight {
            vec![vec![(c.x0 as f32 + c.width() as f32 * 0.5, c.y0 as f32 + c.height() as f32 * 0.75)]]
        } else {
            vec![render2::default_flame_path(c)]
        }
    });
    let prims = render2::flame(&spec, &paths);
    draw(s, "Flame", p, prims, json!({ "usedPath": used_path }))
}

/// The part of the canvas inside the selection's bounds, all of it without a selection.
fn selected_area(s: &Session) -> Result<Rect> {
    Ok(picture_frame_area(&s.active().ok_or(EngineError::NoDocument)?.doc))
}

/// Flame and Tree need `newLayer: true` on a smart object (#30316, #32299).
/// A targeted layer mask was not measured and keeps today's behaviour: the call's own `"target"`
/// decides when it has one (`p` is the call with the Channels panel's target filled in), else the
/// selected channel. `"layer": null` names no layer.
pub(crate) fn smart_object_refusal_reason(s: &Session, id: &str, p: &Value) -> Result<Option<&'static str>> {
    let reason = match id {
        "filter.render.flame" => "Flame isn't available on a Smart Object.",
        "filter.render.tree" => "Tree isn't available on a Smart Object.",
        _ => return Ok(None),
    };
    if p.get("newLayer").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(None);
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let mask_targeted = if p.get("target").is_some() {
        matches!(crate::channel_cmds::target_of(p), crate::channel_cmds::Target::Mask)
    } else {
        st.channel_view.target == crate::channel_cmds::ChannelTarget::LayerMask
    };
    if mask_targeted {
        return Ok(None);
    }
    let layer = crate::commands::explicit_layer(s, p)?.or(st.active_layer);
    Ok(layer.and_then(|i| st.doc.layer(i)).is_some_and(|l| matches!(l.content, LayerContent::Smart(_))).then_some(reason))
}

/// Report the same refusal during admission and direct execution.
pub(crate) fn smart_object_refusal(s: &Session, id: &str, p: &Value) -> Result<()> {
    match smart_object_refusal_reason(s, id, p)? {
        Some(message) => Err(EngineError::Automation { code: crate::error::AutomationErrorCode::CommandDisabled, message: message.into() }),
        None => Ok(()),
    }
}

fn run_tree(s: &mut Session, p: &Value) -> Result<Value> {
    smart_object_refusal(s, "filter.render.tree", p)?;
    let mut m = normalized(p, &["leavesColor", "branchesColor"]);
    index_param(&mut m, "baseTreeType", &render2::tree_type_names());
    if m.contains_key("leavesColor") && !m.contains_key("defaultLeaves") {
        m.insert("defaultLeaves".into(), json!(false));
    }
    if m.contains_key("branchesColor") && !m.contains_key("customBranchColor") {
        m.insert("customBranchColor".into(), json!(true));
    }
    whole_numbers(&mut m, &["baseTreeType", "lightDirection", "seed"]);
    let spec: TreeSpec = spec_from(m)?;
    let prims = render2::tree(&spec, selected_area(s)?);
    let name = render2::tree_type_names()[(spec.base_tree_type.clamp(1, 34) - 1) as usize];
    // The History step drops the menu entry's ellipsis, as the reference names it (#32290).
    draw(s, "Tree", p, prims, json!({ "treeType": name }))
}

/// The command id of Filter › Render › Picture Frame.
pub const PICTURE_FRAME: &str = "filter.render.pictureFrame";
/// The shortest side of the area Picture Frame draws in, in pixels (#31608, measured).
pub const PICTURE_FRAME_MIN_SIDE: u32 = 32;
/// Picture Frame's refusal of a smaller area.
pub const PICTURE_FRAME_TOO_SMALL: &str = "Picture Frame needs a canvas or selection of at least 32 x 32 pixels.";

/// The area whose size Picture Frame asks for: the part of the canvas inside the selection's bounds, all of it without
/// a selection.
pub fn picture_frame_area(doc: &Document) -> Rect {
    doc.selection.as_ref().map_or(doc.bounds(), |sel| doc.bounds().intersect(&sel.content_bounds()))
}

/// Why Picture Frame can't draw in the active document: its area is too small. The menu shows it instead of the dialog.
/// The area is the one once a floating piece has dropped ([`crate::float_cmds::selection_after_drop`]): a piece moved
/// partly off the canvas leaves less of its selection inside, and the refusal must come before the drop.
pub fn picture_frame_refusal(s: &Session) -> Option<&'static str> {
    let st = s.active()?;
    let bounds = st.doc.bounds();
    let area = crate::float_cmds::selection_after_drop(st).map_or(bounds, |sel| bounds.intersect(&sel.content_bounds()));
    (area.width().min(area.height()) < PICTURE_FRAME_MIN_SIDE).then_some(PICTURE_FRAME_TOO_SMALL)
}

fn run_frame(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(why) = picture_frame_refusal(s) {
        return Err(EngineError::Other(why.into()));
    }
    let mut m = normalized(p, &["vineColor", "flowerColor", "leafColor"]);
    // A misspelt design is refused; `index_param` alone would draw design 1 and report success.
    if let Some(Value::String(n)) = m.get("frame") {
        let key = |s: &str| s.to_ascii_lowercase().replace([' ', '-', '_'], "");
        if !render2::FRAME_STYLES.iter().any(|d| key(d) == key(n)) {
            return Err(EngineError::Other(format!("unknown frame design \"{n}\"")));
        }
    }
    index_param(&mut m, "frame", &render2::FRAME_STYLES);
    whole_numbers(&mut m, &["frame", "lines", "seed"]);
    let spec: FrameSpec = spec_from(m)?;
    let prims = render2::picture_frame(&spec, canvas(s)?);
    let name = render2::FRAME_STYLES[(spec.frame.clamp(1, render2::FRAME_STYLES.len() as u32) - 1) as usize];
    // Fade is accepted for every design; say so where it has nothing to act on (no row is greyed for it yet).
    let mut result = json!({ "frame": name });
    if spec.fade > 0.0 && render2::is_whole_frame(name) {
        result["note"] = json!("Fade does not apply to bevelled frames and line boxes");
    }
    draw(s, "Picture Frame", p, prims, result)
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// The Render commands of this module.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "filter.render.flame",
            label: "Flame…",
            menu: &["Filter", "Render"],
            shortcut: None,
            params: r##"{"flameType":"oneFlameAlongPath|multipleFlamesAlongPath|multipleFlamesOneDirection|multipleFlamesPathDirections|multipleFlamesVariousAngle|candleLight","length":1..1000=150,"randomizeLength":bool,"width":1..1000=40,"angle":-180..180=0,"interval":1..1000=60,"adjustIntervalForLoops":bool=true,"useCustomColor":bool,"color":color=#ff6e1c,"turbulent":0..100=25,"jag":0..100=25,"opacity":0..100=75,"flameLines":1..100=20,"flameBottomAlignment":0..100=20,"flameStyle":"normal|violent|flat","flameShape":"parallel|toCenter|spread|oval|pointed","randomizeShapes":bool,"seed":u32=0,"quality":"draft|low|medium|high|fine"="medium","path":text,"newLayer":bool} → {layer,newLayer,bounds,primitives,usedPath}"##,
            enabled: has_doc,
            run: run_flame,
            journal: true,
        },
        CommandSpec {
            id: PICTURE_FRAME,
            label: "Picture Frame…",
            menu: &["Filter", "Render"],
            shortcut: None,
            params: r##"{"frame":"vineWithFlowers|vineWithLeaves|ivy|roses|daisies|berries|bamboo|waves|zigzag|dots|rope|scallops|doubleLine|snowflakes|stars|hearts|bevelStraight|bevelRounded|bevelNotched|bevelDoubled|lineBoxStraight|lineBoxRounded|lineBoxNotched|lineBoxDoubled|leafPairs|dotTrail|twinVines|cornerBlooms|leafSprays|beadedLine|dashes|flowersAndLeaves"|1..32="bevelNotched","margin":1..100=14,"size":1..100=20,"arrangement":1..200=1,"lines":1..30=15,"thickness":1..200=5,"fade":0..100=0,"vineColor":color=#405423,"flowerColor":color=#0058dc,"leafColor":color=#80d748,"angle":0..360=0,"invert":bool,"seed":u32=0,"newLayer":bool} → {layer,newLayer,bounds,primitives,frame}"##,
            enabled: has_doc,
            run: run_frame,
            journal: true,
        },
        CommandSpec {
            id: "filter.render.tree",
            label: "Tree…",
            menu: &["Filter", "Render"],
            shortcut: None,
            params: r##"{"baseTreeType":1..34=1,"lightDirection":1..5=3,"leavesAmount":0..100=50,"leavesSize":0..200=100,"branchesHeight":50..300=100,"branchesThickness":50..200=100,"defaultLeaves":bool=true,"leavesColor":color,"customBranchColor":bool,"branchesColor":color,"flatShading":bool,"tilt":0..24=0,"seed":u32=0,"x":0..1=0.5,"y":0..1=0.95,"size":0.05..2=0.8,"newLayer":bool} → {layer,newLayer,bounds,primitives,treeType}"##,
            enabled: has_doc,
            run: run_tree,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(depth: u64) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 160, "height": 120, "depth": depth})).unwrap();
        assert_eq!(Some(s.active().unwrap().doc.depth), crate::document_preset_cmds::sample_type(depth));
        s.execute("layer.new.layer", json!({})).unwrap();
        s
    }

    fn pixels(s: &Session) -> Vec<f32> {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 160, 120))
    }

    fn opaque(s: &Session) -> usize {
        pixels(s).as_chunks::<4>().0.iter().filter(|p| p[3] > 0.05).count()
    }

    /// #31595 and #31598: the old names and numbers keep their designs, a call without `frame` draws the notched bevel,
    /// and Angle and Invert are part of the command.
    #[test]
    fn picture_frame_keeps_old_designs_and_takes_the_new_default_angle_and_invert() {
        let text = crate::commands::find(PICTURE_FRAME).unwrap().params;
        assert!(text.contains(r#"|1..32="bevelNotched","#), "{text}");
        assert!(text.contains(r#""angle":0..360=0,"invert":bool,"#), "{text}");
        for name in render2::FRAME_STYLES {
            assert!(text.contains(&format!("|{name}|")) || text.contains(&format!("\"{name}|")) || text.contains(&format!("|{name}\"")), "{name} in {text}");
        }
        for depth in [8, 16, 32] {
            let run = |p: Value| {
                let mut s = session(depth);
                let r = s.execute(PICTURE_FRAME, p.clone()).unwrap_or_else(|e| panic!("{p}@{depth}: {e}"));
                (r["frame"].clone(), pixels(&s))
            };
            for (p, name) in [
                (json!({}), "bevelNotched"),
                (json!({"frame": "roses"}), "roses"),
                (json!({"frame": 4}), "roses"),
                (json!({"frame": 1}), "vineWithFlowers"),
                (json!({"frame": 16}), "hearts"),
                (json!({"frame": 19}), "bevelNotched"),
                (json!({"frame": "lineBoxDoubled"}), "lineBoxDoubled"),
                (json!({"frame": 32}), "flowersAndLeaves"),
            ] {
                assert_eq!(run(p.clone()).0, json!(name), "{p}@{depth}");
            }
            assert_eq!(run(json!({})).1, run(json!({"frame": "bevelNotched"})).1, "a call without `frame` draws the default @{depth}");
            // A missing Angle turns nothing, 360 is 0, and 45 turns the stars.
            let stars = run(json!({"frame": "stars"})).1;
            assert_eq!(stars, run(json!({"frame": "stars", "angle": 0})).1, "@{depth}");
            assert_eq!(stars, run(json!({"frame": "stars", "angle": 360})).1, "@{depth}");
            assert_ne!(stars, run(json!({"frame": "stars", "angle": 45})).1, "@{depth}");
            // Invert changes a bevel and is off when left out.
            let bevel = run(json!({})).1;
            assert_eq!(bevel, run(json!({"invert": false})).1, "@{depth}");
            // Fade does nothing on a bevel and the result says so; on an ornament design it does not.
            let mut s = session(depth);
            let faded = s.execute(PICTURE_FRAME, json!({"fade": 50})).unwrap();
            assert_eq!(pixels(&s), bevel, "@{depth}");
            assert!(faded["note"].as_str().is_some_and(|n| n.contains("Fade")), "{faded}");
            assert!(s.execute("edit.undo", json!({})).is_ok());
            let ornament = s.execute(PICTURE_FRAME, json!({"frame": "roses", "fade": 50})).unwrap();
            assert!(ornament.get("note").is_none(), "{ornament}");
            assert_ne!(bevel, run(json!({"invert": true})).1, "@{depth}");
        }
        let mut s = session(8);
        for p in [
            json!({"angle": 361}),
            json!({"angle": -1}),
            json!({"angle": "ten"}),
            json!({"invert": "yes"}),
            json!({"frame": 33}),
            json!({"frame": 0}),
            json!({"frame": "bevelNotchd"}),
        ] {
            assert!(s.execute(PICTURE_FRAME, p.clone()).is_err(), "{p} is refused");
        }
    }

    #[test]
    fn each_renderer_draws_undoes_and_is_seeded_at_every_depth() {
        for depth in [8, 16, 32] {
            for (id, p) in [
                ("filter.render.flame", json!({})),
                ("filter.render.tree", json!({"baseTreeType": 7})),
                ("filter.render.pictureFrame", json!({"frame": "roses"})),
            ] {
                let mut s = session(depth);
                let r = s.execute(id, p.clone()).unwrap_or_else(|e| panic!("{id}@{depth}: {e}"));
                assert!(r["primitives"].as_u64().unwrap() > 0, "{id}");
                assert!(r["bounds"].is_array(), "{id}@{depth}: {r}");
                let n = opaque(&s);
                assert!(n > 50, "{id}@{depth} drew {n} px");
                let first = pixels(&s);
                s.execute("edit.undo", json!({})).unwrap();
                assert_eq!(opaque(&s), 0, "{id} undo");
                s.execute(id, p.clone()).unwrap();
                assert_eq!(pixels(&s), first, "{id} deterministic");
                s.execute("edit.undo", json!({})).unwrap();
                let mut q = p.clone();
                q["seed"] = json!(5);
                s.execute(id, q).unwrap();
                assert_ne!(pixels(&s), first, "{id} seed changes the result");
            }
        }
    }

    #[test]
    fn flame_follows_the_work_path() {
        let mut s = session(8);
        let r = s.execute("filter.render.flame", json!({})).unwrap();
        assert_eq!(r["usedPath"], json!(false));
        s.execute("edit.undo", json!({})).unwrap();
        // A vertical line path on the left edge: the flame stays near it.
        s.edit("path", |doc, _| {
            let mut sub = photocraft_doc::Subpath::default();
            for (x, y) in [(20.0, 110.0), (20.0, 20.0)] {
                sub.knots.push(photocraft_doc::Knot::corner(x, y));
            }
            doc.work_path = Some(photocraft_doc::Path { subpaths: vec![sub], ..Default::default() });
            Ok(())
        })
        .unwrap();
        let r = s.execute("filter.render.flame", json!({"width": 16, "length": 60})).unwrap();
        assert_eq!(r["usedPath"], json!(true));
        let b: Vec<i64> = r["bounds"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
        assert!(b[0] < 20 && b[2] < 60, "flame bounds {b:?} hug the path at x=20");
    }

    #[test]
    fn flame_work_path_names_keep_the_implicit_fallback() {
        let command = "filter.render.flame";
        let mut s = session(8);
        let line = |x| json!({"subpaths": [{"closed": false, "knots": [[x, 110], [x, 20]]}]});
        let render = |s: &mut Session, params| {
            s.precheck(command, &params).unwrap();
            let result = s.execute(command, params).unwrap();
            s.execute("edit.undo", json!({})).unwrap();
            result
        };
        let mut previous = None;
        for (name, path) in [("", None), ("Saved", Some(line(20))), ("work", Some(json!({"subpaths": []}))), ("work", Some(line(130)))] {
            if let Some(path) = path {
                s.execute("path.set", json!({"name": name, "path": path})).unwrap();
            }
            let implicit = render(&mut s, json!({}));
            assert_eq!(implicit["usedPath"], json!(!name.is_empty()));
            if name == "work" {
                let unchanged = s.active().unwrap().doc.work_path.as_ref().unwrap().is_empty();
                assert_eq!(previous.as_ref() == Some(&implicit["bounds"]), unchanged);
            }
            for alias in ["", "work", "WoRk", "Work Path"] {
                let explicit = render(&mut s, json!({"path": alias}));
                assert_eq!(explicit["usedPath"], implicit["usedPath"], "{alias:?}");
                assert_eq!(explicit["bounds"], implicit["bounds"], "{alias:?}");
            }
            previous = Some(implicit["bounds"].clone());
        }
    }

    #[test]
    fn flame_uses_a_saved_path_that_is_called_work_path() {
        let command = "filter.render.flame";
        let mut s = session(8);
        s.edit("paths", |doc, _| {
            for (name, x) in [("Left", 20.0), ("Work Path", 130.0)] {
                let mut sub = photocraft_doc::Subpath::default();
                for y in [110.0, 20.0] {
                    sub.knots.push(photocraft_doc::Knot::corner(x, y));
                }
                let path = photocraft_doc::Path { subpaths: vec![sub], ..Default::default() };
                doc.paths.push(photocraft_doc::NamedPath { name: name.into(), path, ..Default::default() });
            }
            Ok(())
        })
        .unwrap();
        let render = |s: &mut Session, params| {
            let result = s.execute(command, params).unwrap();
            s.execute("edit.undo", json!({})).unwrap();
            result["bounds"].clone()
        };
        let left = render(&mut s, json!({"path": "Left"}));
        let named = render(&mut s, json!({"path": "Work Path"}));
        assert_ne!(left, named, "the saved path called Work Path is followed, not the first saved path");
        assert_ne!(render(&mut s, json!({})), named, "the implicit choice still falls back to the first saved path");
    }

    #[test]
    fn flame_without_a_document_uses_the_disabled_refusal() {
        let command = "filter.render.flame";
        let mut s = crate::session();
        let expected = EngineError::Disabled(command.into(), s.disabled_reason(command).unwrap());
        for params in [json!({}), json!({"path": "Missing"})] {
            assert_eq!(s.precheck(command, &params), Err(expected.clone()));
            assert_eq!(s.execute(command, params.clone()), Err(expected.clone()));
            assert_eq!(s.start(command, params), Err(expected.clone()));
        }
    }

    #[test]
    fn selection_limits_and_new_layer() {
        let mut s = session(8);
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 80, "height": 120})).unwrap();
        let r = s.execute("filter.render.tree", json!({"newLayer": true, "baseTreeType": 1, "leavesAmount": 100})).unwrap();
        assert_eq!(r["newLayer"], json!(true));
        let px = pixels(&s);
        let right = px.as_chunks::<4>().0.iter().enumerate().filter(|(i, p)| i % 160 >= 81 && p[3] > 0.0).count();
        assert_eq!(right, 0, "nothing drawn outside the selection");
        assert!(opaque(&s) > 50);
    }

    #[test]
    fn works_in_cmyk_and_gray() {
        for mode in ["cmyk", "grayscale", "lab"] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 96, "height": 96, "mode": mode})).unwrap();
            let r = s.execute("filter.render.pictureFrame", json!({"frame": 13, "newLayer": true})).unwrap_or_else(|e| panic!("{mode}: {e}"));
            assert!(r["bounds"].is_array(), "{mode}");
        }
    }

    /// #2501: the Tree and Picture Frame dialogs send every number as a JSON float, and their
    /// `u32` fields (`baseTreeType`, `lightDirection`, `frame`, `lines`, `seed`) refused `1.0`
    /// ("invalid type: floating point `1.0`, expected u32"). Whole floats now draw exactly what
    /// the integers draw, fractional ones (a dragged 1–5 slider) round, and hostile values fail.
    #[test]
    fn integer_params_accept_whole_floats_and_round_fractions() {
        let tree = json!({"baseTreeType": 1.0, "lightDirection": 3.0, "leavesAmount": 50.0, "leavesSize": 100.0, "branchesHeight": 100.0,
            "branchesThickness": 100.0, "defaultLeaves": true, "customBranchColor": false, "flatShading": false, "seed": 0, "x": 0.5, "y": 0.95, "size": 0.8});
        let frame =
            json!({"frame": "vineWithFlowers", "margin": 14.0, "size": 20.0, "arrangement": 1.0, "lines": 15.0, "thickness": 5.0, "fade": 0.0, "seed": 0});
        for (id, floats, ints) in [
            ("filter.render.tree", tree.clone(), json!({"baseTreeType": 1, "lightDirection": 3})),
            (
                "filter.render.tree",
                json!({"baseTreeType": 7.4, "lightDirection": 2.6, "seed": 3.0}),
                json!({"baseTreeType": 7, "lightDirection": 3, "seed": 3}),
            ),
            ("filter.render.pictureFrame", frame.clone(), json!({"frame": 1, "lines": 15})),
            ("filter.render.pictureFrame", json!({"frame": 13.0, "lines": 3.0, "seed": 2.0}), json!({"frame": 13, "lines": 3, "seed": 2})),
            ("filter.render.flame", json!({"seed": 4.0}), json!({"seed": 4})),
        ] {
            let mut s = session(8);
            let a = s.execute(id, floats.clone()).unwrap_or_else(|e| panic!("{id} {floats}: {e}"));
            let drawn = pixels(&s);
            s.execute("edit.undo", json!({})).unwrap();
            let b = s.execute(id, ints.clone()).unwrap();
            assert_eq!(a, b, "{id}: {floats} reports what {ints} does");
            assert_eq!(pixels(&s), drawn, "{id}: {floats} draws what {ints} draws");
        }
        // Negative, too large or non-numeric integer fields are refused, never a panic.
        let mut s = session(8);
        for (id, p) in [
            ("filter.render.tree", json!({"baseTreeType": -1.0})),
            ("filter.render.tree", json!({"lightDirection": 1e300})),
            ("filter.render.tree", json!({"seed": -0.6})),
            ("filter.render.pictureFrame", json!({"lines": -3.5})),
            ("filter.render.pictureFrame", json!({"seed": 5e9})),
            ("filter.render.pictureFrame", json!({"lines": "two"})),
            ("filter.render.flame", json!({"seed": f64::MAX})),
        ] {
            let e = s.execute(id, p.clone()).expect_err(&format!("{id} {p}"));
            assert!(e.to_string().contains("invalid parameters"), "{id} {p}: {e}");
        }
    }

    #[test]
    fn tree_refuses_smart_object_without_new_layer_and_allows_new_layer() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let so = s.active().unwrap().active_layer.unwrap();
        let layers_before = s.active().unwrap().doc.layer_count();
        let history_before = s.active().unwrap().history.past_len();

        let err = s.execute("filter.render.tree", json!({"baseTreeType": 1})).unwrap_err();
        assert!(err.to_string().to_ascii_lowercase().contains("smart object"), "unexpected error: {err}");
        assert_eq!(s.active().unwrap().doc.layer_count(), layers_before, "no new layer added");
        assert_eq!(s.active().unwrap().history.past_len(), history_before, "no history step added");

        // Targeted layer mask on a smart object (not measured) keeps today's behaviour.
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "mask"})).unwrap();
        let mask_r = s.execute("filter.render.tree", json!({"baseTreeType": 1})).unwrap();
        assert_eq!(mask_r["newLayer"], json!(true));
        s.execute("edit.undo", json!({})).unwrap();

        // A mask target with a named layer is still a mask target.
        let r = s.execute("filter.render.tree", json!({"baseTreeType": 1, "layer": so.0, "target": "mask"})).unwrap();
        assert_eq!(r["newLayer"], json!(true));
        s.execute("edit.undo", json!({})).unwrap();
        // A call's own pixel target wins over the selected layer mask.
        let err = s.execute("filter.render.tree", json!({"baseTreeType": 1, "target": "pixels"})).unwrap_err();
        assert!(err.to_string().to_ascii_lowercase().contains("smart object"), "unexpected error: {err}");
        assert!(!s.is_enabled_with("filter.render.tree", &json!({"target": "pixels"})));
        s.execute("channel.target", json!({"channel": "mask"})).unwrap();
        assert_eq!(s.disabled_reason("filter.render.tree"), None, "the selected layer mask keeps Tree enabled");

        // An alpha channel is refused like the pixels.
        s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
        s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
        assert!(s.execute("filter.render.tree", json!({"baseTreeType": 1})).is_err(), "alpha channel on a smart object");
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();

        // Discovery agrees with the run: refused by default, enabled with `newLayer: true`.
        assert!(!s.is_enabled("filter.render.tree"));
        assert!(s.disabled_reason("filter.render.tree").is_some_and(|why| why.contains("Smart Object")));
        assert!(s.is_enabled_with("filter.render.tree", &json!({"newLayer": true})));

        // Explicit newLayer: true still draws on a new layer above the smart object.
        let r = s.execute("filter.render.tree", json!({"newLayer": true, "baseTreeType": 1})).unwrap();
        assert_eq!(r["newLayer"], json!(true));
        assert_eq!(s.active().unwrap().doc.layer_count(), layers_before + 1);
        assert!(opaque(&s) > 50, "drew visible tree pixels on the new layer");
    }

    #[test]
    fn a_refused_tree_leaves_a_floating_selection_floating() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let paint = s.active().unwrap().active_layer.unwrap();
        let fill = |s: &mut Session, id| {
            s.edit("paint", |doc, _| {
                doc.layer_mut(id)
                    .and_then(|l| if let LayerContent::Raster(surf) = &mut l.content { Some(surf) } else { None })
                    .unwrap()
                    .fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        };
        fill(&mut s, paint);
        s.execute("layer.new.layer", json!({})).unwrap();
        let second = s.active().unwrap().active_layer.unwrap();
        fill(&mut s, second);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let so = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.select", json!({"layer": paint.0})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        s.execute("select.float", json!({"dx": 15, "dy": 0})).unwrap();
        let history_before = s.active().unwrap().history.past_len();

        let err = s.execute("filter.render.tree", json!({"baseTreeType": 1, "layer": so.0})).unwrap_err();
        assert!(err.to_string().to_ascii_lowercase().contains("smart object"), "unexpected error: {err}");
        let st = s.active().unwrap();
        assert!(st.floating.is_some(), "the piece still floats");
        assert_eq!(st.history.past_len(), history_before, "no History step");
    }

    #[test]
    fn flame_various_angle_accepts_legacy_name_and_angle() {
        let mut s = session(8);
        s.execute("filter.render.flame", json!({"flameType": "multipleFlamesVariousAngle", "angle": 0})).unwrap();
        let modern = pixels(&s);
        s.execute("edit.undo", json!({})).unwrap();
        s.execute("filter.render.flame", json!({"flameType": "multipleFlamesVariousLength", "angle": 0})).unwrap();
        assert_eq!(pixels(&s), modern, "legacy multipleFlamesVariousLength renders the same as multipleFlamesVariousAngle");

        for kind in ["multipleFlamesVariousAngle", "multipleFlamesPathDirections"] {
            s.execute("edit.undo", json!({})).unwrap();
            s.execute("filter.render.flame", json!({"flameType": kind, "angle": 0})).unwrap();
            let zero = pixels(&s);
            s.execute("edit.undo", json!({})).unwrap();
            s.execute("filter.render.flame", json!({"flameType": kind, "angle": 90})).unwrap();
            assert_ne!(pixels(&s), zero, "{kind}: angle changes the result");
        }
    }

    /// `cargo test --release -p photocraft-engine render_cmds::tests::bench_24mp -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_24mp() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 6000, "height": 4000})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        for (id, p) in [
            ("filter.render.flame", json!({"flameType": "multipleFlamesAlongPath", "length": 600, "width": 160, "interval": 120})),
            ("filter.render.flame", json!({"length": 1500, "width": 400, "flameLines": 100, "quality": "fine"})),
            ("filter.render.tree", json!({"baseTreeType": 1, "leavesAmount": 100})),
            ("filter.render.tree", json!({"baseTreeType": 6, "leavesAmount": 100})),
            ("filter.render.pictureFrame", json!({"frame": 1})),
        ] {
            let t = std::time::Instant::now();
            let r = s.execute(id, p).unwrap();
            println!("{id}: {:?} ({} prims)", t.elapsed(), r["primitives"]);
        }
    }
}

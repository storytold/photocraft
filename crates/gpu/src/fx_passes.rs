use super::batch::op_words;
use super::consts::{MAP16, MAP32};
use super::kit::MapDraw;
use super::paging::field_reaches;
use super::textures::{FxEntry, FxKey, ProgState, Stats, Tex};
use super::{Compositor, Document, FieldKind, HashMap, LayerContent, Rect, Unsupported, fx, plan};
use std::hash::{Hash, Hasher};

impl Compositor {
    /// Build or update the effect maps of one layer over `region`: its whole effect region, or
    /// the window of one page cell (`key.1`) grown by the effects' reach.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_fx(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        doc: &Document,
        f: &plan::FxLayer<'_>,
        key: FxKey,
        region: Rect,
        stats: &mut Stats,
    ) -> Result<(), Unsupported> {
        let layer = &*f.layer;
        let canvas = doc.bounds();
        let is_group = matches!(layer.content, LayerContent::Group(_));
        let shape_key = if is_group {
            // A child's gradient can span the canvas (Align with Layer off), so its alpha follows it.
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (fx::group_key(layer, &doc.global_light, &mut |_| {}), canvas.x0, canvas.y0, canvas.x1, canvas.y1).hash(&mut h);
            h.finish()
        } else {
            fx::shape_key(layer, canvas)
        };
        let (content_src, mask_src) = if is_group { (None, None) } else { fx::shape_sources(layer) };
        let lineage = if is_group { None } else { fx::lineage(layer) };
        let frame = self.frame;
        let (rw, rh) = (region.width(), region.height());
        let shape = |r: Rect| fx::shape(doc, layer, f.shadow.map_or(r, |(_, offset)| offset.source(r)));

        // What changed: everything (new settings / size), the position only, some tiles, or
        // nothing.
        let mut damage = Rect::EMPTY;
        let cached = self.fx.get(&key).map(|e| (e.region, e.shape_key == shape_key));
        let prev = cached.filter(|c| c.1).map(|c| c.0);
        let mut rebuild = true;
        // The shape over the whole region when a move check computed it and it differed.
        let mut fresh = None;
        // Kept maps moved with the layer: programs that sample the document by position redo.
        let mut moved = false;
        if prev == Some(region)
            && let Some(e) = self.fx.get(&key)
        {
            rebuild = false;
            for (old, cur) in e.tiles.iter().zip([content_src, mask_src]) {
                let d = match (old, cur) {
                    (Some(o), Some(s)) => {
                        let d = fx::damage(o, s);
                        f.shadow.map_or(d, |(_, offset)| offset.destination(d))
                    }
                    (None, None) => Rect::EMPTY,
                    // A source appeared or vanished (the key changes with it too).
                    _ => region,
                };
                damage = if damage.is_empty() { d } else { damage.union(&d) };
            }
            damage = damage.intersect(&region);
        } else if let Some((old, same_key)) = cached
            && (same_key || is_group)
            && old != region
            && (old.width(), old.height()) == (rw, rh)
            && !region.is_empty()
        {
            // Moved by whole pixels: maps are computed relative to the region, so if the shape
            // moved unchanged with it, every map is still exact. A group's key holds its
            // children's tiles by position, so a moved group always misses it (#8334); the shape
            // check decides whether the kept maps are reused. Programs that sample a pattern by
            // document position are re-run below (`anchored`). Sources moved by the region's own
            // step from the ones the maps were built from need no check: a Move drag shows the
            // layer translated every frame, and reading its shape cost more than drawing it
            // (#22295).
            let v = self.move_check(&shape, key, (old, region), lineage.as_ref(), stats);

            match self.fx.get_mut(&key) {
                Some(e) if v.as_ref().is_none_or(|v| *v == e.shape_cpu) => {
                    e.region = region;
                    if is_group {
                        e._pin = fx::group_pins(layer, &doc.global_light);
                        e.shape_key = shape_key;
                    }
                    rebuild = false;
                    moved = true;
                    if let Some(v) = v {
                        photocraft_raster::scratch::give(v);
                    }
                }
                _ => fresh = v,
            }
        }
        if rebuild {
            let shape = Tex::map(device, "pc_fx_shape", region, MAP32);
            let n = rw as usize * rh as usize;
            self.fx.insert(
                key,
                FxEntry {
                    doc: doc.id,
                    region,
                    shape_key,
                    tiles: [None, None],
                    lineage: None,
                    _pin: if is_group { fx::group_pins(layer, &doc.global_light) } else { Vec::new() },
                    shape_cpu: vec![0.0; n],
                    shape,
                    fields: HashMap::new(),
                    progs: Vec::new(),
                    last_used: frame,
                    stamp: 0,
                },
            );
            damage = region;
        }
        // Present: kept or (re)inserted above.
        let stamp = self.stamp;
        let Some(e) = self.fx.get_mut(&key) else { return Ok(()) };
        e.last_used = frame;
        e.stamp = stamp;
        e.doc = doc.id;
        e.tiles = [content_src.map(fx::snapshot), mask_src.map(fx::snapshot)];
        e.lineage = lineage;
        if region.is_empty() {
            return Ok(());
        }

        let t_trace = web_time_now();
        let mut staged = 0u64;
        // Shape over the damage, sampled at the source for displaced shadows.
        if !damage.is_empty() {
            stats.fx_shapes += 1;
            let v = fresh.take().filter(|_| damage == region).unwrap_or_else(|| shape(damage));
            // Kept maps: changed tiles need not change the shape. A layer much larger than its
            // effect window replaces every tile on each Move-tool step while the window often
            // sees the same coverage (#11236); only where the shape differs is redone.
            let changed = if rebuild { damage } else { fx::changed(&e.shape_cpu, region, damage, &v) };
            if changed == damage {
                fx::paste(&mut e.shape_cpu, region, damage, &v);
                e.shape.write_r32(queue, region, damage, &v);
                staged += v.len() as u64 * 4;
            } else if !changed.is_empty() {
                let part = fx::crop(&v, damage, changed);
                fx::paste(&mut e.shape_cpu, region, changed, &part);
                e.shape.write_r32(queue, region, changed, &part);
                staged += part.len() as u64 * 4;
            }
            photocraft_raster::scratch::give(v);
            damage = changed;
        }

        // Programs, and the distance fields they read (max reach per field).
        // Filled shapes stroke their outline (the effect shape); others estimate it.
        let stroke_shape = fx::StrokeShape::of(layer);
        let anchor = layer.effects.reference.unwrap_or((f64::from(f.bounds.x0), f64::from(f.bounds.y0)));
        let progs = fx::layer_programs(f, &doc.global_light, stroke_shape, &doc.patterns, anchor);
        let want = field_reaches(&progs);
        e.fields.retain(|k, _| want.contains_key(k));
        // Each field to recompute: over which rectangle, exact up to which reach.
        let jobs: Vec<(FieldKind, Rect, i32)> = want
            .iter()
            .filter_map(|(&kind, &reach)| match e.fields.get(&kind).map(|(r, _)| *r) {
                Some(r) if r >= reach => (!damage.is_empty()).then(|| (kind, damage.inflate(fx::field_radius(kind, r)).intersect(&region), r)),
                _ => Some((kind, region, reach)),
            })
            .collect();
        // A chiselled bevel's two fields are asked for and kept together (`fx::bevel_fields`), so they
        // are recomputed together, over one rectangle at one reach.
        let job = |k: FieldKind| jobs.iter().find(|j| j.0 == k).map(|j| (j.1, j.2));
        let (bevel_in, bevel_out) = (job(FieldKind::BevelInside), job(FieldKind::BevelOutside));
        if bevel_in != bevel_out {
            return Err(Unsupported(format!("bevel fields of `{}` out of step: inside {bevel_in:?}, outside {bevel_out:?}", layer.name)));
        }
        for (kind, out, reach) in jobs {
            let fields = match kind {
                FieldKind::BevelInside => {
                    let [inside, outside] = fx::bevel_fields(reach, &e.shape_cpu, region, out);
                    vec![(FieldKind::BevelInside, inside), (FieldKind::BevelOutside, outside)]
                }
                // Computed with BevelInside, over the same rectangle at the same reach (checked above).
                FieldKind::BevelOutside => continue,
                _ => vec![(kind, fx::field(kind, reach, &e.shape_cpu, region, out))],
            };
            for (kind, v) in fields {
                if e.fields.get(&kind).is_none_or(|(r, _)| *r < reach) {
                    e.fields.insert(kind, (reach, Tex::map(device, "pc_fx_field", region, MAP32)));
                }
                if let Some((_, t)) = e.fields.get(&kind) {
                    t.write_r32(queue, region, out, &v);
                }
                staged += v.len() as u64 * 4;
                stats.fx_pixels += out.width() as u64 * out.height() as u64;
            }
        }

        if let Some(t) = t_trace.filter(|_| !damage.is_empty()) {
            eprintln!("effect maps of {:?}: shape + distance fields over {damage:?} in {:.2} ms (CPU)", layer.name, t.elapsed().as_secs_f64() * 1000.0);
        }
        e.progs.truncate(progs.len());
        while e.progs.len() < progs.len() {
            e.progs.push(ProgState { key: 0, maps: Vec::new() });
        }
        self.staged += staged;
        for (i, prog) in progs.iter().enumerate() {
            let Some(e) = self.fx.get_mut(&key) else { return Ok(()) };
            if prog.maps == 0 {
                // This slot can stop drawing while the shared shape continues tracking edits.
                // If the program returns later, its old maps cannot be reused with that shape.
                e.progs[i] = ProgState { key: 0, maps: Vec::new() };
                continue;
            }
            // A texture placed in document space (not linked to the layer) stays put while the
            // layer moves, so its maps change even when the program does not.
            let anchored = moved && prog.stages.iter().any(|s| s.pattern.is_some());
            let same = e.progs[i].key == prog.key && e.progs[i].maps.len() == prog.maps && !anchored;
            let d = if same { damage } else { region };
            if d.is_empty() {
                continue;
            }
            if !same {
                e.progs[i] = ProgState {
                    key: prog.key,
                    maps: (0..prog.maps).map(|k| prog.stages.iter().any(|s| s.out == Some(k)).then(|| Tex::map(device, "pc_fx_map", region, MAP16))).collect(),
                };
            }
            stats.fx_programs += 1;
            if let Err(error) = self.run_program(device, queue, encoder, key, i, prog, d, stats) {
                // A failed pattern upload leaves these freshly allocated effect maps
                // incomplete; a later retry must rebuild rather than reuse them.
                self.fx.remove(&key);
                return Err(error);
            }
        }
        Ok(())
    }

    /// The shape of `layer` over `region`, to check that the maps cached under `key` over `old`
    /// moved with it; `None` when its sources are those the maps were built from moved by the
    /// region's own step (`fx::moved_by`), so the shape moved unchanged without reading a pixel.
    fn move_check(
        &self,
        shape: &dyn Fn(Rect) -> Vec<f32>,
        key: FxKey,
        (old, region): (Rect, Rect),
        lineage: Option<&fx::Lineage>,
        stats: &mut Stats,
    ) -> Option<Vec<f32>> {
        // A step past `i32` (regions far outside the canvas on both sides) can't be a lineage's.
        let step = region.x0.checked_sub(old.x0).zip(region.y0.checked_sub(old.y0));
        let cached = self.fx.get(&key).and_then(|e| e.lineage.as_ref());
        if let Some(((dx, dy), (o, n))) = step.zip(cached.zip(lineage))
            && fx::moved_by(o, n, dx, dy)
        {
            return None;
        }
        stats.fx_checked += u64::from(region.width()) * u64::from(region.height());
        Some(shape(region))
    }

    /// Record the passes of `prog` (maps of item `item` of `layer`) recomputing damage `d`.
    #[allow(clippy::too_many_arguments)]
    fn run_program(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        key: FxKey,
        item: usize,
        prog: &fx::MapProgram,
        d: Rect,
        stats: &mut Stats,
    ) -> Result<(), Unsupported> {
        let pattern_views: Vec<Option<wgpu::TextureView>> =
            prog.stages.iter().map(|s| s.pattern.as_ref().map(|p| self.pattern_view(device, queue, p)).transpose()).collect::<Result<_, _>>()?;
        let Some(e) = self.fx.get(&key) else { return Ok(()) };
        let region = e.region;
        let shape = e.shape.view.clone();
        let finals: Vec<Option<wgpu::TextureView>> = e.progs[item].maps.iter().map(|m| m.as_ref().map(|t| t.view.clone())).collect();
        let fields: HashMap<FieldKind, (i32, wgpu::TextureView)> = e.fields.iter().map(|(k, (r, t))| (*k, (*r, t.view.clone()))).collect();
        let windows = prog.windows(d, region, &|k| fields.get(&k).map_or(0, |f| f.0));
        let (assign, count) = prog.temps();
        let mut temps: Vec<wgpu::TextureView> = Vec::with_capacity(count);
        for _ in 0..count {
            let v = self.temp(device, region, &temps);
            temps.push(v);
        }
        // `None` only if a program's map or temporary wasn't allocated, which `sync_fx` and
        // `MapProgram::temps` rule out.
        let target_of = |i: usize| -> Option<(wgpu::TextureView, wgpu::TextureFormat)> {
            match prog.stages[i].out {
                Some(k) => Some((finals.get(k)?.clone()?, MAP16)),
                None => Some((temps.get((*assign.get(i)?)?)?.clone(), MAP32)),
            }
        };
        let view_of = |inp: Option<fx::In>| -> Option<wgpu::TextureView> {
            match inp? {
                fx::In::Shape => Some(shape.clone()),
                fx::In::Field(k) => fields.get(&k).map(|f| f.1.clone()),
                fx::In::Val(k) => target_of(k).map(|t| t.0),
            }
        };
        let mut draws = Vec::with_capacity(prog.stages.len());
        for (i, s) in prog.stages.iter().enumerate() {
            let w = windows[i];
            if w.is_empty() {
                continue;
            }
            stats.fx_pixels += w.width() as u64 * w.height() as u64;
            let Some((target, format)) = target_of(i) else { continue };
            let mut p = plan::Pass::new(s.kernel, 0);
            p.params[0] = s.p0;
            p.params[1] = s.p1;
            p.params[3] = s.p3;
            p.extra = s.p4;
            draws.push(MapDraw {
                kernel: s.kernel,
                format,
                target,
                scissor: [(w.x0 - region.x0) as u32, (w.y0 - region.y0) as u32, w.width(), w.height()],
                space: [region.x0, region.y0, region.width() as i32, region.height() as i32],
                op: op_words(&p, None, None, None),
                views: [view_of(s.a), view_of(s.b), view_of(s.s), None, None, None, None, pattern_views[i].clone()],
                lut: s.lut.clone(),
            });
        }
        self.kit.run(device, queue, encoder, &draws)
    }
}

/// A start time when `PHOTOCRAFT_FX_TRACE=1` (it prints the CPU time of effect shapes and
/// distance fields); never on wasm.
fn web_time_now() -> Option<std::time::Instant> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        T.get_or_init(|| std::env::var_os("PHOTOCRAFT_FX_TRACE").is_some()).then(std::time::Instant::now)
    }
    #[cfg(target_arch = "wasm32")]
    None
}

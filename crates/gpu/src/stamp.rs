//! Dab stamping into a GPU-owned layer mask (the preview-only prototype of #17133).
//!
//! A live brush stroke shows as a colour layer through a mask. Here the mask never exists on the
//! CPU: [`Compositor::begin_external_mask`] gives a layer a mask the compositor owns, one texture
//! per page cell the stroke reaches (created as [`Compositor::stamp_dabs`] meets the cell, zeroed,
//! and grown when later dabs reach further into it), and `stamp_dabs` draws each dab into it as
//! one instanced quad with a fragment shader that evaluates the CPU rasteriser's round tip
//! (`stamp.wgsl`). The planner binds the mask like any
//! other layer mask and [`Compositor::sync`] leaves it alone: it never uploads to it, and a layer
//! whose document mask surface is empty still takes the external texture.
//!
//! The texture holds the stroke buffer's raw coverage `c`: the blend (SrcAlpha, OneMinusSrcAlpha
//! with colour = the dab's opacity ceiling and alpha = flow × tip value `v`) is
//! `c ← c·(1 − v) + ceil·v`, which is `CoverageMap::accumulate` when `ceil ≥ c`. With a constant
//! ceiling (a plain brush) that always holds. The layer's own opacity then carries the brush
//! opacity, as the stroke's mask `min(c · opacity, 1)` does for Normal mode.
//!
//! Fragment passes only: nothing here needs compute shaders or storage buffers, so the web build
//! runs it on WebGL2.
use std::collections::{BTreeMap, BTreeSet};

use super::batch::tile_grid;
use super::consts::STRIDE;
use super::paging::{cell_rect, first_error};
use super::textures::{Cell, Resident, TexKind};
use super::tile_readback::TILE;
use super::{Compositor, DocId, HashMap, LayerId, PixelFormat, Rect, Role, Unsupported};

/// The precision an external mask is stored in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskPrecision {
    /// R32F: needs the device's `FLOAT32_BLENDABLE` feature.
    Full,
    /// R16F: about 3 decimal digits, blendable everywhere. Not fit for commits: a blend that
    /// adds less than half a step is lost (from 0.5 to 1 a step is 2⁻¹¹), so accumulated
    /// coverage can stall `2⁻¹²/(flow·v)` short of the CPU's (`v`: the tip's value at the
    /// pixel), more than 1/255 below about 6 % flow.
    Half,
}

impl MaskPrecision {
    fn kind(self) -> TexKind {
        match self {
            MaskPrecision::Full => TexKind::R32F,
            MaskPrecision::Half => TexKind::R16F,
        }
    }
}

/// One dab as the stamping shader takes it: `photocraft_paint::TipGeometry` field for field (see
/// its documentation for what each number means).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuDab {
    /// The pixels the dab can touch.
    pub rect: Rect,
    pub cx: f32,
    pub cy: f32,
    pub ro: f32,
    /// Minor radius for the hard ellipse edge, or zero for the Gaussian profile.
    pub hard_ellipse_radius: f32,
    pub core: f32,
    pub shoulder: f32,
    pub reach2: f32,
    pub small_reach2: f32,
    pub cs: f32,
    pub sn: f32,
    pub fx: f32,
    pub fy: f32,
    pub proj: [f32; 3],
    pub small: bool,
    pub flow: f32,
    pub ceil: f32,
}

/// Floats in one dab's instance record (six `vec4`s, see `stamp.wgsl`).
const INSTANCE_FLOATS: usize = 24;
const INSTANCE_BYTES: u64 = (INSTANCE_FLOATS * 4) as u64;

impl GpuDab {
    fn instance(&self) -> [f32; INSTANCE_FLOATS] {
        let r = self.rect;
        [
            r.x0 as f32,
            r.y0 as f32,
            r.x1 as f32,
            r.y1 as f32,
            self.cx,
            self.cy,
            self.ro,
            self.flow,
            self.core,
            self.shoulder,
            self.reach2,
            self.small_reach2,
            self.cs,
            self.sn,
            self.fx,
            self.fy,
            self.proj[0],
            self.proj[1],
            self.proj[2],
            if self.small { 1.0 } else { 0.0 },
            self.ceil,
            self.hard_ellipse_radius,
            0.0,
            0.0,
        ]
    }
}

/// What a [`Compositor::stamp_dabs`] call recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StampStats {
    /// Dab quads drawn (a dab over several cells counts once per cell).
    pub quads: usize,
    /// Render passes recorded (one per cell the dabs reach).
    pub passes: usize,
    /// Cell textures created by this call.
    pub cells_created: usize,
}

/// A layer's external mask.
#[derive(Clone, Copy, Debug)]
pub(crate) struct External {
    pub(crate) doc: DocId,
    /// What the cells are sized to, in tiles: the canvas and every dab rectangle stamped.
    area: Rect,
    kind: TexKind,
}

/// Tiles per row of a tail backup atlas.
const TAIL_COLS: u32 = 32;

/// One tile of an external mask saved under a smoothing tail.
#[derive(Clone, Copy, Debug)]
struct SavedTile {
    cell: Cell,
    /// The tile's top left corner in document pixels.
    x: i32,
    y: i32,
    /// Its slot in the atlas.
    slot: u32,
}

/// The tiles of a layer's external mask that its smoothing tail covers, as they were before the
/// tail was stamped ([`Compositor::stamp_tail`]): an atlas of tile slots in the mask's format.
pub(crate) struct TailSave {
    atlas: Option<(wgpu::Texture, u32)>,
    /// The bytes the atlas takes, charged against the resident budget.
    bytes: u64,
    saved: Vec<SavedTile>,
}

/// A cell to make, or to grow from the region it covers now.
struct CellPlan {
    cell: Cell,
    desired: Rect,
}

/// The cells one stamp makes or grows, allocated and not yet part of the mask.
struct PreparedCells {
    /// [`External::area`] once they are.
    area: Rect,
    cells: Vec<(CellPlan, Resident)>,
}

/// What stamping some dabs draws with, made ahead so that nothing that can fail is left once the
/// mask starts to change.
struct PreparedDabs {
    pipeline: wgpu::RenderPipeline,
    vbuf: wgpu::Buffer,
    group: wgpu::BindGroup,
    /// Per cell: its instances' byte range in `vbuf` and their count; pass `n` uses uniform `n`.
    draws: Vec<(Cell, std::ops::Range<u64>, u32)>,
}

/// The page cells `r` overlaps.
fn cells_over(r: Rect, page: u32) -> impl Iterator<Item = Cell> {
    let p = page as i32;
    let (xs, ys) =
        if r.is_empty() { ((1, 0), (1, 0)) } else { ((r.x0.div_euclid(p), (r.x1 - 1).div_euclid(p)), (r.y0.div_euclid(p), (r.y1 - 1).div_euclid(p))) };
    (ys.0..=ys.1).flat_map(move |cy| (xs.0..=xs.1).map(move |cx| (cx, cy)))
}

/// Bytes a mask texture over `r` takes.
fn mask_bytes(r: Rect, kind: TexKind) -> u64 {
    u64::from(r.width()).saturating_mul(u64::from(r.height())).saturating_mul(kind.bytes_per_pixel() as u64)
}

fn over_budget() -> Unsupported {
    Unsupported("the stroke's mask needs more GPU memory than the budget allows".into())
}

/// The stamping shader and the pipelines built from it, one per mask format.
pub(crate) struct Stamper {
    module: wgpu::ShaderModule,
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
}

/// The stamping shader's WGSL source.
pub const STAMP_SHADER: &str = include_str!("stamp.wgsl");

impl Stamper {
    fn new(device: &wgpu::Device) -> Self {
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("pc_stamp"), source: wgpu::ShaderSource::Wgsl(STAMP_SHADER.into()) });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pc_stamp_cell"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(16),
                },
                count: None,
            }],
        });
        let layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("pc_stamp"), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        Stamper { module, bgl, layout, pipelines: HashMap::new() }
    }

    fn pipeline(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<wgpu::RenderPipeline, Unsupported> {
        if let Some(p) = self.pipelines.get(&format) {
            return Ok(p.clone());
        }
        let attributes: Vec<wgpu::VertexAttribute> =
            (0..6).map(|i| wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16 * i as u64, shader_location: i }).collect();
        let blend = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let (pipeline, error) = first_error(device, || {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("pc_stamp"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module: &self.module,
                    entry_point: Some("vs_stamp"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: INSTANCE_BYTES,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
                    })],
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.module,
                    entry_point: Some("fs_stamp"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState { color: blend, alpha: blend }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        });
        if let Some(e) = error {
            return Err(Unsupported(format!("couldn't build the dab stamping pipeline for {format:?}: {e}")));
        }
        self.pipelines.insert(format, pipeline.clone());
        Ok(pipeline)
    }
}

impl Compositor {
    /// Whether the device blends into R32F targets (`FLOAT32_BLENDABLE`), so an external mask can
    /// be [`MaskPrecision::Full`].
    pub fn full_precision_masks(device: &wgpu::Device) -> bool {
        device.features().contains(wgpu::Features::FLOAT32_BLENDABLE)
    }

    /// Give `layer`'s mask to the compositor: the planner binds a texture per page cell the
    /// stroke stamped into (see [`Compositor::stamp_dabs`]) instead of the document mask's
    /// surface, which stays as it is (the layer still needs an enabled mask, which reads as its
    /// default where no cell exists). Cells start sized to the canvas rounded to tiles and grow
    /// where dabs reach past it. `precision` is the
    /// precision asked for (`None`: the best the device blends); the one used is returned, which
    /// is [`MaskPrecision::Half`] where the device cannot blend R32F. Replaces an earlier
    /// external mask of the layer, dropping its cells.
    pub fn begin_external_mask(&mut self, device: &wgpu::Device, doc: DocId, layer: LayerId, canvas: Rect, precision: Option<MaskPrecision>) -> MaskPrecision {
        let used = match precision {
            Some(MaskPrecision::Half) => MaskPrecision::Half,
            _ if Self::full_precision_masks(device) => MaskPrecision::Full,
            _ => MaskPrecision::Half,
        };
        self.drop_external_cells(layer);
        self.external.insert(layer, External { doc, area: tile_grid(canvas), kind: used.kind() });
        self.prefix.clear();
        used
    }

    /// Drop `layer`'s external mask: its cells are freed and the planner binds the document's
    /// mask again.
    pub fn clear_external_mask(&mut self, layer: LayerId) {
        self.external.remove(&layer);
        self.drop_external_cells(layer);
        self.prefix.clear();
    }

    /// Drop every resident page that uploads can bring back. An external mask's pixels come from
    /// stamping alone, so its cells stay.
    pub(crate) fn drop_uploaded_residents(&mut self) {
        let external = &self.external;
        self.residents.retain(|k, _| k.1 == Role::Mask && external.contains_key(&k.0));
    }

    fn drop_external_cells(&mut self, layer: LayerId) {
        self.tails.remove(&layer);
        self.residents.retain(|k, _| !(k.0 == layer && k.1 == Role::Mask));
    }

    /// Whether `layer` has an external mask.
    pub fn has_external_mask(&self, layer: LayerId) -> bool {
        self.external.contains_key(&layer)
    }

    /// The textures of `layer`'s external mask: each cell's document rect and its texture (R32F or
    /// R16F, readable with a copy), in no particular order. Empty for a layer without one.
    pub fn external_mask_cells(&self, layer: LayerId) -> Vec<(Rect, &wgpu::Texture)> {
        if !self.has_external_mask(layer) {
            return Vec::new();
        }
        self.residents.iter().filter(|(k, _)| k.0 == layer && k.1 == Role::Mask).map(|(_, r)| (r.region, &r.texture)).collect()
    }

    /// The external masks' layers, for the pages that must not be evicted.
    pub(crate) fn is_external_mask(&self, key: &super::ResKey) -> bool {
        key.1 == Role::Mask && self.external.contains_key(&key.0)
    }

    /// The area `layer`'s external mask covers once `rects` are stamped, and the cells to make
    /// or grow for them.
    fn plan_cells(&self, layer: LayerId, rects: &[Rect]) -> Result<(Rect, Vec<CellPlan>), Unsupported> {
        let old_area = self.external.get(&layer).map_or(Rect::EMPTY, |e| e.area);
        let needed = rects.iter().fold(old_area, |a, r| a.union(r));
        let area = tile_grid(needed);
        if !area.contains_rect(&needed) {
            return Err(Unsupported("the stroke's mask goes beyond the tile grid".into()));
        }
        let reached: BTreeSet<Cell> = rects.iter().flat_map(|r| cells_over(*r, self.page)).collect();
        let plans = reached
            .into_iter()
            .filter_map(|cell| {
                let desired = cell_rect(cell, self.page).intersect(&area);
                let old = self.residents.get(&(layer, Role::Mask, cell)).map(|r| r.region);
                (old != Some(desired)).then_some(CellPlan { cell, desired })
            })
            .collect();
        Ok((area, plans))
    }

    /// Allocate the cells stamping `rects` needs, evicting ordinary pages to make room within
    /// the resident budget. Nothing of the mask changes ([`Self::commit_cells`] does that): on an
    /// error what was stamped before stays as it was.
    ///
    /// `atlas` is the bytes of a tail backup the same call allocates (0 for none). What has to
    /// fit together is every page, the cells made here in full (a grown cell's old texture stays
    /// until its replacement is in), the backups tails hold and `atlas`. A call that adds no cell
    /// and no atlas checks nothing and evicts nothing.
    fn prepare_cells(&mut self, device: &wgpu::Device, layer: LayerId, ext: &External, rects: &[Rect], atlas: u64) -> Result<PreparedCells, Unsupported> {
        // A rectangle whose own pixels can never fit is refused before its cells are listed.
        if rects.iter().any(|r| mask_bytes(*r, ext.kind) > self.resident_budget) {
            return Err(over_budget());
        }
        let (area, plans) = self.plan_cells(layer, rects)?;
        let incoming = plans.iter().map(|p| mask_bytes(p.desired, ext.kind)).fold(0u64, u64::saturating_add);
        if incoming > 0 || atlas > 0 {
            let need = incoming.saturating_add(atlas).saturating_add(self.tails.values().map(|t| t.bytes).fold(0u64, u64::saturating_add));
            // Stamping happens between renders: the pages the last one drew with are not in use.
            self.stamp += 1;
            self.evict_residents(self.resident_budget, need, None);
            if self.resident_bytes().saturating_add(need) > self.resident_budget {
                return Err(over_budget());
            }
        }
        let mut cells = Vec::with_capacity(plans.len());
        for plan in plans {
            let (texture, mut error) = first_error(device, || external_texture(device, ext.kind, plan.desired));
            if error.is_none() && self.fail_allocs > 0 {
                self.fail_allocs -= 1;
                error = Some(wgpu::Error::OutOfMemory { source: "out of memory (test hook)".into() });
            }
            if let Some(e) = error {
                return Err(Unsupported(format!("couldn't allocate the stroke's mask: {e}")));
            }
            let cell = external_cell(texture, ext, plan.desired);
            cells.push((plan, cell));
        }
        Ok(PreparedCells { area, cells })
    }

    /// Put the prepared cells in `layer`'s mask, recording the copy of what a grown cell held
    /// into `encoder`. Returns how many cells are new.
    fn commit_cells(&mut self, encoder: &mut wgpu::CommandEncoder, layer: LayerId, prepared: PreparedCells) -> usize {
        let mut created = 0;
        for (plan, mut cell) in prepared.cells {
            let key = (layer, Role::Mask, plan.cell);
            if let Some(old) = self.residents.get(&key) {
                // The area only grows, so the new region holds the old one.
                encoder.copy_texture_to_texture(
                    old.texture.as_image_copy(),
                    wgpu::TexelCopyTextureInfo {
                        texture: &cell.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x: (old.region.x0 - plan.desired.x0) as u32, y: (old.region.y0 - plan.desired.y0) as u32, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d { width: old.region.width(), height: old.region.height(), depth_or_array_layers: 1 },
                );
                cell.last_used = old.last_used;
                cell.stamp = old.stamp;
            } else {
                created += 1;
            }
            self.residents.insert(key, cell);
        }
        if let Some(e) = self.external.get_mut(&layer) {
            e.area = prepared.area;
        }
        created
    }

    /// Stamp a smoothing tail, `dabs`, on top of what `layer`'s external mask holds, as a preview
    /// that [`restore_tail`](Self::restore_tail) takes back. The previous tail is restored first;
    /// then every 64-px tile the new dabs reach is saved (a texture copy, into an atlas that grows
    /// as needed) and the dabs stamped ([`stamp_dabs`](Self::stamp_dabs)). The mask outside the
    /// tail's tiles is not touched, so what a tail costs follows its size. Everything is recorded
    /// into `encoder`, in this order; copies are bit copies, so restoring gives the mask exactly as
    /// it was. Returns the number of tiles saved. A tail whose cells or backup don't fit the
    /// resident budget, or can't be allocated, is [`Unsupported`] and stamps nothing: the previous
    /// tail is then still there and still restorable, as nothing is recorded until what can fail
    /// has succeeded.
    pub fn stamp_tail(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layer: LayerId,
        dabs: &[GpuDab],
    ) -> Result<usize, Unsupported> {
        let Some(ext) = self.external.get(&layer).copied() else {
            return Err(Unsupported("the layer has no external mask (begin_external_mask)".into()));
        };
        let rects: Vec<Rect> = dabs.iter().map(|d| d.rect).collect();
        if rects.iter().all(Rect::is_empty) {
            self.restore_tail(encoder, layer);
            return Ok(0);
        }
        // What can fail comes first, with the previous tail untouched: its restore is recorded
        // once the new cells and backup exist. The cells are made (or grown) before their tiles
        // are saved, so that a tile nothing was stamped into is saved as the zeros it is. The mask
        // changes only once the backup and what the dabs are drawn from are there too.
        let (page, tile) = (self.page as i32, TILE);
        let mut tiles = BTreeSet::new();
        for r in rects.iter().filter(|r| !r.is_empty()) {
            for ty in r.y0.div_euclid(tile)..=(r.y1 - 1).div_euclid(tile) {
                for tx in r.x0.div_euclid(tile)..=(r.x1 - 1).div_euclid(tile) {
                    tiles.insert((tx, ty));
                }
            }
        }
        let slots = tiles.len() as u32;
        let have = self.tails.get(&layer).and_then(|t| t.atlas.as_ref()).map_or(0, |(_, n)| *n);
        // The backup, when the layer's has too few slots: its bytes count with the pages (the atlas
        // it replaces stays until the new one is in), so the cells below are made with room for it.
        let mut atlas = None;
        if have < slots {
            let rows = slots.div_ceil(TAIL_COLS).next_power_of_two();
            let (w, h) = (TAIL_COLS * tile as u32, rows * tile as u32);
            if h > device.limits().max_texture_dimension_2d {
                return Err(Unsupported(format!("the smoothing tail reaches {slots} tiles: more than the backup texture holds")));
            }
            atlas = Some((rows, w, h, u64::from(w) * u64::from(h) * ext.kind.bytes_per_pixel() as u64));
        }
        let (pipeline, bgl) = self.stamp_pipeline(device, ext.kind)?;
        let prepared = self.prepare_cells(device, layer, &ext, &rects, atlas.map_or(0, |a| a.3))?;
        let dabs_ready = self.prepare_dabs(device, queue, pipeline, &bgl, prepared.area, dabs)?;
        let mut grown = None;
        if let Some((rows, w, h, bytes)) = atlas {
            let (texture, error) = first_error(device, || {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("pc_tail_backup"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: ext.kind.format(),
                    usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            });
            if let Some(e) = error {
                return Err(Unsupported(format!("couldn't allocate the smoothing tail's backup: {e}")));
            }
            grown = Some(TailSave { atlas: Some((texture, rows * TAIL_COLS)), bytes, saved: Vec::new() });
        }
        // Nothing can fail from here on (but the stamp itself, which finds its cells in place).
        self.restore_tail(encoder, layer);
        if let Some(save) = grown {
            // Nothing is saved at this point (restored above): a bigger atlas starts empty.
            self.tails.insert(layer, save);
        }
        self.commit_cells(encoder, layer, prepared);
        let mut saved = Vec::with_capacity(tiles.len());
        for (slot, (tx, ty)) in tiles.into_iter().enumerate() {
            let (x, y) = (tx * tile, ty * tile);
            let cell = (x.div_euclid(page), y.div_euclid(page));
            saved.push(SavedTile { cell, x, y, slot: slot as u32 });
        }
        if let Some(save) = self.tails.get_mut(&layer) {
            for t in &saved {
                let (Some(resident), Some((texture, _))) = (self.residents.get(&(layer, Role::Mask, t.cell)), save.atlas.as_ref()) else { continue };
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &resident.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x: (t.x - resident.region.x0) as u32, y: (t.y - resident.region.y0) as u32, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x: (t.slot % TAIL_COLS) * tile as u32, y: (t.slot / TAIL_COLS) * tile as u32, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d { width: tile as u32, height: tile as u32, depth_or_array_layers: 1 },
                );
            }
            save.saved = saved;
        }
        let count = self.tails.get(&layer).map_or(0, |t| t.saved.len());
        self.record_dabs(encoder, layer, &dabs_ready);
        Ok(count)
    }

    /// The stamping pipeline for masks of `kind`, and its bind group layout.
    fn stamp_pipeline(&mut self, device: &wgpu::Device, kind: TexKind) -> Result<(wgpu::RenderPipeline, wgpu::BindGroupLayout), Unsupported> {
        let stamper = self.stamper.get_or_insert_with(|| Stamper::new(device));
        let pipeline = stamper.pipeline(device, kind.format())?;
        Ok((pipeline, stamper.bgl.clone()))
    }

    /// List `dabs` per cell of a mask covering `area` and make the buffers they are drawn from.
    /// Nothing of the mask changes; [`Self::record_dabs`] draws once its cells are in place.
    fn prepare_dabs(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipeline: wgpu::RenderPipeline,
        bgl: &wgpu::BindGroupLayout,
        area: Rect,
        dabs: &[GpuDab],
    ) -> Result<PreparedDabs, Unsupported> {
        // Per cell, the dabs that reach it in stroke order (listed once their cells fit).
        let mut by_cell: BTreeMap<Cell, Vec<usize>> = BTreeMap::new();
        for (i, d) in dabs.iter().enumerate() {
            for cell in cells_over(d.rect, self.page) {
                by_cell.entry(cell).or_default().push(i);
            }
        }
        // Instances of every cell, one after another, and the cell uniforms.
        let mut instances: Vec<f32> = Vec::with_capacity(by_cell.values().map(Vec::len).sum::<usize>() * INSTANCE_FLOATS);
        let mut uniforms = vec![0u8; by_cell.len() * STRIDE as usize];
        let mut draws: Vec<(Cell, std::ops::Range<u64>, u32)> = Vec::new();
        for (n, (cell, list)) in by_cell.iter().enumerate() {
            let region = cell_rect(*cell, self.page).intersect(&area);
            let start = instances.len() as u64 * 4;
            for &i in list {
                instances.extend_from_slice(&dabs[i].instance());
            }
            draws.push((*cell, start..instances.len() as u64 * 4, list.len() as u32));
            let words = [region.x0 as f32, region.y0 as f32, region.width() as f32, region.height() as f32];
            for (k, w) in words.iter().enumerate() {
                if let Some(dst) = uniforms.get_mut(n * STRIDE as usize + k * 4..n * STRIDE as usize + k * 4 + 4) {
                    dst.copy_from_slice(&w.to_le_bytes());
                }
            }
        }
        let ((vbuf, ubuf, group), error) = first_error(device, || {
            let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pc_stamp_dabs"),
                size: instances.len() as u64 * 4,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pc_stamp_cells"),
                size: uniforms.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("pc_stamp_cells"),
                layout: bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &ubuf, offset: 0, size: std::num::NonZeroU64::new(16) }),
                }],
            });
            (vbuf, ubuf, group)
        });
        if let Some(e) = error {
            return Err(Unsupported(format!("couldn't allocate the dab buffers: {e}")));
        }
        queue.write_buffer(&vbuf, 0, &instances.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        queue.write_buffer(&ubuf, 0, &uniforms);
        Ok(PreparedDabs { pipeline, vbuf, group, draws })
    }

    /// Record the passes that draw `prepared` into the cells of `layer`'s mask, which are in place.
    fn record_dabs(&self, encoder: &mut wgpu::CommandEncoder, layer: LayerId, prepared: &PreparedDabs) -> StampStats {
        let mut stats = StampStats::default();
        for (n, (cell, range, count)) in prepared.draws.iter().enumerate() {
            let Some(resident) = self.residents.get(&(layer, Role::Mask, *cell)) else { continue };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pc_stamp_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &resident.view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&prepared.pipeline);
            pass.set_bind_group(0, &prepared.group, &[(n as u64 * STRIDE) as u32]);
            pass.set_vertex_buffer(0, prepared.vbuf.slice(range.clone()));
            pass.draw(0..4, 0..*count);
            stats.passes += 1;
            stats.quads += *count as usize;
        }
        stats
    }

    /// Take back the tail [`stamp_tail`](Self::stamp_tail) stamped: its tiles get the values they
    /// had before it, and it is forgotten (a no-op without a tail). Recorded into `encoder`.
    pub fn restore_tail(&mut self, encoder: &mut wgpu::CommandEncoder, layer: LayerId) {
        let Some(save) = self.tails.get_mut(&layer) else { return };
        let Some((atlas, _)) = save.atlas.as_ref() else { return };
        let tile = TILE as u32;
        for t in std::mem::take(&mut save.saved) {
            let Some(resident) = self.residents.get(&(layer, Role::Mask, t.cell)) else { continue };
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: (t.slot % TAIL_COLS) * tile, y: (t.slot / TAIL_COLS) * tile, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &resident.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: (t.x - resident.region.x0) as u32, y: (t.y - resident.region.y0) as u32, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d { width: tile, height: tile, depth_or_array_layers: 1 },
            );
        }
    }

    /// Stamp `dabs`, in order, into `layer`'s external mask ([`Compositor::begin_external_mask`]),
    /// recording one pass per cell they reach into `encoder`. Cells are made or grown wherever the
    /// dabs reach, zeroed, so the caller passes the dabs the stroke paints. The caller submits
    /// `encoder` before (or with) the render that shows the mask. A mask that doesn't fit the
    /// resident budget, or can't be allocated, is [`Unsupported`], and none of `dabs` is stamped.
    pub fn stamp_dabs(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layer: LayerId,
        dabs: &[GpuDab],
    ) -> Result<StampStats, Unsupported> {
        let Some(ext) = self.external.get(&layer).copied() else {
            return Err(Unsupported("the layer has no external mask (begin_external_mask)".into()));
        };
        let rects: Vec<Rect> = dabs.iter().map(|d| d.rect).collect();
        let mut stats = StampStats::default();
        if rects.iter().all(Rect::is_empty) {
            return Ok(stats);
        }
        let (pipeline, bgl) = self.stamp_pipeline(device, ext.kind)?;
        let prepared = self.prepare_cells(device, layer, &ext, &rects, 0)?;
        let ready = self.prepare_dabs(device, queue, pipeline, &bgl, prepared.area, dabs)?;
        // Nothing can fail from here on.
        stats.cells_created = self.commit_cells(encoder, layer, prepared);
        let drawn = self.record_dabs(encoder, layer, &ready);
        stats.passes = drawn.passes;
        stats.quads = drawn.quads;
        Ok(stats)
    }
}

/// A zeroed texture for an external mask's cell `region`.
fn external_texture(device: &wgpu::Device, kind: TexKind, region: Rect) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pc_external_mask"),
        size: wgpu::Extent3d { width: region.width().max(1), height: region.height().max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: kind.format(),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// The resident page of the external mask's cell `region`, held in `texture`.
fn external_cell(texture: wgpu::Texture, ext: &External, region: Rect) -> Resident {
    let view = texture.create_view(&Default::default());
    Resident {
        texture,
        view,
        region,
        kind: ext.kind,
        format: PixelFormat::GRAY8,
        tiles: HashMap::new(),
        default_nonzero: false,
        default_bits: vec![0],
        doc: ext.doc,
        last_used: 0,
        stamp: 0,
        cmyk: 0,
        ordered: false,
    }
}

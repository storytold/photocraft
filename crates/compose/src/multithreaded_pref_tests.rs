//! #25961: with multithreaded compositing off the CPU compositor stays on the calling thread, and
//! the pixels are the same as with it on.
use super::*;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::vector::{ShapeLayer, VectorMask};
use photocraft_doc::{Adjustment, Effect, FxCommon, LayerMask, Shadow};
use photocraft_geom::Size;
use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

/// The switch is process-wide: one test at a time, and on again afterwards.
struct Switch {
    _held: MutexGuard<'static, ()>,
}
static SWITCH: Mutex<()> = Mutex::new(());
impl Switch {
    fn hold() -> Self {
        Self { _held: SWITCH.lock().unwrap_or_else(PoisonError::into_inner) }
    }
}
impl Drop for Switch {
    fn drop(&mut self) {
        set_multithreaded(true);
    }
}

/// Several tiles in both directions, two layers with effect maps, feathered masks, a feathered
/// shape and an adjustment on top.
fn stack(mode: ColorMode, depth: SampleType) -> Document {
    let mut d = Document::new("t", Size::new(300, 280), mode, depth);
    let format = d.pixel_format();
    let layer = |name: &str, rect: Rect, rgba: [f32; 4], shadow: bool| {
        let mut l = Layer::raster(name, format);
        if let Some(s) = l.surface_mut() {
            s.fill_rect(rect, &photocraft_raster::from_rgba(&format, rgba));
        }
        if shadow {
            l.effects.items.push(Effect::DropShadow(Shadow {
                common: FxCommon::new(BlendMode::Multiply, 0.7),
                color: Color::BLACK,
                angle: 120.0,
                use_global_light: false,
                distance: 9.0,
                spread: 0.2,
                size: 24.0,
                contour: photocraft_doc::Contour::Linear,
                anti_alias: false,
                noise: 0.0,
                knocks_out: true,
            }));
        }
        l
    };
    let mut half = layer("half", Rect::new(90, 70, 295, 275), [0.2, 0.7, 0.4, 0.6], true);
    half.blend = BlendMode::Multiply;
    half.vector_mask = Some(VectorMask { feather: 5.0, ..VectorMask::new(photocraft_vector::shapes::ellipse(95.0, 75.0, 190.0, 190.0)) });
    half.mask = Some(LayerMask { feather: 7.0, ..LayerMask::reveal_all() });
    let path = photocraft_vector::shapes::ellipse(30.0, 40.0, 240.0, 200.0);
    let shape = ShapeLayer { path, fill: Some(Fill::Solid(Color::BLACK)), feather: 6.0, ..ShapeLayer::default() };
    d.layers = vec![
        layer("base", Rect::new(0, 0, 300, 280), [0.8, 0.6, 0.3, 1.0], false),
        layer("box", Rect::new(20, 15, 270, 265), [0.9, 0.1, 0.2, 0.8], true),
        half,
        Layer::new("shape", LayerContent::Shape(shape)),
        Layer::new("invert", LayerContent::Adjustment(Adjustment::Invert)),
    ]
    .into();
    d
}

/// Records the threads that ask for a buffer: every tile and effect map does.
#[derive(Default)]
struct Threads(Mutex<HashSet<ThreadId>>);
impl Threads {
    fn note(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(std::thread::current().id());
    }
}
impl BufferAlloc for Threads {
    type Error = std::convert::Infallible;
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error> {
        self.note();
        InfallibleBufferAlloc.filled(rect, color)
    }
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
        self.note();
        BufferAlloc::clone(&InfallibleBufferAlloc, buffer)
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
        self.note();
        InfallibleBufferAlloc.scalar_filled(rect, value)
    }
}

fn threads_used(d: &Document) -> HashSet<ThreadId> {
    purge_effect_cache();
    let patterns = pattern::PreparedPatterns::new(&d.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(d);
    let cx = Ctx::for_doc(d, &patterns);
    let threads = Threads::default();
    let Ok(_) = render::render_tiled_with_alloc(d, d.bounds(), RENDER_TILE, &cx, None, &threads);
    threads.0.into_inner().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn off_composites_on_the_calling_thread_alone() {
    let _switch = Switch::hold();
    let d = stack(ColorMode::Rgb, SampleType::U8);
    let caller = HashSet::from([std::thread::current().id()]);
    assert_ne!(threads_used(&d), caller, "on: the tiles go to the worker threads");
    set_multithreaded(false);
    assert_eq!(threads_used(&d), caller, "off: nothing leaves the calling thread");
}

#[test]
fn off_gives_the_same_pixels_bit_for_bit() {
    let _switch = Switch::hold();
    let bits = |b: &Buffer| -> Vec<[u32; 4]> { b.px.iter().map(|p| p.map(f32::to_bits)).collect() };
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Grayscale] {
        for depth in [SampleType::U8, SampleType::U16] {
            let draw = |on: bool| {
                // A new document each time: nothing comes from a cache.
                let d = stack(mode, depth);
                set_multithreaded(on);
                purge_effect_cache();
                let whole = render(&d, d.bounds());
                let small = render_reduced_by(&d, d.bounds(), 3);
                (bits(&whole), whole.to_rgba8().pixels, bits(&small), cmyk::render_display(&d, d.bounds()).map(|b| bits(&b)))
            };
            assert!(draw(true) == draw(false), "{mode:?} {depth:?}: the pixels differ");
        }
    }
}

/// The crates below are told to stay on the calling thread, and develop code that only knows rayon
/// gets one worker.
#[test]
fn off_reaches_the_crates_below() {
    use photocraft_raster::serial::parallel_allowed;
    use rayon::prelude::*;
    let _switch = Switch::hold();
    let workers = || par::nested_rayon(|| (0..64).into_par_iter().map(|_| std::thread::current().id()).collect::<HashSet<_>>().len());
    assert!(par::nested(parallel_allowed));
    set_multithreaded(false);
    assert!(!par::nested(parallel_allowed));
    assert!(parallel_allowed(), "only while the call runs");
    assert_eq!(workers(), 1);
}

//! Criterion benchmarks for the framework path: the GIF demuxer + `gif`
//! decoder and the `gif` encoder + GIF muxer, as the registry drives
//! them.
//!
//! The other harnesses (`decode`, `encode`, `roundtrip`, `lzw`) time the
//! standalone API; this one pins what a registry consumer pays, so a
//! change to the trait adapters (options, per-frame records, metadata
//! keys) shows up here and nowhere else.
//!
//! Scenarios:
//!
//!   - `registry_decode_anim_320x240_8f/composited` — open the demuxer on
//!     an 8-frame animation of 160×120 sub-rectangles on a 320×240
//!     screen and decode every packet with the default decoder (full
//!     composited `Rgba` canvases).
//!   - `registry_decode_anim_320x240_8f/layers` — the same file with the
//!     decoder's `layers` option: the sub-rectangles as they are stored,
//!     each with its `image-layer` record.
//!   - `registry_encode_mux_anim_320x240_4f/full_frames` — four full
//!     320×240 `Rgba` frames without a layer record through the encoder
//!     and the muxer (the default path: the muxer rebuilds them as
//!     inter-frame deltas).
//!   - `registry_encode_mux_anim_320x240_4f/layers` — one full frame and
//!     three 160×120 layers carrying the `image-layer` record, written
//!     as they are.
//!
//! Before the timings the harness prints, per scenario, the number of
//! heap allocations and the bytes requested for one run (a counting
//! global allocator), so an allocation regression on a default path is
//! visible without a profiler.
//!
//! Run with:
//!     cargo bench -p oxideav-gif --bench registry

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Cursor, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};

use oxideav_core::{
    CodecId, CodecParameters, Error as CoreError, Frame as CoreFrame, PixelFormat, RuntimeContext,
    StreamInfo, TimeBase, VideoFrame, frame::VideoPlane,
};
use oxideav_gif::layer::{LayerBlend, LayerRecord};
use oxideav_gif::{AnimationBuilder, DisposalMethod, FrameSpec, container, image::Rgb};

struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call is forwarded unchanged to the system allocator;
// the counters are plain atomics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        // SAFETY: same layout, forwarded.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        // SAFETY: `ptr` came from `System` with this layout.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Heap allocations and bytes requested by one call of `f`.
fn count<T>(f: impl FnOnce() -> T) -> (u64, u64) {
    let (a0, b0) = (
        ALLOCATIONS.load(Ordering::Relaxed),
        BYTES.load(Ordering::Relaxed),
    );
    std::hint::black_box(f());
    (
        ALLOCATIONS.load(Ordering::Relaxed) - a0,
        BYTES.load(Ordering::Relaxed) - b0,
    )
}

const SCREEN: (u16, u16) = (320, 240);
const LAYER: (u16, u16) = (160, 120);

fn palette() -> Vec<Rgb> {
    (0..=255u8)
        .map(|i| Rgb::new(i, i.wrapping_mul(3), 255 - i))
        .collect()
}

/// A smooth index pattern that moves with `seed` (compressible, like
/// real animation content).
fn indices(width: u16, height: u16, seed: usize) -> Vec<u8> {
    let (w, h) = (usize::from(width), usize::from(height));
    (0..w * h)
        .map(|i| (((i % w) / 4 + (i / w) / 3 + seed * 7) % 200) as u8)
        .collect()
}

/// 320×240 screen: one full frame, then seven 160×120 sub-rectangles
/// with a transparent index, mixed disposal methods, 4 cs delays.
fn animation() -> Vec<u8> {
    let mut b = AnimationBuilder::new(SCREEN.0, SCREEN.1, palette()).loop_forever();
    b = b
        .add_full_frame(indices(SCREEN.0, SCREEN.1, 0), 4, DisposalMethod::Keep)
        .expect("first frame");
    for f in 1..8usize {
        let disposal = match f % 3 {
            0 => DisposalMethod::Keep,
            1 => DisposalMethod::RestoreBackground,
            _ => DisposalMethod::RestorePrevious,
        };
        let spec = FrameSpec::new(LAYER.0, LAYER.1, indices(LAYER.0, LAYER.1, f))
            .with_offset((f * 20) as u16, (f * 15) as u16)
            .with_delay_centis(4)
            .with_disposal(disposal)
            .with_transparent_index(255u8);
        b = b.add_frame(spec).expect("layer frame");
    }
    b.build().expect("build").to_bytes().expect("encode")
}

fn ctx() -> RuntimeContext {
    let mut ctx = RuntimeContext::new();
    oxideav_gif::register(&mut ctx);
    ctx
}

/// Demux `bytes` and decode every packet; returns the frame count and
/// the bytes of pixels produced.
fn demux_decode(ctx: &RuntimeContext, bytes: &[u8], layers: bool) -> (usize, usize) {
    let reader: Box<dyn oxideav_core::ReadSeek> = Box::new(Cursor::new(bytes.to_vec()));
    let mut demux = container::open_demuxer(reader, &ctx.codecs).expect("open_demuxer");
    let mut params = demux.streams()[0].params.clone();
    if layers {
        params.options.insert("layers", "true");
    }
    let mut dec = ctx.codecs.first_decoder(&params).expect("first_decoder");
    let (mut frames, mut pixels) = (0, 0);
    loop {
        match demux.next_packet() {
            Ok(pkt) => {
                dec.send_packet(&pkt).expect("send_packet");
                while let Ok(CoreFrame::Video(v)) = dec.receive_frame() {
                    frames += 1;
                    pixels += v.planes[0].data.len();
                }
            }
            Err(CoreError::Eof) => break,
            Err(e) => panic!("next_packet: {e}"),
        }
    }
    (frames, pixels)
}

/// A `WriteSeek` whose bytes survive the muxer being dropped.
#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Cursor<Vec<u8>>>>);

impl Write for SharedBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Seek for SharedBuf {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.0.lock().unwrap().seek(pos)
    }
}

fn rgba_frame(width: u16, height: u16, seed: usize, pts: i64) -> VideoFrame {
    let table = palette();
    let data: Vec<u8> = indices(width, height, seed)
        .into_iter()
        .flat_map(|i| {
            let c = table[usize::from(i)];
            [c.r, c.g, c.b, 255]
        })
        .collect();
    VideoFrame {
        pts: Some(pts),
        planes: vec![VideoPlane {
            stride: usize::from(width) * 4,
            data,
        }],
    }
}

/// Four frames for the encoder: full canvases without a record, or one
/// full canvas and three 160×120 layers with their record.
fn encoder_frames(layers: bool) -> Vec<VideoFrame> {
    (0..4usize)
        .map(|f| {
            if !layers {
                return rgba_frame(SCREEN.0, SCREEN.1, f, f as i64 * 4);
            }
            let (w, h, x, y) = if f == 0 {
                (SCREEN.0, SCREEN.1, 0, 0)
            } else {
                (LAYER.0, LAYER.1, f as i32 * 20, f as i32 * 15)
            };
            let record = LayerRecord::new(x, y, u32::from(w), u32::from(h))
                .with_dispose(DisposalMethod::Keep)
                .with_blend(LayerBlend::Over);
            rgba_frame(w, h, f, f as i64 * 4).with_blob(record.to_blob())
        })
        .collect()
}

/// Encode `frames` and mux the packets; returns the file size.
fn encode_mux(ctx: &RuntimeContext, frames: &[VideoFrame]) -> usize {
    let mut params = CodecParameters::video(CodecId::new(oxideav_gif::CODEC_ID_STR));
    params.width = Some(u32::from(SCREEN.0));
    params.height = Some(u32::from(SCREEN.1));
    params.pixel_format = Some(PixelFormat::Rgba);
    let mut enc = ctx.codecs.first_encoder(&params).expect("first_encoder");
    let tb = TimeBase::new(1, 100);
    let mut packets = Vec::with_capacity(frames.len());
    for frame in frames {
        enc.send_frame(&CoreFrame::Video(frame.clone()))
            .expect("send_frame");
        let mut pkt = enc.receive_packet().expect("receive_packet");
        pkt.time_base = tb;
        pkt.duration = Some(4);
        packets.push(pkt);
    }
    let stream = StreamInfo {
        index: 0,
        time_base: tb,
        duration: None,
        start_time: Some(0),
        params: enc.output_params().clone(),
    };
    let out = SharedBuf::default();
    let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(out.clone());
    let mut mux = container::open_muxer(sink, std::slice::from_ref(&stream)).expect("open_muxer");
    mux.write_header().expect("write_header");
    for p in &packets {
        mux.write_packet(p).expect("write_packet");
    }
    mux.write_trailer().expect("write_trailer");
    out.0.lock().unwrap().get_ref().len()
}

fn bench_registry(c: &mut Criterion) {
    let ctx = ctx();
    let file = animation();
    let full = encoder_frames(false);
    let layered = encoder_frames(true);

    for (name, layers) in [("composited", false), ("layers", true)] {
        let (allocs, bytes) = count(|| demux_decode(&ctx, &file, layers));
        let (frames, pixels) = demux_decode(&ctx, &file, layers);
        println!(
            "registry_decode_anim_320x240_8f/{name}: {frames} frames, {pixels} pixel bytes, \
             {allocs} allocations, {bytes} bytes requested"
        );
    }
    for (name, frames) in [("full_frames", &full), ("layers", &layered)] {
        let (allocs, bytes) = count(|| encode_mux(&ctx, frames));
        let size = encode_mux(&ctx, frames);
        println!(
            "registry_encode_mux_anim_320x240_4f/{name}: {size} byte file, \
             {allocs} allocations, {bytes} bytes requested"
        );
    }

    let mut g = c.benchmark_group("registry_decode_anim_320x240_8f");
    g.sample_size(30).measurement_time(Duration::from_secs(4));
    g.bench_function("composited", |b| {
        b.iter(|| demux_decode(&ctx, &file, false))
    });
    g.bench_function("layers", |b| b.iter(|| demux_decode(&ctx, &file, true)));
    g.finish();

    let mut g = c.benchmark_group("registry_encode_mux_anim_320x240_4f");
    g.sample_size(20).measurement_time(Duration::from_secs(6));
    g.bench_function("full_frames", |b| b.iter(|| encode_mux(&ctx, &full)));
    g.bench_function("layers", |b| b.iter(|| encode_mux(&ctx, &layered)));
    g.finish();
}

criterion_group!(benches, bench_registry);
criterion_main!(benches);

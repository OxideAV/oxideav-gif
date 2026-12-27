//! Layer carriage checked against installed tools run as opaque
//! processes: ImageMagick (`magick`) and FFmpeg (`ffmpeg`).
//!
//! * a layered file this crate writes is read by the tools with the
//!   offsets, sizes, disposal methods, delays and play count the
//!   records and the metadata asked for, and composes to the same
//!   canvases;
//! * files the tools write come out of the `gif` decoder's `layers`
//!   mode with the records the tools report, and the layers compose to
//!   the canvases the tools show.
//!
//! Only the tools' output is consulted. A tool that is not installed
//! skips its checks at run time (a note on stderr), so the suite does
//! not depend on the machine.

#![cfg(feature = "registry")]

use std::io::{Cursor, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use oxideav_core::{
    CodecId, CodecParameters, Error as CoreError, Frame as CoreFrame, Packet, PixelFormat,
    RuntimeContext, StreamInfo, VideoFrame, frame::VideoPlane,
};
use oxideav_gif::container::{self, TIME_BASE};
use oxideav_gif::layer::LayerRecord;
use oxideav_gif::{CODEC_ID_STR, DisposalMethod};

// ---- tools ------------------------------------------------------------------

/// `true` when `tool -version` runs.
fn installed(tool: &str) -> bool {
    let ok = Command::new(tool)
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("SKIP: `{tool}` is not installed");
    }
    ok
}

/// Run `tool args…` and return its stdout; panics with stderr on failure.
fn run(tool: &str, args: &[&str]) -> Vec<u8> {
    let out = Command::new(tool)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("spawn {tool}: {e}"));
    assert!(
        out.status.success(),
        "{tool} {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// A scratch file removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("oxideav-gif-layers-{}-{name}", std::process::id()));
        Self(path)
    }
    fn path(&self) -> &str {
        self.0.to_str().expect("utf-8 temp path")
    }
    fn write(self, bytes: &[u8]) -> Self {
        std::fs::write(&self.0, bytes).expect("write scratch file");
        self
    }
    fn read(&self) -> Vec<u8> {
        std::fs::read(&self.0).expect("read scratch file")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// What ImageMagick reports per frame: `width height +x +y dispose delay`.
fn magick_frames(path: &str) -> Vec<String> {
    let out = run(
        "magick",
        &["identify", "-format", "%w %h %X %Y %D %T\n", path],
    );
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The play count ImageMagick reports (`Iterations`).
fn magick_iterations(path: &str) -> String {
    let out = String::from_utf8(run("magick", &["identify", "-verbose", path])).unwrap();
    out.lines()
        .find_map(|l| l.trim().strip_prefix("Iterations: "))
        .expect("an Iterations line")
        .to_owned()
}

/// The canvases ImageMagick composes (`-coalesce`), straight RGBA.
fn magick_canvases(path: &str, canvas: usize) -> Vec<Vec<u8>> {
    let raw = run("magick", &[path, "-coalesce", "-depth", "8", "rgba:-"]);
    assert_eq!(raw.len() % (canvas * 4), 0);
    raw.chunks_exact(canvas * 4).map(<[u8]>::to_vec).collect()
}

/// The canvases FFmpeg decodes, straight RGBA.
fn ffmpeg_canvases(path: &str, canvas: usize) -> Vec<Vec<u8>> {
    let raw = run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-i",
            path,
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-",
        ],
    );
    assert_eq!(raw.len() % (canvas * 4), 0);
    raw.chunks_exact(canvas * 4).map(<[u8]>::to_vec).collect()
}

// ---- this crate, through the registry -----------------------------------------

fn ctx() -> RuntimeContext {
    let mut ctx = RuntimeContext::new();
    oxideav_gif::register(&mut ctx);
    ctx
}

struct Opened {
    metadata: Vec<(String, String)>,
    delays: Vec<i64>,
    frames: Vec<VideoFrame>,
}

fn open(ctx: &RuntimeContext, bytes: &[u8], layers: bool) -> Opened {
    let reader: Box<dyn oxideav_core::ReadSeek> = Box::new(Cursor::new(bytes.to_vec()));
    let mut demux = container::open_demuxer(reader, &ctx.codecs).expect("open_demuxer");
    let mut params = demux.streams()[0].params.clone();
    if layers {
        params.options.insert("layers", "true");
    }
    let mut dec = ctx.codecs.first_decoder(&params).expect("first_decoder");
    let metadata = demux.metadata().to_vec();
    let (mut delays, mut frames) = (Vec::new(), Vec::new());
    loop {
        match demux.next_packet() {
            Ok(pkt) => {
                dec.send_packet(&pkt).expect("send_packet");
                delays.push(pkt.duration.unwrap_or(0));
                while let Ok(CoreFrame::Video(v)) = dec.receive_frame() {
                    frames.push(v);
                }
            }
            Err(CoreError::Eof) => break,
            Err(e) => panic!("next_packet: {e}"),
        }
    }
    Opened {
        metadata,
        delays,
        frames,
    }
}

fn value<'a>(metadata: &'a [(String, String)], key: &str) -> Option<&'a str> {
    metadata
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn record_of(frame: &VideoFrame) -> LayerRecord {
    LayerRecord::from_frame(frame).unwrap().expect("a record")
}

/// A layer as ImageMagick's `%w %h %X %Y %D %T` line.
fn line(frame: &VideoFrame, delay: i64) -> String {
    let r = record_of(frame);
    let dispose = match r.dispose {
        DisposalMethod::None => "Undefined",
        DisposalMethod::Keep => "None",
        DisposalMethod::RestoreBackground => "Background",
        DisposalMethod::RestorePrevious => "Previous",
    };
    format!(
        "{} {} {:+} {:+} {dispose} {delay}",
        r.width, r.height, r.x, r.y
    )
}

/// Compose `layers` from their records: draw over, snapshot, dispose
/// (`RestoreBackground` clears to transparent).
fn compose(canvas: (usize, usize), layers: &[VideoFrame]) -> Vec<Vec<u8>> {
    let mut screen = vec![0u8; canvas.0 * canvas.1 * 4];
    let mut out = Vec::new();
    for layer in layers {
        let r = record_of(layer);
        let before = screen.clone();
        let (w, h) = (r.width as usize, r.height as usize);
        let (x0, y0) = (r.x as usize, r.y as usize);
        let src = &layer.planes[0].data;
        for y in 0..h {
            for x in 0..w {
                let at = ((y0 + y) * canvas.0 + x0 + x) * 4;
                let px = &src[(y * w + x) * 4..][..4];
                if px[3] != 0 {
                    screen[at..at + 4].copy_from_slice(px);
                }
            }
        }
        out.push(screen.clone());
        match r.dispose {
            DisposalMethod::RestoreBackground => {
                for y in 0..h {
                    let at = ((y0 + y) * canvas.0 + x0) * 4;
                    screen[at..at + w * 4].fill(0);
                }
            }
            DisposalMethod::RestorePrevious => screen = before,
            _ => {}
        }
    }
    out
}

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

fn solid(width: u32, height: u32, rgba: [u8; 4], record: LayerRecord) -> VideoFrame {
    VideoFrame {
        pts: None,
        planes: vec![VideoPlane {
            stride: width as usize * 4,
            data: rgba.repeat((width * height) as usize),
        }],
    }
    .with_blob(record.to_blob())
}

/// A 20×16 animation written from four frames carrying layer records,
/// three plays, red background.
fn written_by_this_crate(ctx: &RuntimeContext) -> Vec<u8> {
    let mut green = solid(
        5,
        5,
        [0, 255, 0, 255],
        LayerRecord::new(10, 2, 5, 5).with_dispose(DisposalMethod::Keep),
    );
    // One transparent pixel in the middle of the green layer.
    green.planes[0].data[12 * 4..13 * 4].copy_from_slice(&[0, 0, 0, 0]);
    let frames = [
        (
            solid(
                20,
                16,
                [255, 0, 0, 255],
                LayerRecord::new(0, 0, 20, 16).with_dispose(DisposalMethod::Keep),
            ),
            5,
        ),
        (
            solid(
                6,
                4,
                [0, 0, 255, 255],
                LayerRecord::new(3, 5, 6, 4).with_dispose(DisposalMethod::RestorePrevious),
            ),
            7,
        ),
        (green, 12),
        (
            solid(
                4,
                3,
                [255, 255, 255, 255],
                LayerRecord::new(16, 13, 4, 3).with_dispose(DisposalMethod::RestoreBackground),
            ),
            3,
        ),
    ];
    let mut params = CodecParameters::video(CodecId::new(CODEC_ID_STR));
    params.width = Some(20);
    params.height = Some(16);
    params.pixel_format = Some(PixelFormat::Rgba);
    let mut enc = ctx.codecs.first_encoder(&params).expect("first_encoder");
    let mut packets: Vec<Packet> = Vec::new();
    for (frame, delay) in &frames {
        enc.send_frame(&CoreFrame::Video(frame.clone())).unwrap();
        let mut pkt = enc.receive_packet().unwrap();
        pkt.time_base = TIME_BASE;
        pkt.duration = Some(*delay);
        packets.push(pkt);
    }
    let stream = StreamInfo {
        index: 0,
        time_base: TIME_BASE,
        duration: None,
        start_time: Some(0),
        params: enc.output_params().clone(),
    };
    let out = SharedBuf::default();
    let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(out.clone());
    let mut mux = container::open_muxer(sink, std::slice::from_ref(&stream)).unwrap();
    mux.set_metadata(&[
        ("loop_count".to_string(), "3".to_string()),
        ("background_color".to_string(), "#ff0000ff".to_string()),
    ])
    .unwrap();
    mux.write_header().unwrap();
    for p in &packets {
        mux.write_packet(p).unwrap();
    }
    mux.write_trailer().unwrap();
    out.0.lock().unwrap().get_ref().clone()
}

// ---- checks -----------------------------------------------------------------

#[test]
fn imagemagick_reads_the_layers_this_crate_writes() {
    if !installed("magick") {
        return;
    }
    let ctx = ctx();
    let bytes = written_by_this_crate(&ctx);
    let file = Scratch::new("ours-magick.gif").write(&bytes);

    assert_eq!(
        magick_frames(file.path()),
        [
            "20 16 +0 +0 None 5",
            "6 4 +3 +5 Previous 7",
            "5 5 +10 +2 None 12",
            "4 3 +16 +13 Background 3",
        ]
    );
    // Three plays: the tool counts plays, as the `loop_count` key does.
    assert_eq!(magick_iterations(file.path()), "3");

    // The tool composes the same canvases as this crate's decoder.
    let ours = open(&ctx, &bytes, false);
    let theirs = magick_canvases(file.path(), 20 * 16);
    assert_eq!(theirs.len(), 4);
    for (i, (a, b)) in ours.frames.iter().zip(&theirs).enumerate() {
        assert_eq!(&a.planes[0].data, b, "canvas {i}");
    }
    // And the layers read back say what the tool says.
    let layers = open(&ctx, &bytes, true);
    let lines: Vec<String> = layers
        .frames
        .iter()
        .zip(&layers.delays)
        .map(|(f, d)| line(f, *d))
        .collect();
    assert_eq!(lines, magick_frames(file.path()));
    assert_eq!(value(&layers.metadata, "loop_count"), Some("3"));
    assert_eq!(
        value(&layers.metadata, "background_color"),
        Some("#ff0000ff")
    );
}

#[test]
fn ffmpeg_decodes_the_layers_this_crate_writes() {
    if !installed("ffmpeg") {
        return;
    }
    let ctx = ctx();
    let bytes = written_by_this_crate(&ctx);
    let file = Scratch::new("ours-ffmpeg.gif").write(&bytes);
    let ours = open(&ctx, &bytes, false);
    let theirs = ffmpeg_canvases(file.path(), 20 * 16);
    assert_eq!(theirs.len(), 4);
    for (i, (a, b)) in ours.frames.iter().zip(&theirs).enumerate() {
        assert_eq!(&a.planes[0].data, b, "canvas {i}");
    }
}

#[test]
fn imagemagick_files_give_the_records_it_reports() {
    if !installed("magick") {
        return;
    }
    let ctx = ctx();
    let file = Scratch::new("magick.gif");
    run(
        "magick",
        &[
            "-size",
            "20x16",
            "xc:red",
            "-loop",
            "4",
            "(",
            "-size",
            "6x4",
            "xc:blue",
            "-set",
            "page",
            "+3+5",
            "-set",
            "dispose",
            "Background",
            "-set",
            "delay",
            "7",
            ")",
            "(",
            "-size",
            "5x5",
            "xc:#00ff00",
            "-set",
            "page",
            "+10+2",
            "-set",
            "dispose",
            "Previous",
            "-set",
            "delay",
            "12",
            ")",
            "(",
            "-size",
            "2x3",
            "xc:white",
            "-set",
            "page",
            "+18+13",
            "-set",
            "dispose",
            "None",
            "-set",
            "delay",
            "1",
            ")",
            file.path(),
        ],
    );
    let bytes = file.read();
    let layers = open(&ctx, &bytes, true);
    assert_eq!(layers.frames.len(), 4);

    let records: Vec<LayerRecord> = layers.frames.iter().map(record_of).collect();
    assert_eq!(
        records,
        [
            LayerRecord::new(0, 0, 20, 16),
            LayerRecord::new(3, 5, 6, 4).with_dispose(DisposalMethod::RestoreBackground),
            LayerRecord::new(10, 2, 5, 5).with_dispose(DisposalMethod::RestorePrevious),
            LayerRecord::new(18, 13, 2, 3).with_dispose(DisposalMethod::Keep),
        ]
    );
    assert_eq!(layers.delays, [0, 7, 12, 1]);
    // What the tool itself reports for its file.
    let lines: Vec<String> = layers
        .frames
        .iter()
        .zip(&layers.delays)
        .map(|(f, d)| line(f, *d))
        .collect();
    assert_eq!(lines, magick_frames(file.path()));
    // Plays: the tool was asked for 4 and reports 4.
    assert_eq!(magick_iterations(file.path()), "4");
    assert_eq!(value(&layers.metadata, "loop_count"), Some("4"));

    // The layers are the solid rectangles asked for.
    for (frame, rgba) in layers.frames.iter().zip([
        [255, 0, 0, 255],
        [0, 0, 255, 255],
        [0, 255, 0, 255],
        [255, 255, 255, 255],
    ]) {
        let (texels, _) = frame.planes[0].data.as_chunks::<4>();
        assert!(texels.iter().all(|p| *p == rgba));
    }
    // Composed from the records (background = transparent, the tool's
    // reading), they are the tool's canvases. The colour under a fully
    // transparent pixel is not part of the picture.
    let visible = |canvases: Vec<Vec<u8>>| -> Vec<Vec<u8>> {
        canvases
            .into_iter()
            .map(|mut c| {
                let (texels, _) = c.as_chunks_mut::<4>();
                for px in texels.iter_mut().filter(|px| px[3] == 0) {
                    *px = [0; 4];
                }
                c
            })
            .collect()
    };
    let ours = visible(compose((20, 16), &layers.frames));
    let theirs = visible(magick_canvases(file.path(), 20 * 16));
    assert_eq!(ours.len(), 4);
    for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
        assert!(a == b, "canvas {i} differs from the tool's");
    }
    // The area restored to the background is transparent in both.
    assert_eq!(ours[2][(5 * 20 + 3) * 4..][..4], [0, 0, 0, 0]);

    // This crate's compositor restores that area to the background
    // colour instead (red here); so does the other tool on this file.
    let composited = open(&ctx, &bytes, false);
    assert_eq!(
        composited.frames[2].planes[0].data[(5 * 20 + 3) * 4..][..4],
        [255, 0, 0, 255]
    );
    if installed("ffmpeg") {
        let theirs = ffmpeg_canvases(file.path(), 20 * 16);
        assert_eq!(theirs.len(), 4);
        for (i, (a, b)) in composited.frames.iter().zip(&theirs).enumerate() {
            assert!(&a.planes[0].data == b, "composited canvas {i}");
        }
    }
}

#[test]
fn ffmpeg_files_compose_from_their_layers_to_what_ffmpeg_shows() {
    if !installed("ffmpeg") {
        return;
    }
    let ctx = ctx();
    let file = Scratch::new("ffmpeg.gif");
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=32x24:rate=5:duration=1",
            "-loop",
            "2",
            file.path(),
        ],
    );
    let bytes = file.read();
    let layers = open(&ctx, &bytes, true);
    assert_eq!(layers.frames.len(), 5);
    assert!(layers.delays.iter().all(|d| *d == 20));
    // The tool stores the later frames as changed rectangles.
    assert!(
        layers
            .frames
            .iter()
            .any(|f| record_of(f).width * record_of(f).height < 32 * 24),
        "sub-rectangle frames expected"
    );
    // Composed from the records they are what the tool decodes, and
    // what this crate's composited decoder gives.
    let ours = compose((32, 24), &layers.frames);
    assert!(
        ours == ffmpeg_canvases(file.path(), 32 * 24),
        "layers do not compose to the tool's canvases"
    );
    let composited = open(&ctx, &bytes, false);
    for (a, b) in ours.iter().zip(&composited.frames) {
        assert_eq!(a, &b.planes[0].data);
    }
    // The play count agrees with a second tool when it is there.
    let plays = value(&layers.metadata, "loop_count").expect("a loop count");
    assert_eq!(plays, "3", "2 repeats in the file are 3 plays");
    if installed("magick") {
        assert_eq!(magick_iterations(file.path()), plays);
    }
}

//! Layer carriage through the framework registry: the `gif` decoder's
//! `layers` option (raw sub-rectangles with the `image-layer` record),
//! the encoder writing the record back, and the stream-level facts —
//! loop count (plays) and background colour — on the demuxer and the
//! muxer.

#![cfg(feature = "registry")]

use std::io::{Cursor, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

use oxideav_core::{
    CodecId, CodecParameters, Decoder, Error as CoreError, Frame as CoreFrame, MetadataBlob,
    Packet, PixelFormat, RuntimeContext, StreamInfo, VideoFrame, frame::VideoPlane,
};
use oxideav_gif::container::{self, TIME_BASE};
use oxideav_gif::layer::{LAYER_BLOB_KIND, LayerBlend, LayerRecord};
use oxideav_gif::{
    Block, CODEC_ID_STR, DisposalMethod, GifDecoder, GifDecoderOptions, GifFile, GifFrameData,
    GraphicControl, PlainText, Rgb, Version, app_ext::LoopControl, decode, parse,
};

// ---- plumbing ---------------------------------------------------------------

fn ctx() -> RuntimeContext {
    let mut ctx = RuntimeContext::new();
    oxideav_gif::register(&mut ctx);
    ctx
}

fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

fn open(ctx: &RuntimeContext, bytes: &[u8]) -> Box<dyn oxideav_core::Demuxer> {
    let reader: Box<dyn oxideav_core::ReadSeek> = Box::new(Cursor::new(bytes.to_vec()));
    container::open_demuxer(reader, &ctx.codecs).expect("open_demuxer")
}

fn drain(dec: &mut dyn Decoder, out: &mut Vec<VideoFrame>) -> Result<(), CoreError> {
    loop {
        match dec.receive_frame() {
            Ok(CoreFrame::Video(v)) => out.push(v),
            Ok(_) => panic!("non-video frame"),
            Err(CoreError::NeedMore) | Err(CoreError::Eof) => return Ok(()),
            Err(e) => return Err(e),
        }
    }
}

/// What [`pump`] yields: the stream, the container metadata, the
/// packets and the decoded frames.
type Pumped = (
    StreamInfo,
    Vec<(String, String)>,
    Vec<Packet>,
    Vec<VideoFrame>,
);

/// Demux `bytes` and decode every packet, with or without the decoder's
/// `layers` option.
fn pump(ctx: &RuntimeContext, bytes: &[u8], layers: bool) -> Pumped {
    let mut demux = open(ctx, bytes);
    let stream = demux.streams()[0].clone();
    let metadata = demux.metadata().to_vec();
    let mut params = stream.params.clone();
    if layers {
        params.options.insert("layers", "true");
    }
    let mut dec = ctx.codecs.first_decoder(&params).expect("first_decoder");
    let (mut packets, mut frames) = (Vec::new(), Vec::new());
    loop {
        match demux.next_packet() {
            Ok(pkt) => {
                dec.send_packet(&pkt).expect("send_packet");
                drain(dec.as_mut(), &mut frames).expect("receive_frame");
                packets.push(pkt);
            }
            Err(CoreError::Eof) => break,
            Err(e) => panic!("next_packet: {e}"),
        }
    }
    dec.flush().unwrap();
    drain(dec.as_mut(), &mut frames).unwrap();
    (stream, metadata, packets, frames)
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

fn mux(stream: &StreamInfo, packets: &[Packet], metadata: &[(String, String)]) -> Vec<u8> {
    let out = SharedBuf::default();
    let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(out.clone());
    let mut mux = container::open_muxer(sink, std::slice::from_ref(stream)).expect("open_muxer");
    mux.set_metadata(metadata).expect("set_metadata");
    mux.write_header().unwrap();
    for p in packets {
        mux.write_packet(p).unwrap();
    }
    mux.write_trailer().unwrap();
    out.0.lock().unwrap().get_ref().clone()
}

fn encoder_params(canvas: (u32, u32), format: PixelFormat) -> CodecParameters {
    let mut params = CodecParameters::video(CodecId::new(CODEC_ID_STR));
    params.width = Some(canvas.0);
    params.height = Some(canvas.1);
    params.pixel_format = Some(format);
    params
}

/// Send `frames` (delays in centiseconds) through the `gif` encoder on
/// a `canvas`-sized stream.
fn encode(
    ctx: &RuntimeContext,
    params: &CodecParameters,
    frames: &[(VideoFrame, i64)],
) -> Result<(StreamInfo, Vec<Packet>), CoreError> {
    let mut enc = ctx.codecs.first_encoder(params).expect("first_encoder");
    let mut packets = Vec::new();
    let mut pts = 0;
    for (frame, delay) in frames {
        enc.send_frame(&CoreFrame::Video(frame.clone()))?;
        let mut pkt = enc.receive_packet()?;
        pkt.time_base = TIME_BASE;
        pkt.pts = Some(pts);
        pkt.dts = Some(pts);
        pkt.duration = Some(*delay);
        pts += delay;
        packets.push(pkt);
    }
    let stream = StreamInfo {
        index: 0,
        time_base: TIME_BASE,
        duration: None,
        start_time: Some(0),
        params: enc.output_params().clone(),
    };
    Ok((stream, packets))
}

fn rgba_frame(width: usize, pixels: &[[u8; 4]]) -> VideoFrame {
    VideoFrame {
        pts: None,
        planes: vec![VideoPlane {
            stride: width * 4,
            data: pixels.concat(),
        }],
    }
}

fn record_of(frame: &VideoFrame) -> LayerRecord {
    LayerRecord::from_frame(frame)
        .expect("record parses")
        .expect("frame carries a record")
}

/// `(left, top, width, height, disposal, delay)` of every §20 image.
fn geometry(file: &GifFile) -> Vec<(u16, u16, u16, u16, DisposalMethod, u16)> {
    file.frames()
        .map(|f| {
            let g = f.graphic_control.unwrap_or_default();
            (f.left, f.top, f.width, f.height, g.disposal, g.delay_centis)
        })
        .collect()
}

/// Composite `layers` from their records alone: draw *over*, snapshot,
/// dispose (background = `background`). What a consumer of the layered
/// output rebuilds.
fn composite(canvas: (usize, usize), background: [u8; 4], layers: &[VideoFrame]) -> Vec<Vec<u8>> {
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
                let px = &src[(y * w + x) * 4..][..4];
                if px[3] != 0 {
                    screen[((y0 + y) * canvas.0 + x0 + x) * 4..][..4].copy_from_slice(px);
                }
            }
        }
        out.push(screen.clone());
        match r.dispose {
            DisposalMethod::RestoreBackground => {
                for y in 0..h {
                    for x in 0..w {
                        screen[((y0 + y) * canvas.0 + x0 + x) * 4..][..4]
                            .copy_from_slice(&background);
                    }
                }
            }
            DisposalMethod::RestorePrevious => screen = before,
            _ => {}
        }
    }
    out
}

// ---- fixtures ---------------------------------------------------------------

fn gce(delay: u16, disposal: DisposalMethod, ti: Option<u8>) -> GraphicControl {
    GraphicControl {
        disposal,
        user_input: false,
        transparent_index: ti,
        delay_centis: delay,
    }
}

fn image(
    rect: (u16, u16, u16, u16),
    indices: Vec<u8>,
    local: Option<Vec<Rgb>>,
    control: Option<GraphicControl>,
) -> Block {
    Block::Image(GifFrameData {
        left: rect.0,
        top: rect.1,
        width: rect.2,
        height: rect.3,
        local_palette: local,
        palette_sorted: false,
        interlaced: false,
        indices,
        graphic_control: control,
    })
}

const TABLE: [Rgb; 4] = [
    Rgb { r: 0, g: 0, b: 0 },
    Rgb {
        r: 255,
        g: 255,
        b: 255,
    },
    Rgb { r: 0, g: 0, b: 255 },
    Rgb { r: 255, g: 0, b: 0 },
];

/// 8×6 screen, background index 2 (blue), 4 repeats (5 plays), four
/// frames: a full canvas (keep), a 3×2 at (2, 1) with a transparent
/// index (restore to background), a 4×3 at (4, 3) with a Local Color
/// Table (restore to previous), a 2×2 at (0, 4) without a Graphic
/// Control Extension.
fn animation() -> GifFile {
    GifFile {
        version: Version::Gif89a,
        screen_width: 8,
        screen_height: 6,
        color_resolution: 1,
        global_palette_sorted: false,
        background_index: 2,
        pixel_aspect_ratio: 0,
        global_palette: Some(TABLE.to_vec()),
        blocks: vec![
            Block::Application(
                LoopControl {
                    loop_count: Some(4),
                    buffer_size: None,
                }
                .to_application(),
            ),
            image(
                (0, 0, 8, 6),
                (0..48).map(|i| [1u8, 3][(i / 3) % 2]).collect(),
                None,
                Some(gce(5, DisposalMethod::Keep, None)),
            ),
            image(
                (2, 1, 3, 2),
                vec![0, 3, 0, 2, 0, 1],
                None,
                Some(gce(7, DisposalMethod::RestoreBackground, Some(0))),
            ),
            image(
                (4, 3, 4, 3),
                (0..12).map(|i| (i % 3) as u8).collect(),
                Some(vec![
                    rgb(10, 200, 30),
                    rgb(200, 10, 30),
                    rgb(7, 7, 7),
                    rgb(1, 2, 3),
                ]),
                Some(gce(9, DisposalMethod::RestorePrevious, None)),
            ),
            image((0, 4, 2, 2), vec![3, 2, 2, 3], None, None),
        ],
    }
}

// ---- decoder ----------------------------------------------------------------

#[test]
fn the_codec_declares_the_record_and_the_option() {
    let ctx = ctx();
    let id = CodecId::new(CODEC_ID_STR);
    let kind = LayerRecord::kind();
    assert_eq!(kind.as_str(), "image-layer");
    assert_eq!(LAYER_BLOB_KIND, "image-layer");
    assert!(
        ctx.codecs
            .implementations(&id)
            .iter()
            .all(|i| i.caps.embeds_blob(&kind))
    );
    let schema = ctx.codecs.decoder_options_schema(&id).expect("schema");
    assert_eq!(
        schema.iter().map(|f| f.name).collect::<Vec<_>>(),
        ["layers"]
    );
}

#[test]
fn default_output_is_composited_and_carries_no_record() {
    let ctx = ctx();
    let bytes = animation().to_bytes().unwrap();
    let (stream, _, _, frames) = pump(&ctx, &bytes, false);
    assert_eq!(stream.params.pixel_format, Some(PixelFormat::Rgba));
    assert_eq!(frames.len(), 4);
    for f in &frames {
        assert_eq!(f.planes[0].data.len(), 8 * 6 * 4);
        assert!(f.blobs().is_empty());
        assert_eq!(LayerRecord::from_frame(f).unwrap(), None);
    }
    // `layers=false` is the default spelled out.
    let mut params = stream.params.clone();
    params.options.insert("layers", "false");
    let mut dec = oxideav_gif::make_decoder(&params).unwrap();
    let mut demux = open(&ctx, &bytes);
    dec.send_packet(&demux.next_packet().unwrap()).unwrap();
    let mut got = Vec::new();
    drain(dec.as_mut(), &mut got).unwrap();
    assert_eq!(got[0].planes[0].data, frames[0].planes[0].data);
}

#[test]
fn layers_are_the_stored_rectangles_with_the_exact_record() {
    let ctx = ctx();
    let source = animation();
    let bytes = source.to_bytes().unwrap();
    let (stream, _, packets, layers) = pump(&ctx, &bytes, true);
    // The stream is unchanged: the canvas and the layout.
    assert_eq!(
        (stream.params.width, stream.params.height),
        (Some(8), Some(6))
    );
    assert_eq!(layers.len(), 4);

    // The exact record bytes of every layer (canvas words 0).
    let want: [[u8; 28]; 4] = [
        [
            1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 6, 0, 0, 0,
        ],
        [
            1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0,
        ],
        [
            1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0,
        ],
        [
            1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0,
        ],
    ];
    for (i, (layer, want)) in layers.iter().zip(want).enumerate() {
        let blobs = layer.blobs();
        assert_eq!(blobs.len(), 1, "layer {i}");
        assert_eq!(blobs[0].kind.as_str(), "image-layer");
        assert_eq!(blobs[0].data, want, "layer {i}");
        let r = record_of(layer);
        assert_eq!(r.blend, LayerBlend::Over);
        assert_eq!((r.canvas_width, r.canvas_height), (0, 0));
        // The planes hold the record's size, not the stream's.
        assert_eq!(layer.planes[0].stride, r.width as usize * 4);
        assert_eq!(
            layer.planes[0].data.len(),
            (r.width * r.height * 4) as usize
        );
        assert_eq!(layer.pts, packets[i].pts);
    }

    // Pixels: the table colours, alpha 0 at the Transparency Index.
    assert_eq!(
        layers[1].planes[0].data,
        [
            [0, 0, 0, 0],
            [255, 0, 0, 255],
            [0, 0, 0, 0],
            [0, 0, 255, 255],
            [0, 0, 0, 0],
            [255, 255, 255, 255]
        ]
        .concat()
    );
    // The Local Color Table of the third image.
    assert_eq!(
        layers[2].planes[0].data[..8],
        [10, 200, 30, 255, 200, 10, 30, 255]
    );

    // Compositing the layers from their records gives the default
    // decoder's canvases (which restore to the background colour).
    let (_, _, _, composited) = pump(&ctx, &bytes, false);
    let rebuilt = composite((8, 6), [0, 0, 255, 255], &layers);
    for (i, (a, b)) in rebuilt.iter().zip(&composited).enumerate() {
        assert_eq!(a, &b.planes[0].data, "canvas {i}");
    }
}

#[test]
fn whole_stream_packets_and_the_direct_constructor_give_the_same_layers() {
    let ctx = ctx();
    let bytes = animation().to_bytes().unwrap();
    let (_, _, _, want) = pump(&ctx, &bytes, true);
    // One packet holding the whole file, no container record.
    let params = CodecParameters::video(CodecId::new(CODEC_ID_STR));
    let pkt = Packet::new(0, TIME_BASE, bytes.clone());
    let mut dec = GifDecoder::from_params(&params).with_layers(true);
    dec.send_packet(&pkt).unwrap();
    let mut got = Vec::new();
    drain(&mut dec, &mut got).unwrap();
    assert_eq!(got.len(), want.len());
    for (i, (a, b)) in got.iter().zip(&want).enumerate() {
        assert_eq!(a.planes[0].data, b.planes[0].data, "layer {i}");
        assert_eq!(a.blobs(), b.blobs(), "layer {i}");
        assert_eq!(a.pts, Some(i as i64));
    }
    // `GifDecoder::from_params` honours the option too.
    let mut with_option = params.clone();
    with_option.options.insert("layers", "1");
    assert_eq!(
        GifDecoderOptions::from_params(&with_option).unwrap(),
        GifDecoderOptions::new().with_layers(true)
    );
    let mut dec = GifDecoder::from_params(&with_option);
    dec.send_packet(&pkt).unwrap();
    let mut again = Vec::new();
    drain(&mut dec, &mut again).unwrap();
    assert_eq!(again.len(), want.len());
    assert_eq!(again[1].blobs(), want[1].blobs());
}

#[test]
fn a_still_layer_keeps_the_native_layout() {
    let ctx = ctx();
    // 6×4 screen, one 3×2 image at (1, 1), no transparent index: the
    // default decode is `Pal8` with a synthetic transparent entry.
    let file = GifFile {
        version: Version::Gif89a,
        screen_width: 6,
        screen_height: 4,
        color_resolution: 1,
        global_palette_sorted: false,
        background_index: 0,
        pixel_aspect_ratio: 0,
        global_palette: Some(TABLE.to_vec()),
        blocks: vec![image(
            (1, 1, 3, 2),
            vec![0, 1, 2, 3, 2, 1],
            None,
            Some(gce(0, DisposalMethod::Keep, None)),
        )],
    };
    let bytes = file.to_bytes().unwrap();
    let (stream, _, _, composited) = pump(&ctx, &bytes, false);
    let (_, _, _, layers) = pump(&ctx, &bytes, true);
    assert_eq!(stream.params.pixel_format, Some(PixelFormat::Pal8));
    assert_eq!(composited[0].planes[0].data.len(), 6 * 4);
    assert_eq!(layers.len(), 1);
    let layer = &layers[0];
    assert_eq!(layer.planes[0].stride, 3);
    assert_eq!(layer.planes[0].data, [0, 1, 2, 3, 2, 1]);
    // The same palette and palette-alpha record as the composited still.
    assert_eq!(layer.palette(), composited[0].palette());
    assert_eq!(layer.palette_alpha(), composited[0].palette_alpha());
    assert_eq!(
        record_of(layer),
        LayerRecord::new(1, 1, 3, 2).with_dispose(DisposalMethod::Keep)
    );

    // 256 opaque entries and an uncovered screen: the still is `Rgba`.
    let table: Vec<Rgb> = (0..=255u8).map(|i| rgb(i, 255 - i, i ^ 0x55)).collect();
    let file = GifFile {
        version: Version::Gif87a,
        screen_width: 5,
        screen_height: 3,
        color_resolution: 7,
        global_palette_sorted: false,
        background_index: 7,
        pixel_aspect_ratio: 0,
        global_palette: Some(table.clone()),
        blocks: vec![image((2, 1, 2, 2), vec![200, 201, 202, 203], None, None)],
    };
    let bytes = file.to_bytes().unwrap();
    let (stream, _, _, layers) = pump(&ctx, &bytes, true);
    assert_eq!(stream.params.pixel_format, Some(PixelFormat::Rgba));
    assert_eq!(record_of(&layers[0]), LayerRecord::new(2, 1, 2, 2));
    let want: Vec<u8> = (200..204usize)
        .flat_map(|i| [table[i].r, table[i].g, table[i].b, 255])
        .collect();
    assert_eq!(layers[0].planes[0].data, want);
}

#[test]
fn a_plain_text_block_is_a_layer_of_its_grid() {
    let ctx = ctx();
    let file = GifFile {
        version: Version::Gif89a,
        screen_width: 24,
        screen_height: 20,
        color_resolution: 1,
        global_palette_sorted: false,
        background_index: 0,
        pixel_aspect_ratio: 0,
        global_palette: Some(TABLE.to_vec()),
        blocks: vec![
            image((0, 0, 24, 20), vec![0; 24 * 20], None, None),
            Block::PlainText {
                params: PlainText {
                    left: 4,
                    top: 3,
                    width: 16,
                    height: 8,
                    cell_width: 8,
                    cell_height: 8,
                    fg_color_index: 1,
                    bg_color_index: 3,
                    text: b"Hi".to_vec(),
                },
                graphic_control: Some(gce(3, DisposalMethod::RestorePrevious, None)),
            },
        ],
    };
    let bytes = file.to_bytes().unwrap();
    let (_, _, _, layers) = pump(&ctx, &bytes, true);
    assert_eq!(layers.len(), 2);
    assert_eq!(
        record_of(&layers[1]),
        LayerRecord::new(4, 3, 16, 8).with_dispose(DisposalMethod::RestorePrevious)
    );
    let text = &layers[1].planes[0].data;
    assert_eq!(text.len(), 16 * 8 * 4);
    // Every cell pixel is foreground or background, both present.
    let (texels, _) = text.as_chunks::<4>();
    assert!(
        texels
            .iter()
            .all(|p| *p == [255, 255, 255, 255] || *p == [255, 0, 0, 255])
    );
    assert!(texels.contains(&[255, 255, 255, 255]));
    // Same canvases as the composited decoder.
    let (_, _, _, composited) = pump(&ctx, &bytes, false);
    let rebuilt = composite((24, 20), [0, 0, 0, 255], &layers);
    assert_eq!(rebuilt[1], composited[1].planes[0].data);
}

// ---- encoder + muxer --------------------------------------------------------

#[test]
fn decode_layers_then_encode_them_reproduces_the_file_structure() {
    let ctx = ctx();
    let source = animation();
    let bytes = source.to_bytes().unwrap();
    let (stream, metadata, packets, layers) = pump(&ctx, &bytes, true);
    assert_eq!(
        metadata,
        [
            ("loop_count".to_string(), "5".to_string()),
            ("background_color".to_string(), "#0000ffff".to_string()),
        ]
    );

    let frames: Vec<(VideoFrame, i64)> = layers
        .iter()
        .zip(&packets)
        .map(|(l, p)| (l.clone(), p.duration.unwrap_or(0)))
        .collect();
    let params = encoder_params((8, 6), stream.params.pixel_format.unwrap());
    let (out_stream, out_packets) = encode(&ctx, &params, &frames).unwrap();
    // Every packet is a stream on the canvas holding the layer's rectangle.
    for (pkt, layer) in out_packets.iter().zip(&layers) {
        let file = parse(&pkt.data).unwrap();
        let r = record_of(layer);
        assert_eq!((file.screen_width, file.screen_height), (8, 6));
        let f = file.frames().next().unwrap();
        assert_eq!(
            (
                i32::from(f.left),
                i32::from(f.top),
                u32::from(f.width),
                u32::from(f.height)
            ),
            (r.x, r.y, r.width, r.height)
        );
    }
    let written = mux(&out_stream, &out_packets, &metadata);
    let file = parse(&written).unwrap();

    // Offsets, sizes, disposal and delays are the source's — the muxer
    // did not re-optimise the layers.
    assert_eq!(geometry(&file), geometry(&source));
    assert_eq!(
        geometry(&file),
        [
            (0, 0, 8, 6, DisposalMethod::Keep, 5),
            (2, 1, 3, 2, DisposalMethod::RestoreBackground, 7),
            (4, 3, 4, 3, DisposalMethod::RestorePrevious, 9),
            (0, 4, 2, 2, DisposalMethod::None, 0),
        ]
    );
    // Loop count (4 repeats = 5 plays) and background colour.
    assert_eq!(file.loop_count(), Some(4));
    assert_eq!(file.background_color(), Some(rgb(0, 0, 255)));

    // Read back: the same stream facts, the same layers, the same canvases.
    let (_, metadata2, packets2, layers2) = pump(&ctx, &written, true);
    assert_eq!(metadata2, metadata);
    assert_eq!(layers2.len(), layers.len());
    for (i, (a, b)) in layers2.iter().zip(&layers).enumerate() {
        assert_eq!(a.blobs(), b.blobs(), "record {i}");
        assert_eq!(a.planes[0].data, b.planes[0].data, "pixels {i}");
        assert_eq!(packets2[i].duration, packets[i].duration, "delay {i}");
    }
    let (_, _, _, canvases) = pump(&ctx, &bytes, false);
    let (_, _, _, canvases2) = pump(&ctx, &written, false);
    for (i, (a, b)) in canvases2.iter().zip(&canvases).enumerate() {
        assert_eq!(a.planes[0].data, b.planes[0].data, "canvas {i}");
    }
}

const R: [u8; 4] = [255, 0, 0, 255];
const G: [u8; 4] = [0, 255, 0, 255];
const B: [u8; 4] = [0, 0, 255, 255];
const W: [u8; 4] = [255, 255, 255, 255];
const T: [u8; 4] = [9, 9, 9, 0];

fn layer(pixels: &[[u8; 4]], record: LayerRecord) -> VideoFrame {
    rgba_frame(record.width as usize, pixels).with_blob(record.to_blob())
}

/// Encode + mux `frames` on a 4×4 canvas and parse the file.
fn written(ctx: &RuntimeContext, frames: &[VideoFrame]) -> GifFile {
    let frames: Vec<_> = frames.iter().map(|f| (f.clone(), 2)).collect();
    let params = encoder_params((4, 4), PixelFormat::Rgba);
    let (stream, packets) = encode(ctx, &params, &frames).unwrap();
    parse(&mux(&stream, &packets, &[])).unwrap()
}

/// The RGBA a §20 image paints (`None` = left alone).
fn painted(file: &GifFile, f: &GifFrameData) -> Vec<Option<[u8; 3]>> {
    let table = f
        .local_palette
        .as_deref()
        .or(file.global_palette.as_deref())
        .unwrap();
    let ti = f.graphic_control.and_then(|g| g.transparent_index);
    f.indices
        .iter()
        .map(|&i| {
            (Some(i) != ti).then(|| {
                let c = table[usize::from(i)];
                [c.r, c.g, c.b]
            })
        })
        .collect()
}

#[test]
fn what_gif_cannot_store_is_mapped_to_the_nearest() {
    let ctx = ctx();
    let base = rgba_frame(4, &[W; 16]).with_blob(
        LayerRecord::new(0, 0, 4, 4)
            .with_dispose(DisposalMethod::Keep)
            .to_blob(),
    );
    let nine = [R, G, B, G, B, R, B, R, G];

    // A layer reaching past the top-left corner is cut to the canvas.
    let file = written(
        &ctx,
        &[base.clone(), layer(&nine, LayerRecord::new(-1, -1, 3, 3))],
    );
    let f = file.frames().nth(1).unwrap();
    assert_eq!((f.left, f.top, f.width, f.height), (0, 0, 2, 2));
    assert_eq!(
        painted(&file, f),
        [B, R, R, G].map(|p| Some([p[0], p[1], p[2]]))
    );

    // Past the bottom-right corner.
    let file = written(
        &ctx,
        &[base.clone(), layer(&nine, LayerRecord::new(3, 2, 3, 3))],
    );
    let f = file.frames().nth(1).unwrap();
    assert_eq!((f.left, f.top, f.width, f.height), (3, 2, 1, 2));
    assert_eq!(painted(&file, f), [R, G].map(|p| Some([p[0], p[1], p[2]])));

    // Entirely outside: one pixel that paints nothing, the frame kept.
    for (x, y, at) in [(10, 10, (3, 3)), (-7, 1, (0, 1)), (2, -3, (2, 0))] {
        let file = written(
            &ctx,
            &[
                base.clone(),
                layer(
                    &nine,
                    LayerRecord::new(x, y, 3, 3).with_dispose(DisposalMethod::RestorePrevious),
                ),
            ],
        );
        assert_eq!(file.frames().count(), 2);
        let f = file.frames().nth(1).unwrap();
        assert_eq!((f.left, f.top, f.width, f.height), (at.0, at.1, 1, 1));
        assert_eq!(painted(&file, f), [None]);
        assert_eq!(
            f.graphic_control.unwrap().disposal,
            DisposalMethod::RestorePrevious
        );
    }

    // Blending "source" has no GIF form: written as "over", byte for
    // byte the same file.
    let quad = [R, T, T, G];
    let over = LayerRecord::new(1, 1, 2, 2).with_dispose(DisposalMethod::Keep);
    let a = written(&ctx, &[base.clone(), layer(&quad, over)]);
    let b = written(
        &ctx,
        &[
            base.clone(),
            layer(&quad, over.with_blend(LayerBlend::Source)),
        ],
    );
    assert_eq!(a, b);
    let f = a.frames().nth(1).unwrap();
    assert_eq!(
        painted(&a, f),
        [Some([255, 0, 0]), None, None, Some([0, 255, 0])]
    );

    // Canvas words that repeat the stream's size are accepted; others
    // are refused.
    let params = encoder_params((4, 4), PixelFormat::Rgba);
    let same = layer(&quad, over.with_canvas(4, 4));
    assert!(encode(&ctx, &params, &[(same, 1)]).is_ok());
    for (cw, ch) in [(5, 4), (4, 3), (0, 9)] {
        let other = layer(&quad, over.with_canvas(cw, ch));
        assert!(matches!(
            encode(&ctx, &params, &[(other, 1)]),
            Err(CoreError::InvalidData(_))
        ));
    }
}

#[test]
fn a_single_layer_and_an_indexed_layer_are_written_in_place() {
    let ctx = ctx();
    // One layered frame: the muxer writes the packet as it is.
    let record = LayerRecord::new(1, 2, 2, 1).with_dispose(DisposalMethod::RestoreBackground);
    let params = encoder_params((4, 4), PixelFormat::Rgba);
    let (stream, packets) = encode(&ctx, &params, &[(layer(&[R, G], record), 3)]).unwrap();
    let bytes = mux(&stream, &packets, &[]);
    assert_eq!(bytes, packets[0].data);
    let file = parse(&bytes).unwrap();
    assert_eq!((file.screen_width, file.screen_height), (4, 4));
    assert_eq!(
        geometry(&file),
        [(1, 2, 2, 1, DisposalMethod::RestoreBackground, 0)]
    );
    // The standalone decoder places it on the screen.
    let img = decode(&bytes).unwrap();
    assert_eq!((img.width(), img.height()), (4, 4));

    // A `Pal8` layer: indices + palette side-channel + palette alpha.
    let mut frame = VideoFrame {
        pts: None,
        planes: vec![VideoPlane {
            stride: 3,
            data: vec![0, 1, 2, 2, 1, 0],
        }],
    };
    frame.set_palette(vec![1, 2, 3, 40, 50, 60, 7, 8, 9]);
    frame.set_palette_alpha(vec![255, 255, 0]);
    frame.push_blob(
        LayerRecord::new(1, 0, 3, 2)
            .with_dispose(DisposalMethod::Keep)
            .to_blob(),
    );
    let params = encoder_params((4, 4), PixelFormat::Pal8);
    let (stream, packets) = encode(&ctx, &params, &[(frame, 1)]).unwrap();
    let file = parse(&mux(&stream, &packets, &[])).unwrap();
    assert_eq!(geometry(&file), [(1, 0, 3, 2, DisposalMethod::Keep, 0)]);
    let f = file.frames().next().unwrap();
    assert_eq!(f.indices, [0, 1, 2, 2, 1, 0]);
    assert_eq!(f.graphic_control.unwrap().transparent_index, Some(2));
}

#[test]
fn frames_without_a_record_are_written_as_before() {
    let ctx = ctx();
    let params = encoder_params((4, 4), PixelFormat::Rgba);
    let mut second = [W; 16];
    second[5] = R;
    let frames = [(rgba_frame(4, &[W; 16]), 4), (rgba_frame(4, &second), 4)];
    let (stream, packets) = encode(&ctx, &params, &frames).unwrap();
    // Full-screen stills without a disposal method …
    for p in &packets {
        let file = parse(&p.data).unwrap();
        assert_eq!(geometry(&file), [(0, 0, 4, 4, DisposalMethod::None, 0)]);
    }
    // … which the muxer still rebuilds as inter-frame deltas.
    let file = parse(&mux(&stream, &packets, &[])).unwrap();
    let second = file.frames().nth(1).unwrap();
    assert!(
        u32::from(second.width) * u32::from(second.height) < 16,
        "the second picture is stored as its changed rectangle"
    );
}

// ---- hostile input ----------------------------------------------------------

#[test]
fn malformed_records_and_short_planes_are_refused() {
    let ctx = ctx();
    let params = encoder_params((4, 4), PixelFormat::Rgba);
    let good = LayerRecord::new(0, 0, 2, 2).to_bytes();
    let mut bad_version = good;
    bad_version[0] = 2;
    let mut bad_dispose = good;
    bad_dispose[1] = 4;
    let mut zero_width = good;
    zero_width[20] = 0;
    for data in [
        good[..27].to_vec(),
        [good.as_slice(), &[0]].concat(),
        vec![1],
        bad_version.to_vec(),
        bad_dispose.to_vec(),
        zero_width.to_vec(),
    ] {
        let frame = rgba_frame(2, &[R; 4]).with_blob(MetadataBlob::new(LayerRecord::kind(), data));
        assert!(matches!(
            encode(&ctx, &params, &[(frame, 1)]),
            Err(CoreError::InvalidData(_))
        ));
    }
    // The planes must hold the record's size.
    let frame = rgba_frame(2, &[R; 4]).with_blob(LayerRecord::new(0, 0, 3, 3).to_blob());
    assert!(encode(&ctx, &params, &[(frame, 1)]).is_err());
    // Extreme offsets and sizes do not overflow.
    for record in [
        LayerRecord::new(i32::MIN, i32::MIN, 2, 2),
        LayerRecord::new(i32::MAX, i32::MAX, 2, 2),
        LayerRecord::new(i32::MIN, 0, u32::MAX, 1),
    ] {
        let frame = rgba_frame(2, &[R; 4]).with_blob(record.to_blob());
        let _ = encode(&ctx, &params, &[(frame, 1)]);
    }
    // A layer needs a canvas.
    let mut no_canvas = encoder_params((4, 4), PixelFormat::Rgba);
    no_canvas.width = None;
    let frame = rgba_frame(2, &[R; 4]).with_blob(LayerRecord::new(0, 0, 2, 2).to_blob());
    assert!(encode(&ctx, &no_canvas, &[(frame, 1)]).is_err());
}

#[test]
fn a_malformed_layers_option_is_refused_and_other_options_ignored() {
    let ctx = ctx();
    let mut params = CodecParameters::video(CodecId::new(CODEC_ID_STR));
    params.options.insert("layers", "sometimes");
    assert!(matches!(
        oxideav_gif::make_decoder(&params),
        Err(CoreError::InvalidData(_))
    ));
    assert!(ctx.codecs.first_decoder(&params).is_err());
    // Options meant for another stage do not disturb the decoder.
    let mut params = CodecParameters::video(CodecId::new(CODEC_ID_STR));
    params.options.insert("loop_count", "3");
    params.options.insert("threads", "4");
    assert!(oxideav_gif::make_decoder(&params).is_ok());
}

#[test]
fn hostile_streams_fail_cleanly_in_layer_mode() {
    let bytes = animation().to_bytes().unwrap();
    let params = CodecParameters::video(CodecId::new(CODEC_ID_STR));
    let feed = |data: Vec<u8>| {
        let mut dec = GifDecoder::from_params(&params).with_layers(true);
        let res = dec.send_packet(&Packet::new(0, TIME_BASE, data));
        let mut out = Vec::new();
        drain(&mut dec, &mut out).unwrap();
        (res, out)
    };
    // Every truncation: an error or frames, never a panic.
    for len in 0..bytes.len() {
        let (res, out) = feed(bytes[..len].to_vec());
        assert!(res.is_err() || !out.is_empty(), "truncated at {len}");
    }
    // Every single-byte corruption.
    for at in 0..bytes.len() {
        for flip in [0x01u8, 0x80, 0xFF] {
            let mut bad = bytes.clone();
            bad[at] ^= flip;
            let (res, out) = feed(bad);
            if res.is_ok() {
                for f in &out {
                    let r = record_of(f);
                    assert_eq!(f.planes[0].data.len(), (r.width * r.height * 4) as usize);
                    assert!(r.x >= 0 && r.y >= 0);
                }
            }
        }
    }
    // An image that escapes the Logical Screen (screen width 8 → 3).
    let mut escaped = bytes.clone();
    escaped[6] = 3;
    assert!(feed(escaped).0.is_err());
    // No graphic block at all.
    assert!(
        feed(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec())
            .0
            .is_err()
    );

    // The allocation limit applies to a layer's own size.
    let mut tight = params.clone();
    tight.limits.max_alloc_bytes_per_frame = 100;
    let mut dec = GifDecoder::from_params(&tight).with_layers(true);
    let res = dec.send_packet(&Packet::new(0, TIME_BASE, bytes.clone()));
    assert!(res.is_err(), "an 8×6 RGBA layer is 192 bytes");

    // Split animation packets must share one canvas.
    let ctx = ctx();
    let mut demux = open(&ctx, &bytes);
    let mut stream_params = demux.streams()[0].params.clone();
    stream_params.options.insert("layers", "true");
    let mut dec = ctx.codecs.first_decoder(&stream_params).unwrap();
    let first = demux.next_packet().unwrap();
    dec.send_packet(&first).unwrap();
    let mut other = demux.next_packet().unwrap();
    other.data[6] = 9; // another Logical Screen width
    assert!(dec.send_packet(&other).is_err());
    // After a reset the decoder takes the new canvas.
    dec.reset().unwrap();
    dec.send_packet(&other).unwrap();
}

// ---- background colour ------------------------------------------------------

#[test]
fn the_demuxer_reports_the_background_colour_when_the_file_states_one() {
    let ctx = ctx();
    let value = |file: &GifFile| {
        let bytes = file.to_bytes().unwrap();
        let demux = open(&ctx, &bytes);
        demux
            .metadata()
            .iter()
            .find(|(k, _)| k == container::BACKGROUND_COLOR_KEY)
            .map(|(_, v)| v.clone())
    };
    let mut file = animation();
    assert_eq!(value(&file).as_deref(), Some("#0000ffff"));
    file.background_index = 3;
    assert_eq!(value(&file).as_deref(), Some("#ff0000ff"));
    // An index past the table names no colour.
    file.background_index = 200;
    assert_eq!(value(&file), None);
    // No Global Color Table: no background colour.
    let mut local = animation();
    local.blocks.truncate(2);
    if let Some(Block::Image(f)) = local.blocks.last_mut() {
        f.local_palette = Some(TABLE.to_vec());
    }
    local.global_palette = None;
    local.background_index = 0;
    assert_eq!(value(&local), None);
}

#[test]
fn the_muxer_writes_the_background_colour_as_a_table_index() {
    let ctx = ctx();
    let params = encoder_params((4, 4), PixelFormat::Rgba);
    let mut second = [W; 16];
    second[0] = R;
    let frames = [(rgba_frame(4, &[W; 16]), 4), (rgba_frame(4, &second), 4)];
    let (stream, packets) = encode(&ctx, &params, &frames).unwrap();
    let with = |value: &str, packets: &[Packet]| {
        let meta = [("background_color".to_string(), value.to_string())];
        parse(&mux(&stream, packets, &meta)).unwrap()
    };
    let plain = parse(&mux(&stream, &packets, &[])).unwrap();

    // A colour the table holds: its index.
    for packets in [&packets[..], &packets[..1]] {
        let file = with("#ffffff", packets);
        assert_eq!(file.background_color(), Some(rgb(255, 255, 255)));
        // A colour it does not hold: appended (the table has room).
        for value in ["#102030ff", "102030", "#10AB20cd30efffff"] {
            let file = with(value, packets);
            assert_eq!(
                file.background_color(),
                Some(rgb(0x10, 0x20, 0x30)),
                "{value}"
            );
        }
    }
    // The pictures are untouched by the extra entry.
    let file = with("#102030ff", &packets);
    let bytes = file.to_bytes().unwrap();
    let (_, metadata, _, canvases) = pump(&ctx, &bytes, false);
    assert!(metadata.contains(&("background_color".to_string(), "#102030ff".to_string())));
    let (_, _, _, want) = pump(&ctx, &plain.to_bytes().unwrap(), false);
    for (a, b) in canvases.iter().zip(&want) {
        assert_eq!(a.planes[0].data, b.planes[0].data);
    }

    // A transparent background has no GIF form: the file is as without.
    assert_eq!(with("#10203000", &packets), plain);

    // Malformed values are refused.
    for value in ["", "#12345", "red", "#gggggg", "#1234567890"] {
        let out = SharedBuf::default();
        let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(out.clone());
        let mut mux = container::open_muxer(sink, std::slice::from_ref(&stream)).unwrap();
        let meta = [("background_color".to_string(), value.to_string())];
        assert!(
            matches!(mux.set_metadata(&meta), Err(CoreError::InvalidData(_))),
            "{value:?}"
        );
    }
}

#[test]
fn a_full_table_takes_the_closest_entry_for_the_background() {
    let ctx = ctx();
    // 256 greys as an indexed frame: the Global Color Table is full.
    let mut frame = VideoFrame {
        pts: None,
        planes: vec![VideoPlane {
            stride: 16,
            data: (0..=255u8).collect(),
        }],
    };
    frame.set_palette((0..=255u8).flat_map(|i| [i, i, i]).collect());
    let params = encoder_params((16, 16), PixelFormat::Pal8);
    let (stream, packets) = encode(&ctx, &params, &[(frame, 1)]).unwrap();
    let meta = [("background_color".to_string(), "#c8cac9ff".to_string())];
    let file = parse(&mux(&stream, &packets, &meta)).unwrap();
    assert_eq!(file.global_palette.as_ref().unwrap().len(), 256);
    assert_eq!(file.background_color(), Some(rgb(201, 201, 201)));
}

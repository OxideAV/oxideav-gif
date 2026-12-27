//! Container string metadata through the registry (round 483):
//! `Muxer::set_metadata` / `carries_metadata_key` on the GIF muxer
//! write `comment` pairs as §24 Comment Extensions and `loop_count` as
//! the NETSCAPE2.0 *Looping* block; `Demuxer::metadata` reads both
//! back. Every other key is dropped and reported as not carried.

#![cfg(feature = "registry")]

use std::io::{Cursor, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

use oxideav_core::{
    CodecId, CodecParameters, Demuxer, Error as CoreError, Frame as CoreFrame, MetadataBlob, Muxer,
    Packet, PixelFormat, RuntimeContext, StreamInfo, TimeBase, VideoFrame,
};
use oxideav_gif::container;
use oxideav_gif::{CODEC_ID_STR, GifImage, comment_blob, comment_blob_kind, parse};

fn ctx() -> RuntimeContext {
    let mut ctx = RuntimeContext::new();
    oxideav_gif::register(&mut ctx);
    ctx
}

#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Cursor<Vec<u8>>>>);

impl SharedBuf {
    fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().get_ref().clone()
    }
}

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

fn open_mux(stream: &StreamInfo) -> (SharedBuf, Box<dyn Muxer>) {
    let buf = SharedBuf::default();
    let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(buf.clone());
    let mux = container::open_muxer(sink, std::slice::from_ref(stream)).expect("open_muxer");
    (buf, mux)
}

/// Mux `packets` under `stream` with `meta` handed to `set_metadata`.
fn mux_with(stream: &StreamInfo, packets: &[Packet], meta: &[(String, String)]) -> Vec<u8> {
    let (buf, mut mux) = open_mux(stream);
    mux.set_metadata(meta).expect("set_metadata");
    mux.write_header().unwrap();
    for p in packets {
        mux.write_packet(p).unwrap();
    }
    mux.write_trailer().unwrap();
    buf.bytes()
}

fn open(ctx: &RuntimeContext, bytes: &[u8]) -> Box<dyn Demuxer> {
    let reader: Box<dyn oxideav_core::ReadSeek> = Box::new(Cursor::new(bytes.to_vec()));
    container::open_demuxer(reader, &ctx.codecs).expect("open_demuxer")
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn values<'a>(meta: &'a [(String, String)], key: &str) -> Vec<&'a str> {
    meta.iter()
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .collect()
}

fn params(w: u32, h: u32, blobs: Vec<MetadataBlob>) -> CodecParameters {
    let mut p = CodecParameters::video(CodecId::new(CODEC_ID_STR));
    p.width = Some(w);
    p.height = Some(h);
    p.pixel_format = Some(PixelFormat::Rgb24);
    p.blobs = blobs;
    p
}

fn rgb_frame(w: u32, h: u32, seed: u8) -> VideoFrame {
    let px: Vec<u8> = (0..w * h)
        .flat_map(|i| [seed, (i as u8).wrapping_mul(40), 7])
        .collect();
    VideoFrame::from(GifImage::from_rgb8(w, h, px).unwrap())
}

fn encoder_packets(
    ctx: &RuntimeContext,
    params: &CodecParameters,
    frames: usize,
) -> (StreamInfo, Vec<Packet>) {
    let mut enc = ctx.codecs.first_encoder(params).expect("first_encoder");
    let mut packets = Vec::new();
    for i in 0..frames {
        let mut vf = rgb_frame(4, 2, i as u8 * 50);
        vf.pts = Some(i as i64 * 10);
        enc.send_frame(&CoreFrame::Video(vf)).unwrap();
        let mut pkt = enc.receive_packet().unwrap();
        pkt.time_base = TimeBase::new(1, 100);
        pkt.duration = Some(10);
        packets.push(pkt);
    }
    enc.flush().unwrap();
    let stream = StreamInfo {
        index: 0,
        time_base: TimeBase::new(1, 100),
        duration: None,
        start_time: Some(0),
        params: enc.output_params().clone(),
    };
    (stream, packets)
}

#[test]
fn muxer_carries_comment_loop_count_and_background_only() {
    let ctx = ctx();
    let (stream, _) = encoder_packets(&ctx, &params(4, 2, Vec::new()), 1);
    let (_, mux) = open_mux(&stream);
    assert!(mux.carries_metadata_key("comment"));
    assert!(mux.carries_metadata_key("loop_count"));
    assert!(mux.carries_metadata_key("background_color"));
    for k in ["title", "artist", "copyright", "date", "description", ""] {
        assert!(!mux.carries_metadata_key(k), "{k}");
    }
    assert_eq!(
        container::METADATA_KEYS,
        ["comment", "loop_count", "background_color"]
    );
}

#[test]
fn still_comments_round_trip_in_order_other_keys_dropped() {
    let ctx = ctx();
    let (stream, packets) = encoder_packets(&ctx, &params(4, 2, Vec::new()), 1);
    let long = "x".repeat(700); // three §24.c.iii sub-blocks
    let meta = pairs(&[
        ("title", "not carried"),
        ("comment", "first"),
        ("artist", "nobody"),
        ("comment", "zweite — ünïcødé"),
        ("comment", ""),
        ("comment", &long),
    ]);
    let bytes = mux_with(&stream, &packets, &meta);
    assert_eq!(&bytes[..6], b"GIF89a", "§24.b: Comment needs 89a");
    let demux = open(&ctx, &bytes);
    let got = demux.metadata();
    assert_eq!(
        values(got, "comment"),
        ["first", "zweite — ünïcødé", long.as_str()],
        "every non-empty comment, in order"
    );
    assert!(values(got, "title").is_empty());
    assert!(values(got, "artist").is_empty());
    let file = parse(&bytes).unwrap();
    assert!(file.comments_in_recommended_position());
    // Pixels untouched by the rewrite.
    assert_eq!(
        oxideav_gif::decode(&bytes).unwrap().planes,
        oxideav_gif::decode(&packets[0].data).unwrap().planes
    );
}

#[test]
fn no_carried_key_leaves_a_single_packet_verbatim() {
    let ctx = ctx();
    let mut p = params(4, 2, Vec::new());
    p.options.insert("loop_count", "-1");
    let (stream, packets) = encoder_packets(&ctx, &p, 1);
    let bytes = mux_with(&stream, &packets, &pairs(&[("title", "t")]));
    assert_eq!(bytes, packets[0].data);
}

#[test]
fn animation_comments_and_loop_count_round_trip() {
    let ctx = ctx();
    let (stream, packets) = encoder_packets(&ctx, &params(4, 2, Vec::new()), 3);
    let meta = pairs(&[("comment", "anim"), ("loop_count", "3")]);
    let bytes = mux_with(&stream, &packets, &meta);
    let demux = open(&ctx, &bytes);
    let got: Vec<_> = demux
        .metadata()
        .iter()
        .filter(|(k, _)| k != "background_color")
        .cloned()
        .collect();
    assert_eq!(got, pairs(&[("loop_count", "3"), ("comment", "anim")]));
    // Three plays are two repeats in the file.
    let file = parse(&bytes).unwrap();
    assert_eq!(file.loop_count(), Some(2));
    assert_eq!(file.frames().count(), 3);
}

#[test]
fn loop_count_pair_replaces_the_option_and_the_packets_block() {
    let ctx = ctx();
    // The encoder's default option writes loop forever (0) into each
    // packet; the pair wins.
    let (stream, packets) = encoder_packets(&ctx, &params(4, 2, Vec::new()), 2);
    let bytes = mux_with(&stream, &packets, &pairs(&[("loop_count", "65535")]));
    let file = parse(&bytes).unwrap();
    assert_eq!(file.loop_count(), Some(65534), "plays - 1 repeats");
    let loops = file
        .application_extensions()
        .filter(|a| oxideav_gif::app_ext::LoopControl::from_application(a).is_some())
        .count();
    assert_eq!(loops, 1, "exactly one Looping block");

    // `-1` writes none.
    let bytes = mux_with(&stream, &packets, &pairs(&[("loop_count", "-1")]));
    assert_eq!(parse(&bytes).unwrap().loop_count(), None);
    assert!(values(open(&ctx, &bytes).metadata(), "loop_count").is_empty());

    // A single packet takes the pair too.
    let bytes = mux_with(&stream, &packets[..1], &pairs(&[("loop_count", "7")]));
    assert_eq!(parse(&bytes).unwrap().loop_count(), Some(6));
}

/// The key counts plays (`0` = forever); the NETSCAPE2.0 field counts
/// the repeats after the first pass.
#[test]
fn loop_count_is_plays_on_both_sides() {
    let ctx = ctx();
    let (stream, packets) = encoder_packets(&ctx, &params(4, 2, Vec::new()), 2);
    // (plays handed to the muxer, Looping field written, plays read back)
    for (plays, field, back) in [
        ("0", Some(0u16), Some("0")),
        ("1", None, None),
        ("2", Some(1), Some("2")),
        ("5", Some(4), Some("5")),
        ("65536", Some(65535), Some("65536")),
        // Past the 16-bit field: the most the file can state.
        ("65537", Some(65535), Some("65536")),
        ("4294967295", Some(65535), Some("65536")),
    ] {
        let bytes = mux_with(&stream, &packets, &pairs(&[("loop_count", plays)]));
        assert_eq!(parse(&bytes).unwrap().loop_count(), field, "{plays} plays");
        let demux = open(&ctx, &bytes);
        assert_eq!(
            values(demux.metadata(), "loop_count").first().copied(),
            back,
            "{plays} plays"
        );
    }
    assert_eq!(container::repeats_to_plays(0), 0);
    assert_eq!(container::repeats_to_plays(1), 2);
    assert_eq!(container::repeats_to_plays(65535), 65536);
    assert_eq!(container::plays_to_repeats(0), Some(0));
    assert_eq!(container::plays_to_repeats(1), None);
    assert_eq!(container::plays_to_repeats(2), Some(1));
}

#[test]
fn bad_loop_count_is_invalid_data() {
    let ctx = ctx();
    let (stream, _) = encoder_packets(&ctx, &params(4, 2, Vec::new()), 1);
    for v in ["-2", "forever", "", "1.5", "0x10"] {
        let (_, mut mux) = open_mux(&stream);
        let err = mux.set_metadata(&pairs(&[("loop_count", v)])).unwrap_err();
        assert!(matches!(err, CoreError::InvalidData(_)), "{v}: {err:?}");
    }
}

#[test]
fn later_call_replaces_and_empty_clears() {
    let ctx = ctx();
    let mut p = params(4, 2, Vec::new());
    p.options.insert("loop_count", "-1");
    let (stream, packets) = encoder_packets(&ctx, &p, 1);
    let (buf, mut mux) = open_mux(&stream);
    mux.set_metadata(&pairs(&[("comment", "old")])).unwrap();
    mux.set_metadata(&pairs(&[("comment", "new")])).unwrap();
    mux.write_header().unwrap();
    mux.write_packet(&packets[0]).unwrap();
    mux.write_trailer().unwrap();
    assert_eq!(
        values(open(&ctx, &buf.bytes()).metadata(), "comment"),
        ["new"]
    );
    // After the trailer the set is refused.
    assert!(matches!(
        mux.set_metadata(&[]),
        Err(CoreError::InvalidData(_))
    ));

    let (buf, mut mux) = open_mux(&stream);
    mux.set_metadata(&pairs(&[("comment", "old")])).unwrap();
    mux.set_metadata(&[]).unwrap();
    mux.write_header().unwrap();
    mux.write_packet(&packets[0]).unwrap();
    mux.write_trailer().unwrap();
    assert_eq!(buf.bytes(), packets[0].data, "cleared: verbatim");
}

#[test]
fn comment_pair_and_matching_blob_write_one_comment() {
    let ctx = ctx();
    // The encoder writes the stream's `gif-comment` blobs into each
    // packet; the pair with the same text is not written again.
    let blobs = vec![comment_blob(b"shared".to_vec())];
    let (stream, packets) = encoder_packets(&ctx, &params(4, 2, blobs), 2);
    let meta = pairs(&[("comment", "shared"), ("comment", "extra")]);
    for n in [1, 2] {
        let bytes = mux_with(&stream, &packets[..n], &meta);
        let file = parse(&bytes).unwrap();
        let got: Vec<&[u8]> = file.comments().collect();
        assert_eq!(got.len(), 2, "{n} packet(s): {got:?}");
        assert!(got.contains(&b"shared".as_slice()));
        assert!(got.contains(&b"extra".as_slice()));
    }
}

/// Open → mux with `demux.metadata()` and the stream blobs → open: the
/// text pairs and the blobs come back identical, a non-UTF-8 comment
/// keeps its raw bytes, and nothing is duplicated.
#[test]
fn demux_remux_with_both_channels_is_identity() {
    let ctx = ctx();
    let blobs = vec![
        comment_blob(b"plain ascii".to_vec()),
        comment_blob(b"\xFF\xFEbinary\x00".to_vec()),
    ];
    let mut p = params(4, 2, blobs);
    p.options.insert("loop_count", "2");
    for frames in [1usize, 3] {
        let (stream, packets) = encoder_packets(&ctx, &p, frames);
        let source = mux_with(&stream, &packets, &[]);
        let demux = open(&ctx, &source);
        let meta = demux.metadata().to_vec();
        let src_stream = demux.streams()[0].clone();
        assert_eq!(values(&meta, "comment").len(), 2);

        // (a) the demuxed packets themselves.
        let mut d = open(&ctx, &source);
        let mut pkts = Vec::new();
        while let Ok(pk) = d.next_packet() {
            pkts.push(pk);
        }
        // (b) packets re-encoded with the stream's blobs riding along,
        // which already hold the comments.
        let (enc_stream, enc_pkts) = {
            let mut q = src_stream.params.clone();
            q.pixel_format = Some(PixelFormat::Rgb24);
            q.options.insert("loop_count", "2");
            encoder_packets(&ctx, &q, frames)
        };
        // (c) packets with no metadata at all, stream blobs only.
        let (bare_stream, bare_pkts) = {
            let mut q = src_stream.params.clone();
            q.pixel_format = Some(PixelFormat::Rgb24);
            q.options.insert("embed_metadata", "false");
            encoder_packets(&ctx, &q, frames)
        };
        let mut bare_stream = bare_stream;
        bare_stream.params.blobs = src_stream.params.blobs.clone();
        for (label, st, pk) in [
            ("demuxed", &src_stream, &pkts),
            ("re-encoded", &enc_stream, &enc_pkts),
            ("bare", &bare_stream, &bare_pkts),
        ] {
            let out = mux_with(st, pk, &meta);
            let back = open(&ctx, &out);
            assert_eq!(
                back.metadata(),
                meta.as_slice(),
                "{frames} frame(s), {label}"
            );
            let raw: Vec<&[u8]> = back.streams()[0]
                .params
                .blobs_of(comment_blob_kind())
                .map(|b| b.data.as_slice())
                .collect();
            assert_eq!(
                raw,
                [b"plain ascii".as_slice(), b"\xFF\xFEbinary\x00"],
                "{frames} frame(s), {label}: raw bytes survive"
            );
        }
    }
}

/// A two-frame file built by hand: an ANIMEXTS1.0 Looping block and the
/// same comment twice (once per frame).
fn hand_animation() -> Vec<u8> {
    use oxideav_gif::app_ext::AnimextsLoopControl;
    use oxideav_gif::{Block, GifFile, GifFrameData, Rgb, Version};
    let image = |i: u8| {
        Block::Image(GifFrameData {
            left: 0,
            top: 0,
            width: 2,
            height: 1,
            local_palette: None,
            palette_sorted: false,
            interlaced: false,
            indices: vec![i, 1 - i],
            graphic_control: None,
        })
    };
    let file = GifFile {
        version: Version::Gif89a,
        screen_width: 2,
        screen_height: 1,
        color_resolution: 1,
        global_palette_sorted: false,
        background_index: 0,
        pixel_aspect_ratio: 0,
        global_palette: Some(vec![Rgb { r: 0, g: 0, b: 0 }, Rgb { r: 255, g: 9, b: 9 }]),
        blocks: vec![
            Block::Application(
                AnimextsLoopControl {
                    loop_count: Some(9),
                }
                .to_application(),
            ),
            Block::Comment(b"again".to_vec()),
            image(0),
            Block::Comment(b"again".to_vec()),
            image(1),
        ],
    };
    oxideav_gif::encode_file(&file).unwrap()
}

/// Demuxed packets muxed back under `demux.metadata()`: a comment the
/// file repeats keeps both copies, and an ANIMEXTS1.0 block that
/// already says the requested loop count is not replaced.
#[test]
fn remux_keeps_repeated_comments_and_a_matching_loop_block() {
    let ctx = ctx();
    let source = hand_animation();
    let mut demux = open(&ctx, &source);
    let meta = demux.metadata().to_vec();
    assert_eq!(
        meta,
        pairs(&[
            // 9 repeats in the file = 10 plays.
            ("loop_count", "10"),
            ("background_color", "#000000ff"),
            ("comment", "again"),
            ("comment", "again")
        ])
    );
    let stream = demux.streams()[0].clone();
    let mut pkts = Vec::new();
    while let Ok(p) = demux.next_packet() {
        pkts.push(p);
    }
    assert_eq!(pkts.len(), 2);
    let out = mux_with(&stream, &pkts, &meta);
    assert_eq!(open(&ctx, &out).metadata(), meta.as_slice());
    let file = parse(&out).unwrap();
    assert!(
        file.application_extensions()
            .any(|a| oxideav_gif::app_ext::AnimextsLoopControl::from_application(a).is_some()),
        "producer's identifier kept"
    );
    assert_eq!(file.comments().count(), 2);
}

/// Fuzz finding (`demux`, r483): an animation without a Looping block
/// came back from demux → mux as "loop forever" — the encoder-schema
/// default applied to the demuxer's own packets. It now stays without.
#[test]
fn remux_of_an_animation_without_a_looping_block_adds_none() {
    let ctx = ctx();
    let mut file = parse(&hand_animation()).unwrap();
    file.blocks.remove(0); // the ANIMEXTS1.0 block
    let source = oxideav_gif::encode_file(&file).unwrap();
    let mut demux = open(&ctx, &source);
    let meta = demux.metadata().to_vec();
    assert!(values(&meta, "loop_count").is_empty());
    let stream = demux.streams()[0].clone();
    let mut pkts = Vec::new();
    while let Ok(p) = demux.next_packet() {
        pkts.push(p);
    }
    for m in [Vec::new(), meta.clone()] {
        let out = mux_with(&stream, &pkts, &m);
        assert_eq!(parse(&out).unwrap().loop_count(), None);
        assert_eq!(open(&ctx, &out).metadata(), meta.as_slice());
    }
    // The option still decides when it is set.
    let mut stream = stream;
    stream.params.options.insert("loop_count", "0");
    let out = mux_with(&stream, &pkts, &[]);
    assert_eq!(parse(&out).unwrap().loop_count(), Some(0));
}

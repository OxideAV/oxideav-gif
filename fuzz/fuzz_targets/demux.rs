#![no_main]

//! Framework-path fuzz harness: the bytes are a file handed to the GIF
//! container demuxer, every packet it cuts goes through the registered
//! `gif` decoder (whole-stream or per-frame animation mode, as the
//! stream's `extradata` says), and the packets are muxed back.
//!
//! Round 477 additions: the stream's metadata blobs (ICC / Exif / XMP
//! Application Extensions, `gif-comment` per Comment Extension) are
//! read off the demuxer and must agree with the Layer 1 parse; every
//! decoded still carries a well-formed palette-alpha record (one byte
//! per entry at most, `0` only where the Layer 1 palette is
//! transparent); the first decoded frame is re-encoded through the
//! registry encoder with the stream's blobs, and that packet must
//! parse and demux with the same blobs; the packets after the first
//! (which lack the file's leading extensions) are muxed under the
//! stream's blobs so the muxer's insertion path runs.
//!
//! Round 483: the packets are muxed back under
//! `set_metadata(demux.metadata())` and must read back with the same
//! pairs (and one more comment when one is added).
//!
//! Layers: the same packets go through a decoder opened with the
//! `layers` option; every frame it emits carries a well-formed
//! `image-layer` record whose size is the size of its plane and whose
//! rectangle lies on the stream's canvas, the frame count is the
//! composited decoder's, and the layers sent back through the encoder
//! and the muxer give a file whose images sit where the records say.
//!
//! Contract: every call returns to its caller. A `panic!`, slice OOB,
//! integer overflow in debug, or OOM abort is a finding. `Err` on any
//! input is fine. The demuxer must never allocate the canvas eagerly,
//! so a hostile Logical Screen is cheap to open; the decoder is held to
//! a small pixel budget through `DecoderLimits` so a legal-but-huge
//! screen is refused instead of allocated.

use std::io::{Cursor, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

use libfuzzer_sys::fuzz_target;
use oxideav_core::{DecoderLimits, Error, Frame as CoreFrame, PixelFormat, RuntimeContext};
use oxideav_gif::container;

const MAX_PIXELS: u64 = 1 << 20; // 1 Mpx canvas budget per frame

/// A muxer sink the harness can read back after the muxer is done.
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

fuzz_target!(|data: &[u8]| {
    let mut ctx = RuntimeContext::new();
    oxideav_gif::register(&mut ctx);

    let reader: Box<dyn oxideav_core::ReadSeek> = Box::new(Cursor::new(data.to_vec()));
    let Ok(mut demux) = container::open_demuxer(reader, &ctx.codecs) else {
        return;
    };
    let stream = demux.streams()[0].clone();
    let _ = demux.metadata();
    let _ = demux.duration_micros();

    // Blobs: what the demuxer declares equals the Layer 1 view of the
    // same file whenever the strict parser accepts it.
    let blobs = stream.params.blobs.clone();
    if let Ok(file) = oxideav_gif::parse(data) {
        assert_eq!(oxideav_gif::metadata_blobs(&file), blobs);
    }
    for b in &blobs {
        assert!(
            b.kind == oxideav_core::BlobKind::ICC
                || b.kind == oxideav_core::BlobKind::EXIF
                || b.kind == oxideav_core::BlobKind::XMP
                || b.kind == oxideav_gif::COMMENT_BLOB_KIND
        );
    }

    let mut params = stream.params.clone();
    let mut limits = DecoderLimits::default();
    limits.max_pixels_per_frame = MAX_PIXELS;
    limits.max_alloc_bytes_per_frame = MAX_PIXELS * 4;
    params.limits = limits;
    let Ok(mut dec) = ctx.codecs.first_decoder(&params) else {
        return;
    };

    let still = !container::is_animation_stream(&stream.params);
    let mut packets = Vec::new();
    let mut first_frame = None;
    let mut composited = 0usize;
    let mut all_decoded = true;
    while let Ok(pkt) = demux.next_packet() {
        all_decoded &= dec.send_packet(&pkt).is_ok();
        loop {
            match dec.receive_frame() {
                Ok(CoreFrame::Video(v)) => {
                    composited += 1;
                    if still {
                        // The palette-alpha record is well formed and
                        // matches the Layer 1 palette.
                        if let Some(a) = v.palette_alpha() {
                            let pal = v.palette().expect("record implies a palette");
                            assert!(a.len() <= pal.len() / 3);
                            assert!(a.iter().any(|&x| x != 255), "record only when needed");
                        }
                        if let Ok(img) = oxideav_gif::decode_with(
                            &pkt.data,
                            &oxideav_gif::DecodeOptions::default(),
                        ) {
                            if let Some(pal) = &img.palette {
                                for (i, e) in pal.entries.iter().enumerate() {
                                    assert_eq!(v.palette_rgba(i as u8), Some(*e));
                                }
                            }
                        }
                    }
                    if first_frame.is_none() {
                        first_frame = Some(v);
                    }
                }
                Ok(_) => {}
                Err(Error::NeedMore) | Err(Error::Eof) => break,
                Err(_) => break,
            }
        }
        packets.push(pkt);
    }
    let _ = dec.flush();
    while dec.receive_frame().is_ok() {}

    // Layers: the same packets, nothing composited.
    let mut lparams = params.clone();
    lparams.options.insert("layers", "true");
    let mut ldec = ctx
        .codecs
        .first_decoder(&lparams)
        .expect("the layers option is accepted");
    let (cw, ch) = (
        stream.params.width.unwrap_or(0),
        stream.params.height.unwrap_or(0),
    );
    let bpp = match stream.params.pixel_format {
        Some(PixelFormat::Pal8) => 1,
        _ => 4,
    };
    let mut layers = Vec::new();
    let mut all_layered = true;
    for pkt in &packets {
        all_layered &= ldec.send_packet(pkt).is_ok();
        while let Ok(CoreFrame::Video(v)) = ldec.receive_frame() {
            let record = oxideav_gif::LayerRecord::from_frame(&v)
                .expect("the decoder's record parses")
                .expect("every layer carries a record");
            assert_eq!((record.canvas_width, record.canvas_height), (0, 0));
            assert_eq!(
                v.planes[0].data.len() as u64,
                u64::from(record.width) * u64::from(record.height) * bpp
            );
            assert!(record.x >= 0 && record.y >= 0);
            if cw > 0 && ch > 0 {
                assert!(record.visible_rect(cw, ch).is_some(), "on the canvas");
            }
            layers.push(v);
        }
    }
    if all_decoded && all_layered {
        assert_eq!(layers.len(), composited, "one layer per composited frame");
    }
    // The layers back through the encoder and the muxer: the images of
    // the written file sit where the records say.
    if !layers.is_empty() && cw > 0 && ch > 0 {
        let mut eparams = stream.params.clone();
        eparams.options = Default::default();
        if let Ok(mut enc) = ctx.codecs.first_encoder(&eparams) {
            let mut out = Vec::new();
            let mut ok = true;
            for v in &layers {
                ok &= enc.send_frame(&CoreFrame::Video(v.clone())).is_ok();
                if let Ok(p) = enc.receive_packet() {
                    out.push(p);
                }
            }
            if ok && out.len() == layers.len() {
                let mut ostream = stream.clone();
                ostream.params = enc.output_params().clone();
                let buf = SharedBuf::default();
                let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(buf.clone());
                let mut mux = container::open_muxer(sink, std::slice::from_ref(&ostream))
                    .expect("the encoder's stream muxes");
                mux.write_header().expect("header");
                for p in &out {
                    mux.write_packet(p).expect("an encoder packet is accepted");
                }
                mux.write_trailer().expect("layer packets merge");
                let file = oxideav_gif::parse(&buf.bytes()).expect("the written file parses");
                assert_eq!(file.frames().count(), layers.len());
                // Full-canvas frames without a disposal method are plain
                // pictures to the muxer, which may store them as deltas;
                // anything else is written where its record says.
                let placed = layers.iter().any(|v| {
                    let r = oxideav_gif::LayerRecord::from_frame(v).unwrap().unwrap();
                    (r.x, r.y, r.width, r.height) != (0, 0, cw, ch)
                        || r.dispose != oxideav_gif::DisposalMethod::None
                });
                for (f, v) in file.frames().zip(&layers).filter(|_| placed) {
                    let r = oxideav_gif::LayerRecord::from_frame(v).unwrap().unwrap();
                    let (l, t, w, h) = r.visible_rect(cw, ch).expect("on the canvas");
                    assert_eq!(
                        (u32::from(f.left), u32::from(f.top), u32::from(f.width), u32::from(f.height)),
                        (l, t, w, h)
                    );
                    let disposal = f.graphic_control.map(|g| g.disposal).unwrap_or_default();
                    assert_eq!(disposal, r.dispose);
                }
            }
        }
    }

    // Re-encode the first decoded frame with the stream's blobs: a
    // packet the encoder accepts must parse and demux with those blobs.
    if let Some(v) = first_frame {
        let mut eparams = stream.params.clone();
        eparams.pixel_format = Some(if still {
            stream.params.pixel_format.unwrap_or(PixelFormat::Rgba)
        } else {
            PixelFormat::Rgba
        });
        if let Ok(mut enc) = ctx.codecs.first_encoder(&eparams) {
            if enc.send_frame(&CoreFrame::Video(v)).is_ok() {
                let pkt = enc.receive_packet().expect("packet after Ok send_frame");
                let file = oxideav_gif::parse(&pkt.data).expect("re-encoded packet parses");
                let reader: Box<dyn oxideav_core::ReadSeek> =
                    Box::new(Cursor::new(pkt.data.clone()));
                let d = container::open_demuxer(reader, &ctx.codecs)
                    .expect("re-encoded packet demuxes");
                let back = &d.streams()[0].params.blobs;
                let (meta, comments) = oxideav_gif::blobs_to_gif(&blobs);
                assert_eq!(file.icc_profile().map(<[u8]>::to_vec), meta.icc);
                assert_eq!(file.xmp_packet().map(<[u8]>::to_vec), meta.xmp);
                assert_eq!(file.comments().count(), comments.len());
                assert_eq!(
                    back.iter()
                        .filter(|b| b.kind == oxideav_core::BlobKind::ICC)
                        .count(),
                    usize::from(meta.icc.is_some())
                );
            }
        }
    }

    // Mux the packets back (the merged file must at least parse), then
    // the tail packets alone (no leading extensions → the stream's
    // blobs are inserted).
    let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(Cursor::new(Vec::new()));
    if let Ok(mut mux) = container::open_muxer(sink, std::slice::from_ref(&stream)) {
        let _ = mux.write_header();
        for p in &packets {
            let _ = mux.write_packet(p);
        }
        let _ = mux.write_trailer();
    }
    // Round 483: container string metadata both ways. The demuxed
    // packets muxed back under `set_metadata(demux.metadata())` read
    // back with the same pairs; one fresh comment adds exactly one.
    let text = demux.metadata().to_vec();
    let fresh = "fuzz-added comment".to_string();
    for extra in [false, true] {
        let mut pairs = text.clone();
        if extra {
            pairs.push(("comment".into(), fresh.clone()));
        }
        let buf = SharedBuf::default();
        let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(buf.clone());
        let Ok(mut mux) = container::open_muxer(sink, std::slice::from_ref(&stream)) else {
            break;
        };
        mux.set_metadata(&pairs)
            .expect("the demuxer's own pairs are accepted");
        let _ = mux.write_header();
        let mut ok = true;
        for p in &packets {
            ok &= mux.write_packet(p).is_ok();
        }
        if !ok || mux.write_trailer().is_err() {
            break;
        }
        let out = buf.bytes();
        let reader: Box<dyn oxideav_core::ReadSeek> = Box::new(Cursor::new(out));
        let back =
            container::open_demuxer(reader, &ctx.codecs).expect("a file the muxer wrote demuxes");
        let got = back.metadata();
        let count = |m: &[(String, String)], v: Option<&str>| {
            m.iter()
                .filter(|(k, x)| k == "comment" && v.is_none_or(|v| x == v))
                .count()
        };
        let lc = |m: &[(String, String)]| {
            m.iter()
                .find(|(k, _)| k == "loop_count")
                .map(|(_, v)| v.clone())
        };
        assert_eq!(lc(got), lc(&text), "loop_count survives");
        let added = usize::from(extra && count(&text, Some(&fresh)) == 0);
        assert_eq!(count(got, None), count(&text, None) + added, "comments");
        if !extra {
            assert_eq!(got, text.as_slice(), "identity remux");
        }
    }

    if packets.len() > 1 {
        let sink: Box<dyn oxideav_core::WriteSeek> = Box::new(Cursor::new(Vec::new()));
        if let Ok(mut mux) = container::open_muxer(sink, std::slice::from_ref(&stream)) {
            let _ = mux.write_header();
            for p in &packets[1..] {
                let _ = mux.write_packet(p);
            }
            let _ = mux.write_trailer();
        }
    }
});

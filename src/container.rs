//! GIF container: demuxer + muxer behind [`crate::register_containers`].
//!
//! GIF is its own container — the §B grammar `<GIF Data Stream>` *is*
//! the file — so the demuxer's job is to publish the stream layout the
//! registered `gif` decoder will emit and to cut an animation into one
//! packet per frame. Every packet this module produces or accepts is a
//! complete, standalone `<GIF Data Stream>` (Header → Logical Screen
//! Descriptor → blocks → Trailer), so Layer 1 [`crate::decode`] reads any
//! packet on its own and the `gif` encoder's output (one single-image
//! stream per frame) muxes without translation.
//!
//! # Stream layout
//!
//! One video stream, `codec_id = "gif"`, `width` / `height` = the §18
//! Logical Screen, time base [`TIME_BASE`] = 1/100 s (GIF's own
//! §23.c.vii Delay Time tick).
//!
//! * **Still** (exactly one graphic-rendering block, a §20 image): one
//!   packet holding the whole file; `pixel_format` is the native layout
//!   [`crate::decode`] returns for the file (`Pal8`, or `Rgba` when the
//!   256-entry table leaves no transparent slot — see [`crate::GifImage`])
//!   and, for `Pal8`, the palette rides `extradata` (RGB triplets, the
//!   same bytes the decoded frame's palette side-channel carries).
//! * **Animation** (two or more graphic-rendering blocks, or a §25 Plain
//!   Text block): one packet per block in file order, `pixel_format =
//!   Rgba` (the composited canvas, as [`crate::decode_all`] returns),
//!   `pts` cumulative from `0` and `duration` = the block's §23.c.vii
//!   Delay Time (`None` without a Graphic Control Extension). Packet
//!   `i` is the file's Header + Logical Screen Descriptor + Global Color
//!   Table followed by every block from the end of block `i − 1` up to
//!   and including graphic block `i` (so a §23 GCE, §24 Comment or §26
//!   Application Extension travels with the graphic block it precedes;
//!   trailing blocks ride the last packet) and a §27 Trailer. Every
//!   byte of the file lands in exactly one packet.
//!
//! [`Demuxer::metadata`] carries `("loop_count", plays)` from the
//! NETSCAPE2.0 / ANIMEXTS1.0 *Looping* sub-block, `("background_color",
//! "#rrggbbff")` — the Global Color Table entry at the §18.c.vii
//! Background Color Index, when the file has a table and the index is
//! inside it — and one `("comment", text)` per §24 Comment Extension
//! (lossy UTF-8). [`Muxer::set_metadata`] takes the same three keys back
//! ([`METADATA_KEYS`]): each `comment` pair becomes one Comment
//! Extension ahead of the first image (§24.e.ii; a comment some packet
//! or `gif-comment` blob already carries with the same text is written
//! once, the blob lending its raw bytes), `loop_count` replaces the
//! Looping block and `background_color` selects the Background Color
//! Index (see [`Muxer::set_metadata`] on the muxer for what GIF cannot
//! state).
//!
//! `loop_count` counts **plays**, `0` = forever — the unit the image
//! gateway (`oxideav-image`, *Layers* in its `ENGINEERING.md`) and the
//! other animated formats use. The *Looping* field itself counts the
//! repeats after the first pass, so the two differ by one
//! ([`repeats_to_plays`] / [`plays_to_repeats`]):
//!
//! | file | `loop_count` metadata |
//! |---|---|
//! | no Looping block (plays once) | key absent on read; `1` (or `-1`) writes no block |
//! | field `0` (forever) | `0` |
//! | field `n` (`n` repeats) | `n + 1` |
//!
//! The `loop_count` *option* of the `gif` encoder's schema, which the
//! muxer reads from its stream parameters, is unchanged and stays in
//! the file's unit (`0` forever, `n` repeats, `-1` no block). GIF has
//! no field for any other key —
//! `title`, `artist`, `copyright`, … are dropped, never folded into a
//! comment, and [`Muxer::carries_metadata_key`] answers `false`.
//!
//! # Metadata blobs (core 0.1.40)
//!
//! The stream's `CodecParameters::blobs` carry the file's metadata as
//! framework blobs — [`crate::registry::metadata_blobs`]: `icc` from
//! the `ICCRGBG1012` Application Extension, `exif` from `Exif` (TIFF
//! structure, a leading `Exif\0\0` stripped), `xmp` from `XMP DataXMP`,
//! and one `gif-comment` per §24 Comment Extension (raw bytes). GIF
//! metadata is file-level, so it is stream-level here; decoded frames
//! carry no blob record. The muxer writes them back: a packet from the
//! `gif` encoder already holds its extensions (one copy survives the
//! merge — a later packet's ICC / Exif / XMP extension or Comment block
//! that is byte-identical to one an earlier packet wrote is dropped;
//! not for this demuxer's animation packets, which split the file so a
//! repeated block is the file's own), and a
//! stream blob whose extension no packet carries is inserted ahead of
//! the packets' blocks (a single foreign packet is then re-serialised
//! rather than written verbatim).
//!
//! # `extradata`
//!
//! The demuxer tells the decoder which of the two layouts above a
//! stream uses through `CodecParameters::extradata`:
//!
//! ```text
//! byte 0   EXTRADATA_VERSION (1)
//! byte 1   EXTRADATA_STILL (0) | EXTRADATA_ANIMATION (1)
//! 2..      still, Pal8 only: the palette as RGB triplets (3 × N bytes)
//! ```
//!
//! [`is_animation_stream`] / [`extradata_palette`] read it. A decoder
//! built from parameters without this record (any other producer of
//! `gif` packets) keeps the whole-stream behaviour: every packet is a
//! complete file, stills come out native and animations composited.
//!
//! # Muxer
//!
//! [`open_muxer`] takes one `gif` video stream. A single packet is
//! written verbatim (it is already a complete file). Two or more packets
//! are merged into one animated GIF: the first packet's Header / Logical
//! Screen / Global Color Table lead, every packet's blocks follow in
//! order (an image that used its own packet's Global Color Table gets it
//! as a §21 Local Color Table when that table differs from the shared
//! one), each packet's `duration` — rescaled from its `time_base` to
//! centiseconds — becomes its frame's §23.c.vii Delay Time (a packet
//! without a duration keeps the delay its own GCE carries), and a
//! NETSCAPE2.0 *Looping* block is added when none of the packets has
//! one, from the stream's `loop_count` option (the `gif` encoder's
//! schema; `Some(0)` = loop forever by default, `-1` writes none — but
//! for this demuxer's animation packets only when the option is set, so
//! a file without a Looping block remuxes without one). The
//! disposal method of each frame is whatever its packet's GCE says —
//! the `gif` encoder writes none for a plain picture, so full-canvas
//! opaque frames compose back exactly ([`crate::encode_all`]
//! semantics). Encoder packets of plain pictures are rebuilt as
//! inter-frame deltas (the `optimize_animation` option); when any
//! packet is a layer — an image placed on a part of the Logical Screen,
//! or one with a disposal method, as the encoder writes for a frame
//! carrying the `image-layer` record ([`crate::layer`]) — the packets'
//! rectangles, offsets and disposal methods are written as they are.
//!
//! Whole module gated behind the `registry` feature — the container
//! surface is framework-side only.

use std::io::{Read, SeekFrom, Write};

use oxideav_core::{
    CodecId, CodecParameters, CodecResolver, ContainerRegistry, Demuxer, Error as CoreError,
    MAX_PROBE_SCORE, MediaType, Muxer, PROBE_SCORE_EXTENSION, Packet, PixelFormat, ProbeData,
    ProbeScore, ReadSeek, Result as CoreResult, Rounding, StreamInfo, TimeBase, WriteSeek,
    parse_options,
};

use crate::api::first_frame_native;
use crate::app_ext::{AnimextsLoopControl, LoopControl};
use crate::decoder::scan;
use crate::encoder::{EncodeOptions, encode_file_with};
use crate::image::{Block, DisposalMethod, GifFile, GraphicControl};
use crate::options::DecodeOptions;
use crate::registry::{
    application_blobs, blobs_to_gif, comment_blob, is_metadata_application, to_core_pixel_format,
};
use crate::types::Palette;

/// GIF's own clock: the §23.c.vii Delay Time counts hundredths of a
/// second. Every packet and the stream use this time base.
pub const TIME_BASE: TimeBase = TimeBase::new(1, 100);

/// `extradata[0]`: layout version of the record this module writes.
pub const EXTRADATA_VERSION: u8 = 1;
/// `extradata[1]` for a still (one packet, native layout).
pub const EXTRADATA_STILL: u8 = 0;
/// `extradata[1]` for an animation (one packet per frame, `Rgba`).
pub const EXTRADATA_ANIMATION: u8 = 1;

/// Container name registered for GIF (demuxer, muxer, probe, extension).
pub const CONTAINER_NAME: &str = "gif";

/// Register the GIF container: demuxer + muxer + `.gif` extension + probe.
pub fn register(reg: &mut ContainerRegistry) {
    reg.register_demuxer(CONTAINER_NAME, open_demuxer);
    reg.register_muxer(CONTAINER_NAME, open_muxer);
    reg.register_extension("gif", CONTAINER_NAME);
    reg.register_probe(CONTAINER_NAME, probe);
}

/// Content probe: the §17 Header (`GIF87a` / `GIF89a`) is unambiguous;
/// the `.gif` extension alone scores [`PROBE_SCORE_EXTENSION`].
pub fn probe(data: &ProbeData) -> ProbeScore {
    if crate::probe(data.buf) {
        return MAX_PROBE_SCORE;
    }
    if data.ext == Some("gif") {
        PROBE_SCORE_EXTENSION
    } else {
        0
    }
}

/// `true` when `params.extradata` carries this module's record and marks
/// the stream as an animation (one single-frame packet per graphic
/// block, to be composited across packets).
pub fn is_animation_stream(params: &CodecParameters) -> bool {
    matches!(
        params.extradata.as_slice(),
        [EXTRADATA_VERSION, EXTRADATA_ANIMATION, ..]
    )
}

/// The palette (RGB triplets) a still `Pal8` stream declares in its
/// `extradata`; `None` when the record is absent, marks an animation,
/// or carries no palette (an `Rgba` still).
pub fn extradata_palette(params: &CodecParameters) -> Option<&[u8]> {
    match params.extradata.as_slice() {
        [EXTRADATA_VERSION, EXTRADATA_STILL, rest @ ..]
            if !rest.is_empty() && rest.len() % 3 == 0 =>
        {
            Some(rest)
        }
        _ => None,
    }
}

fn still_extradata(palette: Option<&Palette>) -> Vec<u8> {
    let mut out = vec![EXTRADATA_VERSION, EXTRADATA_STILL];
    if let Some(p) = palette {
        out.extend(p.entries.iter().flat_map(|e| [e[0], e[1], e[2]]));
    }
    out
}

fn animation_extradata() -> Vec<u8> {
    vec![EXTRADATA_VERSION, EXTRADATA_ANIMATION]
}

// ---- Demuxer ------------------------------------------------------------

/// Open a GIF file as a one-stream container (see the module docs for
/// the still / animation packetisation).
pub fn open_demuxer(
    mut input: Box<dyn ReadSeek>,
    _codecs: &dyn CodecResolver,
) -> CoreResult<Box<dyn Demuxer>> {
    input.seek(SeekFrom::Start(0))?;
    let mut buf = Vec::new();
    input.read_to_end(&mut buf)?;
    drop(input);

    if !crate::probe(&buf) {
        return Err(CoreError::invalid(
            "GIF: bad magic (expected GIF87a or GIF89a header)",
        ));
    }
    // The header walk (no LZW raster is expanded): Logical Screen,
    // Global Color Table, first image, every graphic block's extent.
    let s = scan(&buf, &DecodeOptions::default().unlimited(), false)?;
    if s.spans.is_empty() {
        return Err(CoreError::invalid(
            "GIF: stream contains no graphic-rendering block",
        ));
    }
    let file = &s.file;
    let (width, height) = (u32::from(file.screen_width), u32::from(file.screen_height));

    let mut params = CodecParameters::video(CodecId::new(crate::CODEC_ID_STR));
    params.width = Some(width);
    params.height = Some(height);

    let still = s.image_count == 1 && s.spans.len() == 1;
    let mut packets = Vec::with_capacity(s.spans.len());
    if still {
        // What `decode` returns for this file: `Pal8` + palette, or `Rgba`.
        let (fmt, palette) = first_frame_native(file)?;
        params.pixel_format = Some(to_core_pixel_format(fmt));
        params.extradata = still_extradata(palette.as_ref());
        let mut pkt = Packet::new(0, TIME_BASE, buf);
        pkt.pts = Some(0);
        pkt.dts = Some(0);
        pkt.duration = s.spans[0].delay_centis.map(i64::from);
        pkt.flags.keyframe = true;
        packets.push(pkt);
    } else {
        // `decode_all` parses the whole stream strictly; hold the
        // demuxer to the same standard instead of silently cutting a
        // truncated animation short.
        if let Some(e) = s.walk_error {
            return Err(e.into());
        }
        params.pixel_format = Some(PixelFormat::Rgba);
        params.extradata = animation_extradata();
        let prefix = &buf[..s.prefix_len];
        let mut pts: i64 = 0;
        for (i, span) in s.spans.iter().enumerate() {
            let body = &buf[span.start..span.end];
            let mut data = Vec::with_capacity(prefix.len() + body.len() + 1);
            data.extend_from_slice(prefix);
            data.extend_from_slice(body);
            data.push(0x3B); // §27 Trailer
            let mut pkt = Packet::new(0, TIME_BASE, data);
            pkt.pts = Some(pts);
            pkt.dts = Some(pts);
            pkt.duration = span.delay_centis.map(i64::from);
            // Later frames compose over the previous canvas (§23
            // disposal), so only the first is a random-access point.
            pkt.flags.keyframe = i == 0;
            pts += i64::from(span.delay_centis.unwrap_or(0));
            packets.push(pkt);
        }
    }

    let total: i64 = packets.iter().filter_map(|p| p.duration).sum();
    let mut stream = StreamInfo {
        index: 0,
        time_base: TIME_BASE,
        duration: if still { None } else { Some(total) },
        start_time: Some(0),
        params,
    };

    let mut metadata: Vec<(String, String)> = Vec::new();
    if let Some(n) = file.loop_count() {
        metadata.push((LOOP_COUNT_KEY.into(), repeats_to_plays(n).to_string()));
    }
    // §18.c.vii: the Background Color Index names a Global Color Table
    // entry; without a table (or with an index past it) the file
    // states no background colour.
    if let Some(c) = file.background_color() {
        metadata.push((
            BACKGROUND_COLOR_KEY.into(),
            format!("#{:02x}{:02x}{:02x}ff", c.r, c.g, c.b),
        ));
    }
    for c in &s.comments {
        metadata.push(("comment".into(), String::from_utf8_lossy(c).into_owned()));
    }
    // The file's metadata as framework blobs (stream-level: GIF
    // metadata is file-level). `scan` keeps every Application
    // Extension on its partial file and every Comment aside.
    stream.params.blobs = application_blobs(file);
    stream
        .params
        .blobs
        .extend(s.comments.iter().map(|c| comment_blob(c.clone())));

    Ok(Box::new(GifDemuxer {
        stream,
        packets,
        pos: 0,
        metadata,
    }))
}

struct GifDemuxer {
    stream: StreamInfo,
    packets: Vec<Packet>,
    pos: usize,
    metadata: Vec<(String, String)>,
}

impl Demuxer for GifDemuxer {
    fn format_name(&self) -> &str {
        CONTAINER_NAME
    }

    fn streams(&self) -> &[StreamInfo] {
        std::slice::from_ref(&self.stream)
    }

    fn next_packet(&mut self) -> CoreResult<Packet> {
        let Some(pkt) = self.packets.get(self.pos) else {
            return Err(CoreError::Eof);
        };
        self.pos += 1;
        Ok(pkt.clone())
    }

    fn metadata(&self) -> &[(String, String)] {
        &self.metadata
    }

    fn duration_micros(&self) -> Option<i64> {
        self.stream.duration.map(|d| d.saturating_mul(10_000))
    }
}

// ---- Muxer --------------------------------------------------------------

/// Open a GIF muxer for exactly one `gif` video stream (see the module
/// docs for how several packets become one animated file).
pub fn open_muxer(
    output: Box<dyn WriteSeek>,
    streams: &[StreamInfo],
) -> CoreResult<Box<dyn Muxer>> {
    if streams.len() != 1 {
        return Err(CoreError::invalid(
            "GIF muxer: exactly one video stream expected",
        ));
    }
    let s = &streams[0];
    if s.params.media_type != MediaType::Video {
        return Err(CoreError::invalid("GIF muxer: stream must be video"));
    }
    if s.params.codec_id.as_str() != crate::CODEC_ID_STR {
        return Err(CoreError::invalid(format!(
            "GIF muxer: codec_id must be gif (got {})",
            s.params.codec_id
        )));
    }
    // The `gif` encoder's option schema travels on its output params;
    // its `loop_count` decides the NETSCAPE2.0 block of a merged file.
    // The demuxer's own animation packets are the file split up: a
    // file without a Looping block stays without one unless the
    // option asks for it.
    let split_packets = is_animation_stream(&s.params);
    let loop_count = if split_packets && s.params.options.get("loop_count").is_none() {
        None
    } else {
        parse_options::<EncodeOptions>(&s.params.options)
            .map(|o| o.loop_count)
            .unwrap_or(EncodeOptions::default().loop_count)
    };
    // The stream's metadata blobs become the file's extensions when
    // no packet carries them.
    let (meta, blob_comments) = blobs_to_gif(&s.params.blobs);
    let optimize = parse_options::<EncodeOptions>(&s.params.options)
        .map(|o| o.optimize_animation)
        .unwrap_or(true);
    Ok(Box::new(GifMuxer {
        output,
        loop_count,
        optimize,
        blob_app_blocks: crate::api::metadata_blocks(&meta),
        blob_comments,
        text: TextMetadata::default(),
        split_packets,
        packets: Vec::new(),
        header_written: false,
        trailer_written: false,
    }))
}

/// The container string metadata [`Muxer::set_metadata`] stored: the
/// keys GIF has a field for.
#[derive(Default)]
struct TextMetadata {
    /// One §24 Comment Extension per `comment` pair, in order.
    comments: Vec<String>,
    /// The `loop_count` pair, already in the file's unit:
    /// `Some(Some(n))` writes a NETSCAPE2.0 *Looping* block with `n`
    /// repeats, `Some(None)` (one play, or `-1`) writes none, `None`
    /// leaves the packets' block / the `loop_count` option alone.
    loop_count: Option<Option<u16>>,
    /// The `background_color` pair as 8-bit straight RGBA.
    background: Option<[u8; 4]>,
}

/// The container string-metadata key of the animation's play count.
pub const LOOP_COUNT_KEY: &str = "loop_count";

/// The container string-metadata key of the animation's background
/// colour: straight RGBA in hexadecimal, `#rrggbbaa` (the image
/// gateway's `BACKGROUND_COLOR_KEY`).
pub const BACKGROUND_COLOR_KEY: &str = "background_color";

/// The container string-metadata keys the GIF muxer stores
/// ([`Muxer::carries_metadata_key`]).
pub const METADATA_KEYS: &[&str] = &["comment", LOOP_COUNT_KEY, BACKGROUND_COLOR_KEY];

/// The play count a NETSCAPE2.0 *Looping* field stands for: the field
/// counts the repeats after the first pass
/// (`docs/image/gif/netscape2.0-loop-extension.md`), so `n` reads as
/// `n + 1` plays; `0` stays `0` (forever).
pub fn repeats_to_plays(repeats: u16) -> u32 {
    match repeats {
        0 => 0,
        n => u32::from(n) + 1,
    }
}

/// The NETSCAPE2.0 *Looping* field for a play count, the inverse of
/// [`repeats_to_plays`]: `0` (forever) → `Some(0)`; one play → `None`
/// (no Looping block: a file without one plays once); `n` plays →
/// `Some(n − 1)`, saturating at the 16-bit field (`65 536` plays and
/// more are written as `65 535` repeats).
pub fn plays_to_repeats(plays: u64) -> Option<u16> {
    match plays {
        0 => Some(0),
        1 => None,
        n => Some(u16::try_from(n - 1).unwrap_or(u16::MAX)),
    }
}

/// Parse a `loop_count` metadata value — the number of plays, as
/// [`Demuxer::metadata`] reports it (`0` = forever) — into the file's
/// unit ([`plays_to_repeats`]); `-1` also means "write no Looping
/// block".
fn parse_loop_count_value(v: &str) -> CoreResult<Option<u16>> {
    let v = v.trim();
    if v == "-1" {
        return Ok(None);
    }
    v.parse::<u64>().map(plays_to_repeats).map_err(|_| {
        CoreError::invalid(format!(
            "GIF muxer: loop_count metadata must be a number of plays (0 = forever) or -1 \
             (got {v:?})"
        ))
    })
}

/// Parse a `background_color` metadata value: `#rrggbb`, `#rrggbbaa`
/// or `#rrrrggggbbbbaaaa` (the `#` optional, either case) as 8-bit
/// straight RGBA (a 16-bit channel keeps its high byte).
fn parse_background_value(v: &str) -> CoreResult<[u8; 4]> {
    let hex = v.trim();
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    let bad = || {
        CoreError::invalid(format!(
            "GIF muxer: background_color metadata must be #rrggbb, #rrggbbaa or \
             #rrrrggggbbbbaaaa (got {v:?})"
        ))
    };
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let digits = match hex.len() {
        6 | 8 => 2,
        16 => 4,
        _ => return Err(bad()),
    };
    let mut out = [u8::MAX; 4];
    for (i, o) in out.iter_mut().enumerate().take(hex.len() / digits) {
        // The first two digits of a channel are its high byte.
        *o = u8::from_str_radix(&hex[i * digits..i * digits + 2], 16).map_err(|_| bad())?;
    }
    Ok(out)
}

/// Make `file` state the background colour `rgba` (§18.c.vii
/// Background Color Index into the Global Color Table). Returns `true`
/// when `file` changed.
///
/// GIF stores an opaque table colour, so the nearest it can state is
/// written: the entry that already holds the colour; else a new entry
/// appended to a table with room (fewer than 256 entries); else the
/// closest entry of the full table. A transparent colour (alpha below
/// [`crate::quantize::ALPHA_OPAQUE_THRESHOLD`]) and a file without a
/// Global Color Table have no representation — the file is left as it
/// is.
fn set_background(file: &mut GifFile, rgba: [u8; 4]) -> bool {
    if rgba[3] < crate::quantize::ALPHA_OPAQUE_THRESHOLD {
        return false;
    }
    let Some(table) = file.global_palette.as_mut() else {
        return false;
    };
    let want = crate::image::Rgb {
        r: rgba[0],
        g: rgba[1],
        b: rgba[2],
    };
    if table.get(usize::from(file.background_index)) == Some(&want) {
        return false;
    }
    let index = match table.iter().position(|c| *c == want) {
        Some(i) => i,
        None if table.len() < 256 => {
            table.push(want);
            table.len() - 1
        }
        None => {
            let distance = |c: &crate::image::Rgb| {
                let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
                d(c.r, want.r) + d(c.g, want.g) + d(c.b, want.b)
            };
            table
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| distance(c))
                .map_or(0, |(i, _)| i)
        }
    };
    let index = index as u8;
    let changed = file.background_index != index;
    file.background_index = index;
    changed
}

struct GifMuxer {
    output: Box<dyn WriteSeek>,
    /// The `loop_count` option of the stream's encoder schema.
    loop_count: Option<u16>,
    /// The `optimize_animation` option of the stream's encoder schema:
    /// rebuild merged encoder packets as inter-frame deltas.
    optimize: bool,
    /// The stream's ICC / Exif / XMP blobs as Application Extensions.
    blob_app_blocks: Vec<Block>,
    /// The stream's `gif-comment` blobs as §24 Comment blocks.
    blob_comments: Vec<Block>,
    /// What [`Muxer::set_metadata`] stored.
    text: TextMetadata,
    /// The stream is the demuxer's animation packetisation (every
    /// block of the file in exactly one packet): blocks the packets
    /// repeat are the file's own, not per-packet copies to merge.
    split_packets: bool,
    packets: Vec<Packet>,
    header_written: bool,
    trailer_written: bool,
}

impl GifMuxer {
    /// The stream-level blocks to insert when no packet carries them:
    /// the metadata Application Extensions, then one Comment per
    /// `comment` pair (a `gif-comment` blob whose lossy-UTF-8 text is
    /// that pair's value lends its raw bytes, so a non-UTF-8 comment
    /// survives a remux that hands both channels over), then the
    /// `gif-comment` blobs no pair claimed.
    fn stream_blocks(&self) -> Vec<Block> {
        let mut out = self.blob_app_blocks.clone();
        let mut used = vec![false; self.blob_comments.len()];
        for text in &self.text.comments {
            let claimed = self.blob_comments.iter().enumerate().find(|(i, b)| {
                !used[*i] && matches!(b, Block::Comment(c) if comment_text_eq(c, text))
            });
            match claimed {
                Some((i, b)) => {
                    used[i] = true;
                    out.push(b.clone());
                }
                None => out.push(Block::Comment(text.as_bytes().to_vec())),
            }
        }
        out.extend(
            self.blob_comments
                .iter()
                .zip(&used)
                .filter(|(_, u)| !**u)
                .map(|(b, _)| b.clone()),
        );
        out
    }
}

/// `true` when the raw comment bytes `raw` read back as `text` — the
/// lossy-UTF-8 string [`Demuxer::metadata`] reports for them.
fn comment_text_eq(raw: &[u8], text: &str) -> bool {
    String::from_utf8_lossy(raw) == text
}

impl Muxer for GifMuxer {
    fn format_name(&self) -> &str {
        CONTAINER_NAME
    }

    fn write_header(&mut self) -> CoreResult<()> {
        self.header_written = true;
        Ok(())
    }

    fn write_packet(&mut self, packet: &Packet) -> CoreResult<()> {
        if !self.header_written {
            return Err(CoreError::other("GIF muxer: write_header not called"));
        }
        if !crate::probe(&packet.data) {
            return Err(CoreError::invalid(
                "GIF muxer: packet is not a GIF data stream (bad header)",
            ));
        }
        self.packets.push(packet.clone());
        Ok(())
    }

    fn write_trailer(&mut self) -> CoreResult<()> {
        if self.trailer_written {
            return Ok(());
        }
        let stream_blocks = self.stream_blocks();
        match self.packets.len() {
            0 => return Err(CoreError::invalid("GIF muxer: no packets written")),
            // One packet is already a complete file — written verbatim
            // unless a stream blob / metadata pair has to change it.
            1 => {
                let opts = DecodeOptions::default().unlimited();
                let mut file = crate::parse_with(&self.packets[0].data, &opts).map_err(|e| {
                    CoreError::invalid(format!("GIF muxer: packet 0 does not parse: {e}"))
                })?;
                let mut changed = false;
                if let Some(want) = self.text.loop_count {
                    changed |= set_loop_block(&mut file.blocks, want);
                }
                if let Some(rgba) = self.text.background {
                    changed |= set_background(&mut file, rgba);
                }
                let missing = missing_stream_blocks(&stream_blocks, &file.blocks);
                if !missing.is_empty() {
                    file.blocks.splice(0..0, missing);
                    changed = true;
                }
                if changed {
                    file.upgrade_version_if_needed();
                    let bytes = encode_file_with(&file, &EncodeOptions::default())?;
                    self.output.write_all(&bytes)?;
                } else {
                    self.output.write_all(&self.packets[0].data)?;
                }
            }
            _ => {
                let merged = merge_packets(
                    &self.packets,
                    self.loop_count,
                    self.text.loop_count,
                    self.text.background,
                    &stream_blocks,
                    !self.split_packets,
                    self.optimize && !self.split_packets,
                )?;
                self.output.write_all(&merged)?;
            }
        }
        self.output.flush()?;
        self.trailer_written = true;
        Ok(())
    }

    /// Stores the three keys GIF has a field for ([`METADATA_KEYS`]):
    ///
    /// * `comment` — one §24 Comment Extension per pair, in order, ahead
    ///   of the first image (§24.e.ii). The value's UTF-8 bytes are the
    ///   Comment Data (§24.e.i recommends 7-bit ASCII; other text is
    ///   written as UTF-8, never transcoded). An empty value writes
    ///   nothing. A comment a packet or a `gif-comment` blob already
    ///   carries (same text) is written once.
    /// * `loop_count` — the number of plays, as the demuxer reports it
    ///   (`0` = loop forever). The NETSCAPE2.0 *Looping* field counts
    ///   repeats, so `n` plays are written as `n − 1`
    ///   ([`plays_to_repeats`]): one play (or `-1`) writes no Looping
    ///   block, more than 65 536 plays saturate at the 16-bit field. It
    ///   replaces the packets' own block and the stream's `loop_count`
    ///   option. A value that is not a number is
    ///   [`CoreError::InvalidData`].
    /// * `background_color` — straight RGBA in hexadecimal (`#rrggbb`,
    ///   `#rrggbbaa` or `#rrrrggggbbbbaaaa`), written as the §18.c.vii
    ///   Background Color Index: the Global Color Table entry holding
    ///   the colour, a new entry when the table has room, else the
    ///   closest entry. A transparent colour and a file without a
    ///   Global Color Table have no such field and leave the file as it
    ///   is. A malformed value is [`CoreError::InvalidData`].
    ///
    /// GIF has no field for any other key (`title`, `artist`,
    /// `copyright`, …): those pairs are dropped without an error and
    /// [`carries_metadata_key`](Muxer::carries_metadata_key) answers
    /// `false` for them — they are not folded into a comment, so a
    /// read-back never invents a `comment` the caller did not set.
    /// Refused with [`CoreError::InvalidData`] after the trailer.
    fn set_metadata(&mut self, metadata: &[(String, String)]) -> CoreResult<()> {
        if self.trailer_written {
            return Err(CoreError::invalid(
                "GIF muxer: set_metadata after write_trailer",
            ));
        }
        let mut text = TextMetadata::default();
        for (k, v) in metadata {
            match k.as_str() {
                "comment" if !v.is_empty() => text.comments.push(v.clone()),
                LOOP_COUNT_KEY => text.loop_count = Some(parse_loop_count_value(v)?),
                BACKGROUND_COLOR_KEY => text.background = Some(parse_background_value(v)?),
                _ => {}
            }
        }
        self.text = text;
        Ok(())
    }

    fn carries_metadata_key(&self, key: &str) -> bool {
        METADATA_KEYS.contains(&key)
    }
}

/// The loop count `blocks` declare, read the way
/// [`GifFile::loop_count`] reads a file: the first NETSCAPE2.0
/// *Looping* sub-block, else the first ANIMEXTS1.0 one.
fn blocks_loop_count(blocks: &[Block]) -> Option<u16> {
    let apps = || {
        blocks.iter().filter_map(|b| match b {
            Block::Application(a) => Some(a),
            _ => None,
        })
    };
    apps()
        .find_map(|a| LoopControl::from_application(a).and_then(|l| l.loop_count))
        .or_else(|| {
            apps().find_map(|a| AnimextsLoopControl::from_application(a).and_then(|l| l.loop_count))
        })
}

/// Make `blocks` declare the loop count `want` (a NETSCAPE2.0
/// *Looping* block with that count ahead of everything, or none).
/// Blocks that already declare it are left alone (a *Buffering* hint
/// or an ANIMEXTS1.0 identifier survives); otherwise every NETSCAPE2.0
/// / ANIMEXTS1.0 block is replaced. Returns `true` when `blocks`
/// changed.
fn set_loop_block(blocks: &mut Vec<Block>, want: Option<u16>) -> bool {
    if blocks_loop_count(blocks) == want {
        return false;
    }
    blocks.retain(|b| !is_loop_block(b));
    if let Some(n) = want {
        let ctl = LoopControl {
            loop_count: Some(n),
            buffer_size: None,
        };
        blocks.insert(0, Block::Application(ctl.to_application()));
    }
    true
}

/// `duration` in `tb` as a §23.c.vii Delay Time (centiseconds, rounded
/// to nearest, saturating at the 16-bit field).
fn duration_to_centis(duration: i64, tb: TimeBase) -> u16 {
    let centis = tb.rescale_rnd(duration, TIME_BASE, Rounding::NearestAway);
    u16::try_from(centis.max(0)).unwrap_or(u16::MAX)
}

fn is_loop_block(block: &Block) -> bool {
    match block {
        Block::Application(a) => {
            LoopControl::from_application(a).is_some()
                || AnimextsLoopControl::from_application(a).is_some()
        }
        _ => false,
    }
}

/// Set the §23.c.vii Delay Time of a graphic-rendering block, creating
/// a Graphic Control Extension when the block has none and the delay is
/// non-zero.
fn set_block_delay(block: &mut Block, delay_centis: u16) {
    let gce = match block {
        Block::Image(f) => &mut f.graphic_control,
        Block::PlainText {
            graphic_control, ..
        } => graphic_control,
        _ => return,
    };
    match gce {
        Some(g) => g.delay_centis = delay_centis,
        None if delay_centis > 0 => {
            *gce = Some(GraphicControl {
                disposal: DisposalMethod::None,
                user_input: false,
                transparent_index: None,
                delay_centis,
            });
        }
        None => {}
    }
}

/// `true` when `block` is a metadata block the merge keeps one copy
/// of: an ICC / Exif / XMP Application Extension or a §24 Comment.
fn is_metadata_block(block: &Block) -> bool {
    match block {
        Block::Application(a) => is_metadata_application(a),
        Block::Comment(_) => true,
        _ => false,
    }
}

/// `true` when `present` already carries `block`'s extension: the same
/// Application Extension identifier + authentication code (one ICC /
/// Exif / XMP extension per file), or a byte-identical Comment.
fn carries(present: &[Block], block: &Block) -> bool {
    present.iter().any(|p| match (p, block) {
        (Block::Application(a), Block::Application(b)) => {
            a.identifier == b.identifier && a.auth_code == b.auth_code
        }
        (Block::Comment(a), Block::Comment(b)) => {
            a == b || String::from_utf8_lossy(a) == String::from_utf8_lossy(b)
        }
        _ => false,
    })
}

/// The stream-level metadata blocks no packet block carries.
fn missing_stream_blocks(stream_blocks: &[Block], present: &[Block]) -> Vec<Block> {
    stream_blocks
        .iter()
        .filter(|b| !carries(present, b))
        .cloned()
        .collect()
}

/// `true` when `file` holds an image that does not cover its Logical
/// Screen at `(0, 0)` or carries a §23.c.iv Disposal Method other than
/// "not specified".
fn is_layered_stream(file: &GifFile) -> bool {
    file.frames().any(|f| {
        (f.left, f.top, f.width, f.height) != (0, 0, file.screen_width, file.screen_height)
            || f.graphic_control
                .is_some_and(|g| g.disposal != DisposalMethod::None)
    })
}

/// Merge N complete GIF data streams (one per packet) into one animated
/// file — see the module docs. `stream_blocks` are the stream-level
/// metadata blocks, inserted ahead when no packet carries them.
fn merge_packets(
    packets: &[Packet],
    loop_count: Option<u16>,
    loop_override: Option<Option<u16>>,
    background: Option<[u8; 4]>,
    stream_blocks: &[Block],
    dedupe_metadata: bool,
    optimize: bool,
) -> CoreResult<Vec<u8>> {
    let opts = DecodeOptions::default().unlimited();
    let mut files = Vec::with_capacity(packets.len());
    for (i, p) in packets.iter().enumerate() {
        let file = crate::parse_with(&p.data, &opts).map_err(|e| {
            CoreError::invalid(format!("GIF muxer: packet {i} does not parse: {e}"))
        })?;
        files.push(file);
    }
    let first = &files[0];
    let (sw, sh) = (first.screen_width, first.screen_height);
    let gct = first.global_palette.clone();

    let mut blocks: Vec<Block> = Vec::new();
    let mut has_loop = false;
    for (i, (file, pkt)) in files.iter().zip(packets).enumerate() {
        if file.screen_width != sw || file.screen_height != sh {
            return Err(CoreError::invalid(format!(
                "GIF muxer: packet {i} is a {}×{} logical screen, packet 0 is {sw}×{sh}",
                file.screen_width, file.screen_height
            )));
        }
        let own_table = file.global_palette != gct;
        let from = blocks.len();
        for block in &file.blocks {
            match block {
                Block::Application(_) if is_loop_block(block) => {
                    // One *Looping* block per file; the first wins.
                    if !has_loop {
                        has_loop = true;
                        blocks.push(block.clone());
                    }
                }
                Block::Image(f) => {
                    let mut f = f.clone();
                    if own_table && f.local_palette.is_none() {
                        // The image drew from its own packet's Global
                        // Color Table; carry that table along as a §21
                        // Local Color Table.
                        f.local_palette = file.global_palette.clone();
                    }
                    blocks.push(Block::Image(f));
                }
                Block::PlainText { .. } if own_table => {
                    return Err(CoreError::unsupported(format!(
                        "GIF muxer: packet {i} holds a Plain Text block but its Global Color \
                         Table differs from packet 0's (§25.a: Plain Text renders from the \
                         Global Color Table)"
                    )));
                }
                // Every encoder packet is a complete file carrying the
                // stream's metadata; one copy per merged file. Only
                // earlier packets' blocks count, so a packet's own
                // repeated Comment survives; the demuxer's packets
                // split the file (every block in exactly one packet),
                // so a block they repeat is the file's own and stays.
                other
                    if dedupe_metadata
                        && is_metadata_block(other)
                        && blocks[..from].iter().any(|b| b == other) =>
                {
                    continue;
                }
                other => blocks.push(other.clone()),
            }
        }
        if let Some(d) = pkt.duration {
            let centis = duration_to_centis(d, pkt.time_base);
            if let Some(last) = blocks[from..]
                .iter_mut()
                .rev()
                .find(|b| b.is_graphic_rendering())
            {
                set_block_delay(last, centis);
            }
        }
    }
    if let Some(want) = loop_override {
        set_loop_block(&mut blocks, want);
    } else if !has_loop && let Some(n) = loop_count {
        let ctl = LoopControl {
            loop_count: Some(n),
            buffer_size: None,
        };
        blocks.insert(0, Block::Application(ctl.to_application()));
    }
    let missing = missing_stream_blocks(stream_blocks, &blocks);
    blocks.splice(0..0, missing);

    let mut merged = GifFile {
        version: first.version,
        screen_width: sw,
        screen_height: sh,
        color_resolution: first.color_resolution,
        global_palette_sorted: first.global_palette_sorted,
        background_index: first.background_index,
        pixel_aspect_ratio: first.pixel_aspect_ratio,
        global_palette: gct,
        blocks,
    };
    merged.upgrade_version_if_needed();
    // A packet whose image is placed on a part of the screen or states
    // a disposal method is a layer the caller laid out (the `gif`
    // encoder writes neither for a plain picture): such a stream is
    // written as it is.
    let layered = files.iter().any(is_layered_stream);
    if optimize && !layered {
        // Encoder packets are full-screen stills; written one after the
        // other they repeat everything that does not move. Rebuild them
        // as inter-frame deltas showing the same screens.
        merged.optimize();
    }
    // After the rebuild, which lays the Global Color Table out anew.
    if let Some(rgba) = background {
        set_background(&mut merged, rgba);
    }
    Ok(encode_file_with(&merged, &EncodeOptions::default())?)
}

# oxideav-gif

[![CI](https://github.com/OxideAV/oxideav-gif/actions/workflows/ci.yml/badge.svg)](https://github.com/OxideAV/oxideav-gif/actions/workflows/ci.yml) [![crates.io](https://img.shields.io/crates/v/oxideav-gif.svg)](https://crates.io/crates/oxideav-gif) [![docs.rs](https://docs.rs/oxideav-gif/badge.svg)](https://docs.rs/oxideav-gif) [![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Pure-Rust decoder and encoder for the GIF87a and GIF89a image formats.

[Engineering notes](ENGINEERING.md) cover GIF block handling, palette selection, encoder quality and fuzz testing.

## Standalone use

The crate follows the OxideAV image-crate contract (`IMAGE_CRATE_API`
in the workspace root): a small root vocabulary that works with
`default-features = false` (no `oxideav-core`) and returns pixels as
plain `Vec<u8>`.

```toml
[dependencies]
oxideav-gif = { version = "0.0.16", default-features = false }
```

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("in.gif")?;
    if oxideav_gif::probe(&bytes) {
        let info = oxideav_gif::info(&bytes)?;   // header only: width, height, format, frames, loop count
        let img = oxideav_gif::decode(&bytes)?;  // GifImage: first frame on the logical screen, Pal8
        let rgba: Vec<u8> = img.to_rgba8();      // tightly packed RGBA, 4 * width bytes per row
        let (w, h) = (img.width(), img.height());

        let opts = oxideav_gif::EncodeOptions::default().with_max_colors(64);
        let out: Vec<u8> = oxideav_gif::encode_rgba8(w, h, &rgba, &opts)?;
        std::fs::write("out.gif", out)?;

        // Animations: every frame as the viewer shows it.
        for frame in oxideav_gif::decode_all(&bytes)? {
            let _ = (frame.image.to_rgba8(), frame.delay, frame.disposal);
        }
    }
    Ok(())
}
```

| Item | What it does |
|---|---|
| `probe(&[u8]) -> bool` | `GIF87a` / `GIF89a` signature sniff; allocation-free. |
| `info(&[u8]) -> Result<ImageInfo>` | Structural walk, no LZW expansion: `width`, `height`, `format`, `frames` (graphic-rendering blocks = `decode_all` length), `has_alpha`, `color`, `has_icc` / `has_exif` / `has_xmp`, plus `version`, `image_count`, `has_global_palette`, `palette_entries`, `interlaced`, `loop_count`, `pixel_aspect_ratio`, `background_index`, `comments`. |
| `decode(&[u8]) -> Result<GifImage>` | The **first §20 image composed onto the §18 Logical Screen** — pixels outside the image rectangle and at the §23.c.viii Transparency Index are transparent, exactly as `compose` renders them. `Pal8` with the frame's colour table (see *Supported layouts*), `Rgba` when no single table can describe the canvas. Only the first raster is LZW-expanded. |
| `decode_with(&[u8], &DecodeOptions)` | Same under explicit limits / `strict` / `lenient`. |
| `decode_rgb8` / `decode_rgba8` | One call to `RgbImage { width, height, data }` / `RgbaImage` (3 / 4 bytes per pixel, row-major). |
| `decode_all(&[u8]) -> Result<Vec<Frame>>` (+ `decode_all_with`) | Every graphic-rendering block (§20 images and §25 Plain Text) as a composited `Rgba` canvas per the §23 disposal-method state machine, with `Frame { image, delay, disposal, user_input }`. |
| `decode_from<R: Read>` | Reads to end, then `decode`. |
| `encode(&GifImage, &EncodeOptions) -> Result<Vec<u8>>` | Single-image GIF. `Pal8` palette written as given; `Rgb24` / `Rgba` quantised (see *Supported layouts*). |
| `encode_rgb8(w, h, &[u8], &opts)` / `encode_rgba8(..)` | The one-call raw paths: quantised to ≤ 256 colours (exact when the picture has no more); alpha < 128 → the one Transparency Index. |
| `encode_to<W: Write>` | `encode` into a writer. |
| `encode_all(&[Frame], &EncodeOptions)` (alias `encode_animation`) | Full-canvas frames (the `decode_all` shape) → animated GIF written as inter-frame deltas (see *Animation assembly*), with delays and the NETSCAPE2.0 loop count. Exact when the animation's colours fit one table or each image's changed pixels fit its own; the frames come back as the same screens for the same times (duplicates merged into delays). `with_optimize_animation(false)` writes one full image per frame, each with the frame's own disposal. |
| `GifImage` | `{ width: u32, height: u32, format: PixelFormat, planes: Vec<Plane>, color: ColorInfo, metadata: Metadata, palette: Option<Palette> }` — `new(..) -> Result` (validates geometry), `packed`, `from_rgb8`, `from_rgba8`, `from_indexed`, `with_color` / `with_metadata` / `with_palette`, `width()`, `height()`, `format()`, `as_bytes() -> Option<&[u8]>`, `into_raw()`, `to_rgb8()`, `to_rgba8()`, `has_alpha()`. |
| `GifPixelFormat` (`PixelFormat`) | `Pal8`, `Rgb24`, `Rgba` — names mirror `oxideav_core::PixelFormat`. |
| `Plane`, `ColorInfo` / `ColorRange`, `Metadata`, `Palette`, `RgbImage`, `RgbaImage`, `Frame`, `ImageInfo` | The contract records (identical fields in every image crate); `Palette.entries` is `Vec<[u8; 4]>` RGBA. |
| `DecodeOptions`, `EncodeOptions` | See *Options*. |
| `GifError` (`Error`) | `InvalidData`, `Unsupported`, `LimitExceeded`, `Io(std::io::Error)`, `UnexpectedEof`, `InvalidInput`. |

The contract is a floor, not a ceiling: the whole GIF Data Stream
model (`GifFile`), the compositor, the playback iterator, the
quantiser and the conformance walk are described under *GIF
specifics* below.

## Framework use

With the default-on `registry` feature, `register(&mut RuntimeContext)`
installs the `gif` codec **and the `gif` container** — demuxer, muxer,
content probe and the `.gif` extension (`register_codecs` /
`register_containers` are the split forms; `oxideav_meta::register_all`
calls the `__oxideav_entry` wrapper), so the framework opens and writes
GIF files through the registry (`oxideav-image` included).
`make_decoder` / `make_encoder` are the factories; the trait-side
`GifDecoder` emits a still GIF (one graphic-rendering block) in its
native layout exactly as `decode` returns it — `Pal8` with the palette
side-channel (RGB) and, when the table has a non-opaque entry, the
**palette-alpha record** (`VideoFrame::palette_alpha`, core 0.1.40:
one byte per entry, `0` at the Transparency Index, `255` elsewhere —
`palette_alpha_record` / `palette_from_frame` are the helpers), `Rgba`
only when the file's 256-entry opaque table leaves no transparent
slot — and an animation as one composited `Rgba` `VideoFrame` per
graphic-rendering block (`decode_all`; disposal across distinct colour
tables has no indexed form). `GifEncoder` writes one single-image GIF
per frame in any of the 21 declared input layouts (`Pal8` / `Rgba` /
`Rgb24` and their reorderings, grey, mono, 16-bit — see *Supported
layouts*; `encode` after normalisation), with `params.options` parsed
into `EncodeOptions` (`lzw_strategy`, `interlace`, `max_colors`,
`dither`, `dither_strength`, `serpentine`, `palette`, `color_metric`,
`palette_refine_iterations`, `optimize_animation`, `loop_count`,
`embed_metadata`, `quality`,
`version`, `background_index`, `pixel_aspect_ratio`, `color_table`); its `output_params` label the
coded layout, `Pal8`. Drained, `receive_frame` /
`receive_packet` return `NeedMore` until `flush`, then `Eof`.

**Palette-alpha rules (registry path):**

| Direction | Rule |
|---|---|
| Decode, still | `Pal8` + palette; the alpha record is attached exactly when the Layer 1 `Palette` has a non-opaque entry — a §23.c.viii Transparency Index in range of the table, or the synthetic `[0, 0, 0, 0]` entry a sub-rectangle image without one gets (see *Supported layouts*). An opaque table attaches no record (the framework reads "no record" as all-opaque). |
| Decode, still with 256 opaque entries and uncovered canvas | `Rgba` (no palette, no record) — the only case a still is not indexed. |
| Decode, animation | `Rgba` composited canvas per frame; no palette, no record. |
| Encode, `Pal8` frame | The palette side-channel is the Global Color Table. With an alpha record: the first entry whose alpha is below `ALPHA_OPAQUE_THRESHOLD` (128) becomes the Transparency Index, pixels at every other such entry are folded onto it, entries at or above the threshold are written opaque (GIF has one transparent index, no partial coverage). Entries the record does not cover, or no record at all: opaque. |
| Encode, `Rgba` frame | Pixels with alpha below the threshold go to the one Transparency Index; an alpha source therefore always comes back as `Pal8` + record. |

The container (`oxideav_gif::container`) declares one video stream,
time base **1/100 s** (the §23.c.vii Delay Time tick):

| File | Stream | Packets |
|---|---|---|
| Still (one §20 image) | `width` / `height` = the Logical Screen; `pixel_format` = what `decode` returns (`Pal8` / `Rgba`); the palette as RGB triplets in `extradata` for `Pal8` | one packet holding the whole file, `pts 0` |
| Animation (two or more graphic-rendering blocks, or a Plain Text block) | `pixel_format = Rgba` (the composited canvas, as `decode_all`), `extradata` marks the stream as an animation (`container::is_animation_stream`) | one packet per graphic-rendering block, each a complete single-frame GIF data stream (the file's header / Logical Screen / Global Color Table + the blocks leading up to and including that frame + a Trailer); `pts` cumulative, `duration` = the frame's Delay Time (`None` without a GCE); only the first is a keyframe |

`Demuxer::metadata()` carries `("loop_count", plays)` from the
NETSCAPE2.0 / ANIMEXTS1.0 *Looping* block, `("background_color",
"#rrggbbff")` from the §18 Background Color Index and one
`("comment", text)` per §24 Comment Extension (see *Layers and
stream-level facts* below for the first two); the stream's `params.blobs` carry the ICC / Exif / XMP
extensions and the comments as framework blobs (see *Metadata and
colour*). The decoder reads the `extradata` record: on an animation
stream it keeps one §23 canvas across packets, so the registry yields
the same frames as `decode_all`; without the record (any other producer
of `gif` packets) every packet is a whole file. The muxer writes one
packet verbatim and merges several into one animated GIF — each
packet's `duration` (rescaled to centiseconds) becomes its frame's Delay
Time, an image that drew from its own packet's Global Color Table gets
it as a Local Color Table when the tables differ, and a NETSCAPE2.0 loop
block comes from the stream's `loop_count` option when no packet carries
one (for the demuxer's own animation packets only when that option is
set, so a file without a Looping block remuxes without one). Encoder
pictures merged into one animation are rebuilt as inter-frame deltas
showing the same screens (encoder option `optimize_animation`, default
`true`; `false` keeps one full image per picture, so that
`demux(mux(frames)) == frames` for opaque frames of ≤ 256 colours
each), and demux → mux → demux of any file reproduces its composited
frames, delays, disposal and loop count.
`From<GifImage> for VideoFrame` (palette, palette-alpha and
colour-signal side-channels), `GifImage::from_video_frame(&VideoFrame,
&CodecParameters)` / `TryFrom<(&VideoFrame, &CodecParameters)>`,
`to_core_pixel_format` and `to_color_signal` / `from_color_signal`
bridge the two worlds. One implementation: the registry path calls the
standalone functions.

**Container string metadata, both ways.** `Muxer::set_metadata` (core
0.1.41) stores exactly the keys `Demuxer::metadata()` reports
(`container::METADATA_KEYS`; `carries_metadata_key` answers the same):

| Key | Written as | Read back as |
|---|---|---|
| `comment` (repeatable) | one §24 Comment Extension per pair, in order, ahead of the first image (§24.e.ii); the value's UTF-8 bytes (§24.e.i recommends 7-bit ASCII; nothing is transcoded); an empty value writes nothing; a comment a packet or `gif-comment` blob already carries with the same text is written once (the blob lends its raw bytes, so a non-UTF-8 comment survives a remux that hands over both channels) | one `("comment", text)` per extension, lossy UTF-8 |
| `loop_count` | the number of **plays** (`0` = forever), written as the NETSCAPE2.0 *Looping* block — whose field counts repeats, so `n` plays are stored as `n − 1`; one play (or `-1`) writes no block; more than 65 536 plays saturate at the 16-bit field. Replaces the packets' own block and the stream's `loop_count` option; a value that is not a number is `InvalidData` | `("loop_count", plays)`: field `0` → `0`, field `n` → `n + 1`, no block → no pair |
| `background_color` | straight RGBA in hexadecimal (`#rrggbb`, `#rrggbbaa`, `#rrrrggggbbbbaaaa`), written as the §18.c.vii Background Color Index: the Global Color Table entry holding the colour, a new entry when the table has fewer than 256, else the closest entry. A transparent colour (alpha below 128) or a file without a Global Color Table has no such field: the file is left as it is. A malformed value is `InvalidData` | `("background_color", "#rrggbbff")` — the Global Color Table entry at the Background Color Index; no pair without a table or with an index past it |
| anything else (`title`, `artist`, `copyright`, …) | dropped without an error — not folded into a comment, so a read-back never invents a `comment` | — |

A later call replaces the earlier set, `&[]` clears it, a call after
the trailer is `InvalidData`. With no carried key set a single packet
is still written verbatim. `demux.metadata()` + the stream blobs muxed
back reproduce the same pairs and blobs (`tests/registry_text_metadata.rs`).

### Layers and stream-level facts

An animated GIF is a stack of layers: each §20 image has its own
rectangle on the §18 Logical Screen and a §23 disposal method. By
default the decoder composites them (above). With the decoder option
**`layers`** it hands them out as they are stored, and the encoder
writes them back from the same record — the `image-layer` frame blob of
the image gateway (`oxideav-image`, `LayerRecord`; restated in
`oxideav_gif::layer`, which does not depend on it).

```rust,ignore
let mut params = demuxer.streams()[0].params.clone();
params.options.insert("layers", "true");          // GifDecoderOptions
let mut decoder = ctx.codecs.first_decoder(&params)?;
// each frame: planes of the layer's own size + the record
let record = oxideav_gif::LayerRecord::from_frame(&frame)?.unwrap();
// record.x, record.y, record.width, record.height, record.dispose, record.blend
```

| | Decoder, `layers = true` | Encoder, frame with the record |
|---|---|---|
| Canvas | the stream's `width × height` (the Logical Screen); the record's canvas words are `0` | the stream's `width × height` becomes the Logical Screen of the packet; non-zero canvas words must repeat it (`InvalidData` otherwise) |
| Offset, size | §20 Left / Top Position, Width / Height; the frame's planes hold the layer's own size | written as given; a layer reaching outside the canvas (negative offsets included) is cut to it; one entirely outside becomes a single transparent pixel at the nearest canvas position, so the frame and its delay stay |
| Disposal | §23.c.iv Disposal Method `0`–`3` → `0` unspecified, `1` none, `2` background, `3` previous (no Graphic Control Extension = `0`) | the same codes back |
| Blend | always *over* (`0`) | *over* as stored — pixels with alpha below 128 take the Transparency Index and leave the canvas alone; *source* (`1`) is written as *over*, GIF having no replace: the same picture whenever the layer has no transparent pixel or lies on transparent canvas |
| Pixels | animation: `Rgba`, opaque where the image paints, `[0, 0, 0, 0]` at its Transparency Index (a Plain Text block is its rendered grid); still: the layout the default decoder has for the file (`Pal8` + the same palette and palette-alpha record, or `Rgba`), cut to the image | any declared input layout, at the record's size |
| Delay | the packet's `duration` (centiseconds), as for composited frames | the packet's `duration`, set by the muxer |

The record is 28 bytes, little-endian: version `1`; disposal; blend; a
zero byte; canvas width, height (`u32`, `0` = the stream's); offset x,
y (`i32`); the layer's width, height (`u32`). The encoder lists the kind
in `CodecCapabilities::embedded_blob_kinds`. A frame without the record
is a full picture, exactly as before, and a record that does not parse
is `InvalidData`. The muxer writes layer packets with their rectangles,
offsets and disposal methods untouched; only a stream of plain
full-canvas pictures is rebuilt as inter-frame deltas
(`optimize_animation`).

Stream-level facts travel once, as container metadata, never per frame:

| Fact | Read (`Demuxer::metadata`) | Written (`Muxer::set_metadata`) |
|---|---|---|
| Canvas | the stream's `width` / `height` | the stream's `width` / `height` |
| Loop count | `loop_count` = **plays**, `0` = forever (`container::repeats_to_plays`: the *Looping* field `n` is `n + 1` plays; no block = no pair, the file plays once) | `loop_count` = plays (`container::plays_to_repeats`) |
| Background colour | `background_color` = `#rrggbbff`, the Global Color Table entry at the Background Color Index | `background_color`, mapped to a table index as described above |

The `loop_count` **option** of the encoder / muxer stream parameters is
unchanged and stays in the file's own unit (`0` forever, `n` repeats,
`-1` no block); only the metadata key counts plays.

Checked against ImageMagick and FFmpeg run as opaque tools
(`tests/layers_blackbox.rs`): a file written from records is read by
ImageMagick with the same geometry, offsets, disposal, delays and
iterations, and both tools compose it to the canvases this crate
composes; their own files come out of `layers` mode with the records
ImageMagick reports and compose from those records to the tools'
canvases.

## Supported layouts

Decode:

| Source | Layout |
|---|---|
| First §20 image composed onto the Logical Screen, when one colour table can describe the canvas: the image covers the screen, or it has a §23.c.viii Transparency Index, or the table has room | `Pal8` + `Palette` — the frame's Global / Local Color Table as RGBA (alpha 255; the Transparency Index at alpha 0). When the image leaves screen pixels uncovered (or its transparent index is past the table) and has no in-range transparent index, a synthetic `[0, 0, 0, 0]` entry is appended right after the table and the table is padded to the next power of two, so the round trip stays exact. |
| First image whose table has 256 opaque entries and still leaves transparent pixels | `Rgba` (the composited canvas). |
| Every `decode_all` frame | `Rgba` (the composited canvas after that block, §23 disposal applied between frames; dispose-to-background clears to the §18.c.vii background colour when the Global Color Table defines it, else to transparent). |

Every §20 image is supported: 2–256-entry Global / Local Color Tables,
Appendix E interlace, Appendix F LZW with both table-full strategies,
§23 Graphic Control (disposal 0–3, transparency, delay, user input),
§25 Plain Text (rendered with the crate-local 8×8 font), §24 Comment
and §26 Application Extensions.

Encode:

| Input | Written as |
|---|---|
| `Pal8` | The palette's RGB as the Global Color Table, exactly as given (1–256 entries, zero-padded to the wire's power of two). The first entry with alpha < 128 becomes the Transparency Index; pixels at any *other* such entry are re-pointed to it (GIF has one transparent index per image). Indices past the palette: `Error::InvalidInput`. |
| `Rgb24` | Reduced to ≤ `quantize.max_colors` entries by the deterministic quantiser (lossless when the input has that many distinct colours or fewer) — the same conversion `encode_rgb8` performs. GIF has no truecolour layout, so this is documented, not refused. |
| `Rgba` | As `Rgb24`, with every pixel of alpha < 128 routed to the one Transparency Index (one slot of the colour budget), the rest opaque — the `encode_rgba8` conversion. |
| width or height > 65 535 | `Error::Unsupported` (the §18 / §20 fields are 16-bit). |

**Registry encoder — declared input layouts** (`ACCEPTED_PIXEL_FORMATS`,
21 entries, what `CodecCapabilities::accepted_pixel_formats` of the
`gif` codec lists and the gateway's ladder reads; every one is
normalised to the three layouts above before `encode` runs, so the
registry and the standalone path produce identical bytes for the same
request; anything else — every YCbCr layout, CMYK, float — is a typed
`Unsupported` from `send_frame`):

| Input | Normalised to | Conversion |
|---|---|---|
| `Pal8` | `Pal8` | none; palette + palette-alpha record as given |
| `Rgba`, `Bgra`, `Argb`, `Abgr`, `Gbrap8`, `Ya8` | `Rgba` | channel reorder / plane interleave / grey replicated to RGB; exact |
| `Rgb24`, `Bgr24`, `Gbrp8`, `Gray8` | `Rgb24` | channel reorder / plane interleave / grey replicated; exact (grey and ≤ 256-colour input are never quantised) |
| `MonoBlack`, `MonoWhite` | `Rgb24` | 1 bit per pixel, MSB first → `0` / `255` grey; exact |
| `Rgba64Le`, `Gbrap16Le`, `Ya16Le` | `Rgba` | the high byte of every 16-bit word (`v >> 8`), alpha included |
| `Rgb48Le`, `Gbrp16Le`, `Gray16Le` | `Rgb24` | the high byte of every 16-bit word (`v >> 8`) |
| `Gray12Le`, `Gray10Le` | `Rgb24` | the significant bits narrowed to 8 (`v >> 4`, `v >> 2`) |

The encoder's `output_params` carry the **coded label**
`pixel_format = Pal8` — what the `gif` decoder emits for every packet
it writes — not the input layout; its capabilities declare both
`lossy` (the colour-table reduction, the alpha threshold, the 16 → 8
narrowing) and `lossless` (indexed / ≤ `max_colors`-colour input).

`encode` writes `GIF87a` when no extension is needed and `GIF89a`
otherwise (§7); `EncodeOptions::interlace` stores the rows in
Appendix E order. `decode(encode(img)) == img` for every `Pal8` image
`decode` produces (planes, palette, metadata).

## Options

`DecodeOptions` (`Default`, `with_*`, `unlimited()`):

| Field | Default | Meaning |
|---|---|---|
| `max_width` / `max_height: Option<u32>` | `None` | Reject a Logical Screen wider / taller than this. |
| `max_pixels: Option<u64>` | `None` | Reject a Logical Screen or image rectangle with more pixels. |
| `max_bytes: Option<u64>` | `Some(1 GiB)` | Reject decodes whose buffers would exceed this: each §22 raster as it is expanded, their running total, the `decode` canvas, `frames × canvas` for `decode_all`. |
| `max_frames: Option<u32>` | `None` | Reject a stream with more §20 images than this. |
| `strict: bool` | `false` | Run the §7–§26 conformance walk (`GifFile::validate_strict`) and fail on any error-level issue. |
| `lenient: bool` | `false` | Recovery parser (`parse_lenient`): skip malformed blocks past the header / LSD / GCT, accept a missing Trailer. Exclusive with `strict`. |

Every limit is checked against the Logical Screen Descriptor and every
Image Descriptor **before** any raster is allocated.

`EncodeOptions` (`Default`, `with_*`):

| Field | Default | Meaning |
|---|---|---|
| `lzw_strategy: LzwStrategy` | `Adaptive` | Appendix F table-full strategy: `Adaptive` sends a Clear code when the full table stops paying, `ClearOnFull` the moment it fills, `DeferredClear` never, `Smallest` tries all three. |
| `interlace: bool` | `false` | §20.c.vii Interlace Flag for encoder-built images. |
| `quantize: QuantizeOptions` | 256 colours, variance-split palette refined by k-means in CIE L\*a\*b\*, blue-noise ordered dither | Reduction of `Rgb24` / `Rgba` input (`with_max_colors`, `with_dither` shortcuts). `QuantizeOptions::median_cut()` is the plain median-cut configuration. |
| `loop_count: Option<u16>` | `Some(0)` (forever) | NETSCAPE2.0 loop count for `encode_all`; `None` plays once. |
| `embed_metadata: bool` | `true` | Write ICC / Exif / XMP Application Extensions from `GifImage::metadata`. |
| `version: Option<Version>` | `None` | §17 header version; `None` = earliest covering every block (§7), `Some(Gif87a)` is refused when an 89a block is needed. |
| `background_index: u8` | `0` | §18.c.vii Background Color Index. |
| `pixel_aspect_ratio: u8` | `0` | §18.c.viii Pixel Aspect Ratio raw byte. |
| `comments: Vec<Vec<u8>>` | empty | §24 Comment Extensions, written before the first image. |
| `color_table: ColorTableMode` | `Auto` | `Auto` = global table for a still; for an animation a global table, with a local one for each image that elects it. `Global` = one shared table only; `Local` = no global table. |
| `optimize_animation: bool` | `true` | `encode_all` writes inter-frame deltas (merged duplicates, changed rectangles, transparent unchanged pixels, elected tables). `false` = one full image per frame. |
| `temporal_tolerance: u8` | `0` | Leave an animation pixel as drawn while its source colour stays within this many 8-bit steps per channel. |

`with_iterations(n)` sets `loop_count` from a total play count: `0` =
forever, `1` = once (no NETSCAPE2.0 block), `n` = loop count `n - 1`.

**`quality` (registry path only, contract r476):** GIF's one
meaningful knob is the colour-table budget, so the framework's
`quality` option (0..=100; `oxideav_image::SaveOptions::quality`
forwards it) is the budget `round(256 × quality / 100)` entries, at
least 2 — `quality_to_max_colors`: `100` is the full 256-entry table
(the default; lossless for input of ≤ 256 colours), `90` → 230, `50` →
128, `10` → 26, `0` → 2. Monotone: a lower quality never yields a
larger table, and the reduction gives smaller LZW output
for truecolour input (`quality` 100 / 90 / 50 / 10 of a 272-colour
picture are four different byte streams). An explicit `max_colors`
always wins, whatever the option order; input with fewer distinct
colours than the budget is unaffected (a 2-colour picture is identical
at every quality — the knob is a budget, not a quantiser scale). Dither
and the LZW strategy stay separate options.

## Metadata and colour

`GifImage::metadata` carries the ICC profile (`ICCRGBG1012`
Application Extension), Exif (`Exif`) and XMP (`XMP DataXMP`) packets as
`Option<Vec<u8>>`; GIF has no gamma field, so `gamma` is always `None`.
GIF carries no colour signalling, so `GifImage::color` is always
`ColorInfo::gif_default()` — full-range RGB (`matrix` 0) with
unspecified primaries and transfer (H.273 code point 2); an embedded ICC
profile governs when present. `encode` writes the three extensions back
unless `embed_metadata` is off. `to_rgb8` / `to_rgba8` are exact palette
expansions; no colour management is applied.

**Through the registry (core 0.1.40 blobs):** the demuxer puts the
file's metadata on the stream's `CodecParameters::blobs` — GIF metadata
is file-level, so it is stream-level in the framework; decoded frames
carry no blob record — and the encoder writes the blobs back:

| Blob kind | GIF carriage | Payload |
|---|---|---|
| `icc` | `ICCRGBG1012` Application Extension | the profile bytes verbatim |
| `exif` | `Exif` Application Extension | the TIFF structure from the byte-order mark; a leading `Exif\0\0` (JPEG `APP1` framing some producers keep) is stripped on read and never written |
| `xmp` | `XMP DataXMP` Application Extension | the packet bytes as the sub-blocks carry them |
| `gif-comment` (crate-named custom kind, `COMMENT_BLOB_KIND`) | one §24 Comment Extension per blob, raw bytes, in order, written ahead of the image (§24.e.ii) | the comment bytes verbatim (`Demuxer::metadata()` keeps the lossy-UTF-8 `("comment", text)` pairs as well) |
| `iptc`, `cover-art`, other custom kinds | none | dropped on encode, never an error |

The encoder writes the stream's blobs, except that every kind present
on the frame's own blob record replaces the stream blobs of that kind
(for `gif-comment`, the frame's comment set replaces the stream's);
`embed_metadata=false` writes none. Every encoder packet is a complete
file and carries the extensions; the muxer keeps **one copy** when it
merges (a later packet's ICC / Exif / XMP extension or Comment that is
byte-identical to one an earlier packet wrote is dropped; the
demuxer's own animation packets split the file, so a comment the file
repeats is kept) and **inserts** a
stream blob whose extension no packet carries ahead of the packets'
blocks — a single foreign packet is then re-serialised instead of
written verbatim. `metadata_blobs(&GifFile)`, `blobs_to_gif`,
`effective_blobs`, `comment_blob` are the public pieces.

## Limits

Every function returns `GifError` on hostile input, never panics; the
`contract` fuzz target drives `probe` / `info` / `decode` /
`decode_with` / `decode_all` (strict and lenient) and asserts the
`info` ↔ `decode` agreement and the `Pal8` round trip. Beyond
`DecodeOptions`, the LZW decoder is bounded by the raster size the
Image Descriptor implies — its dictionary is 4096 (offset, length)
pairs on the stack, its only allocation is the raster, reserved for no
more than the compressed bytes could expand to, and an interlaced
raster is reordered in place — `max_frames` caps the number of images,
`max_bytes` the running total of their rasters (1 GiB by default), and
`decode_all` bounds `frames × canvas` by `max_bytes`. The `GIF87a` / `GIF89a` wire limits (65 535 × 65 535,
256 colours, one transparent index per image) are enforced by the
encoder with `Error::Unsupported` / `Error::InvalidInput`.

## Not implemented

- Other vendor Application Extensions beyond the five surfaced via
  `app_ext` — these stay surfaced as raw `Block::Application` data
  with the identifier, authentication code, and concatenated payload
  bytes.
- The XMP storage convention's own framing of the `XMP DataXMP`
  payload (the packet followed by a fixed resynchronisation trailer so
  that the §15 sub-block length bytes fall inside the packet text).
  The XMP storage specification is not staged under `docs/`, so the
  crate carries the payload exactly as the §26 sub-blocks concatenate
  it — both ways, so a file this crate wrote round-trips — and the
  `xmp` blob is that payload verbatim; a file written under the
  convention above reads back with the sub-block length bytes removed
  from the packet text. Pending a staged copy of that specification.

## Specifications

- *Graphics Interchange Format Version 89a* (CompuServe, 1990).
- *GIF — A standard defining a mechanism for the storage and
  transmission of raster-based graphics information* (CompuServe,
  1987).

Both texts are mirrored at `docs/image/gif/` in the workspace.

For the LZW algorithm itself, the canonical reference is T. Welch,
*A Technique for High-Performance Data Compression*, IEEE Computer
17(6):8-19 (June 1984).

## License

MIT. See `LICENSE`.

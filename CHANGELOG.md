# Changelog

## [Unreleased]

## [0.0.19](https://github.com/OxideAV/oxideav-gif/compare/v0.0.18...v0.0.19) - 2026-12-27

### Other

- Require oxideav-core 0.3

## [0.0.18](https://github.com/OxideAV/oxideav-gif/compare/v0.0.17...v0.0.18) - 2026-12-27

### Other

- layers, plays and background colour through the registry
- Layers through the registry: decoder option, encoder record, plays, background

### Added

- Layer carriage through the registry (OxideAV/oxideav-image #5). The `gif` decoder takes a `layers` option (`GifDecoderOptions`, `GifDecoder::with_layers`; declared as the codec's decoder option schema): instead of composited canvases it emits every graphic-rendering block as it is stored — a frame of the block's own size carrying an `image-layer` blob (`LayerRecord`: §20 Left / Top Position, own width / height, §23.c.iv disposal, blend *over*, canvas words `0` = the stream's Logical Screen). Animations come out `Rgba` (alpha 0 at the Transparency Index), a still in the layout the default decoder has for it, cut to the image. Off by default; the composited output is unchanged.
- The `gif` encoder lists `image-layer` in `CodecCapabilities::embedded_blob_kinds` and writes a frame that carries the record as a sub-rectangle on the stream's canvas with the record's offset and disposal. A layer reaching outside the canvas is cut to it, one entirely outside becomes a single transparent pixel, blend *source* is written as *over* (GIF has no replace). The muxer keeps the rectangles, offsets and disposal methods of such packets; frames without a record are written as before.
- `oxideav_gif::layer`: `LayerRecord` (28-byte wire form, `to_bytes` / `from_bytes`, `to_blob` / `from_frame`, `visible_rect`), `LayerBlend`, `LAYER_BLOB_KIND`.
- Container metadata key `background_color` on the demuxer (`#rrggbbff`, the Global Color Table entry at the §18 Background Color Index) and on the muxer (written as the Background Color Index: the matching table entry, a new entry while the table has room, else the closest; a transparent colour or a file without a Global Color Table is left alone). `container::BACKGROUND_COLOR_KEY`, `LOOP_COUNT_KEY`.
- `benches/registry.rs`: the demuxer + decoder and encoder + muxer through the registry, composited and layered, with per-run allocation counts.

### Changed

- **The `loop_count` container metadata key counts plays** (`0` = forever), the convention of the image gateway and of the other animated formats, on both the demuxer and the muxer. The NETSCAPE2.0 *Looping* field counts the repeats after the first pass, so a field of `n` is reported as `n + 1` and `n` plays are written as `n − 1`; one play writes no Looping block; a file without one reports no pair; counts past the 16-bit field saturate instead of being refused (`container::repeats_to_plays` / `plays_to_repeats`). Before, the key held the raw field. The `loop_count` encoder / muxer *option*, `GifFile::loop_count` and `ImageInfo::loop_count` are unchanged (the file's unit).
- The muxer no longer rebuilds a multi-packet stream as inter-frame deltas when a packet's image is placed on part of the Logical Screen or states a disposal method: such packets are layers and are written as laid out. Streams of full-screen pictures without a disposal method (what the encoder writes for frames without a record) are optimised as before.

## [0.0.17](https://github.com/OxideAV/oxideav-gif/compare/v0.0.16...v0.0.17) - 2026-12-13

### Other

- Repair rustdoc links and mark literal notation as code
- separate gif usage from engineering notes
- candidate grid of the nearest search is set up only after enough queries
- optimize() returns a mislabelled stream unchanged or rebuilt, never an error
- faster exact nearest-entry search; memory bounds and max_frames in the README
- animations as inter-frame deltas, lossless re-optimisation of existing GIFs
- adaptive LZW clear, copy-from-output LZW decoder, in-place de-interlace
- perceptual variance-split quantiser, k-means refinement, blue-noise dither

### Changed

- Truecolour input is reduced to a colour table by a new default quantiser: variance-minimising box splitting over the picture's colour census, refined by weighted k-means, with every distance measured in CIE L\*a\*b\*; the index plane is dithered against a 64×64 blue-noise threshold map. On the synthetic 640×480 set the mean colour difference (ΔE\*ab) drops from 3.71 to 2.20 on the photograph, 2.80 to 2.10 on the gradient and 0.26 to 0.10 on the screen capture before dithering, and the encode runs about three times faster. `QuantizeOptions::median_cut()` is the previous configuration (median cut, R, G, B distances, no dither) and reproduces its output byte for byte.
- A picture with no more distinct colours than the budget gets exactly those colours, one table entry each, in ascending R, G, B order (the same colour set always yields the same table).
- Error diffusion scans in serpentine order by default and measures the error it passes on from the clamped target colour. Ordered dithering renders each pixel as a mix of its nearest entry and the neighbouring entry that brings the mix closest, thresholded per position; a pixel within one just-noticeable difference of a table entry is not dithered.

- LZW: the encoder's default table-full strategy is `LzwStrategy::Adaptive` — it keeps a full dictionary while it still pays and sends a Clear code when the bits per pixel of recent codes exceed what building the table cost on average. `DeferredClear` (never Clear), the previous default, coded everything after the first 4096 strings against a table that no longer fitted: a 1024×768 dithered photograph plane is 1 051 697 bytes under it and 342 747 under `Adaptive`; a gradient plane 1 026 875 against 57 124; flat artwork 414 298 against 8 946. `encode_file` output for a frame that fills the table therefore changes; `DeferredClear` remains selectable and byte-stable.
- Nearest-entry search is exact and pruned three ways: a walk outwards along the widest coordinate, an early exit when a candidate is closer than half the distance to its own nearest neighbour (which makes it the only possible answer), and lazily built per-cell candidate lists on a uniform grid. Mapping the 640×480 photograph onto 256 entries went from 61 to about 32 ns per pixel.
- LZW decoder: a dictionary entry is an (output offset, length) pair, and a code is expanded with one copy from earlier output instead of a pixel-by-pixel chain walk and a reversal; the bit reader works on a 64-bit window. Decode of the same planes: 273 → 320 MP/s (dithered photograph), 448 → 1 100 MP/s (screen capture), 541 → 12 000 MP/s (flat artwork). Interlaced images are de-interlaced inside the decoded raster (no second raster).
- The encoder no longer copies a non-interlaced index plane before compressing it, and reuses one LZW dictionary across the images of a stream.

- `encode_all` / `encode_animation` build an animation as inter-frame deltas (`EncodeOptions::optimize_animation`, on by default): duplicate frames are merged into delays, each image is cropped to the pixels that change with the unchanged ones behind the Transparency Index, positions that turn transparent are only covered by "restore to previous" images, and each image elects between a shared Global Color Table and a table of its own. The frames given are the screens to show; the frame count, rectangles and disposal methods written are the encoder's. A 320×240, 48-frame screen recording goes from 670 152 to 18 930 bytes, a flat cartoon from 138 195 to 28 943 (exact). `with_optimize_animation(false)` writes one full image per frame as before. `ColorTableMode::Auto` no longer means "one Local Color Table per frame" for an optimised animation.
- A pixel of an animation whose source colour has not changed since it was last drawn is never redrawn, under any dither: static regions no longer shimmer.
- The registry muxer rebuilds the encoder pictures it merges as inter-frame deltas showing the same screens (encoder option `optimize_animation`, default `true`); packets cut by the demuxer are still written back as they were.

### Added

- `optimize(bytes)` and `GifFile::optimize`: lossless re-optimisation of an existing GIF (composed, rebuilt as inter-frame deltas with exact tables, accepted only when `compose` gives the same canvases and the result is smaller).
- `EncodeOptions::optimize_animation`, `EncodeOptions::temporal_tolerance` (leave a pixel alone while its source colour stays within that many steps of what was drawn).
- `animate` fuzz target with a tracked seed corpus.
- `LzwStrategy::Adaptive` and `LzwStrategy::Smallest` (compress under every strategy, keep the shortest); registry values `lzw_strategy = adaptive | smallest`.
- `DecodeOptions::max_frames` / `with_max_frames`: reject a stream with more than that many images.
- `QuantizeOptions::method` (`PaletteMethod::{VarianceSplit, MedianCut}`), `QuantizeOptions::metric` (`ColorMetric::{Perceptual, Rgb}`), `QuantizeOptions::dither_strength` (percent) and `QuantizeOptions::median_cut()`.
- `Dither::BlueNoise`: ordered dithering on a 64×64 void-and-cluster rank map (a committed table; its integer-only generator runs in the tests); position-stable, so an unchanged region dithers identically in every frame of an animation.
- Registry encoder options `dither = blue_noise`, `dither_strength`, `serpentine`, `palette` (`variance_split` / `median_cut`), `color_metric` (`perceptual` / `rgb`) and `palette_refine_iterations`.

## [0.0.16](https://github.com/OxideAV/oxideav-gif/compare/v0.0.15...v0.0.16) - 2026-11-07

### Other

- registry encoder version / background_index / pixel_aspect_ratio / color_table options ([#14](https://github.com/OxideAV/oxideav-gif/pull/14))
- caller control over the container structure ([#14](https://github.com/OxideAV/oxideav-gif/pull/14))
- API hygiene: non_exhaustive option/result records + growable enums, hide internals

### Changed

- `#[non_exhaustive]` on the `ApplicationKind`, `ConformanceSeverity`, `ConformanceRule`, `LzwStrategy`, `Dither` and `BoxPriority` enums and on the `QuantizeOptions`, `ConformanceIssue`, `Quantized`, `SharedQuantized`, `ComposedFrame`, `SeekResult` and `PlaybackFrame` records. Build `QuantizeOptions` with `Default` / `QuantizeOptions::with_max_colors` and its builders; the result records come from the crate's entry points. `Version`, `DisposalMethod`, `Block`, `BlockClass` and the GIF89a syntax records (`GifFile`, `GifFrameData`, `GraphicControl`, `PlainText`, `Application`, the `app_ext` payloads) stay exhaustive: the spec fixes their fields and values.
- `#[doc(hidden)]` on the internal `font`, `interlace`, `lzw` and `container` modules.

### Added

- `QuantizeOptions::max_colors(self, n)` setter, alongside the existing `dither` / `box_priority` / `palette_refine_iterations` / `serpentine` builders.
- Container structure control (#14). `FrameSpec` (with `AnimationBuilder::add_frame`) sets every per-image field: offset, Interlace Flag, Local Color Table and its Sort Flag, the Graphic Control Extension's disposal / delay / Transparency Index / User Input Flag, or no Graphic Control Extension; `FrameSpec::from_rgba8` quantises truecolour pixels into a frame with its own table. `AnimationBuilder::version` / `pixel_aspect_ratio` / `global_palette` (including none) / `comment` / `iterations`; without `version` the builder writes the earliest version covering the blocks (§7), so a stream without extensions is `GIF87a`.
- `GifFile::iterations` / `set_iterations` (`0` = forever, `1` = once with no NETSCAPE2.0 block, `n` = loop count `n - 1`), `GifFile::set_loop_count`, `GifFile::add_comment` / `set_comments` / `clear_comments`.
- `EncodeOptions::version`, `background_index`, `pixel_aspect_ratio`, `comments` and `color_table` (`ColorTableMode::{Auto, Global, Local}`), plus `with_iterations`, for `encode` / `encode_rgb8` / `encode_rgba8` / `encode_all`.
- `ImageInfo::background_index` and `ImageInfo::comments`.
- Registry encoder options `version` (`auto` / `87a` / `89a`), `background_index`, `pixel_aspect_ratio` and `color_table` (`auto` / `global` / `local`); the muxer keeps them across the packet merge (#14).

## [0.0.15](https://github.com/OxideAV/oxideav-gif/compare/v0.0.14...v0.0.15) - 2026-11-07

### Other

- Licence metadata: MIT
- rustdoc intra-doc links resolve (ComposedFrame, compose fn/module ambiguity)
- demux → mux keeps the file as it was; encoder output params drop the container extradata
- exif blob prefix stripped to a fixed point on read and write (fuzz finding)
- Muxer::set_metadata carries comment + loop_count; other keys reported as not carried
- edition 2024, MSRV 1.95
- README names the palette-alpha side-channel on the bridge and the XMP framing limit
- fuzz the r477 registry paths (registry_encode harness, demux blob/alpha checks)
- quality option on the registry encoder = colour-table budget
- registry encoder declares 21 input layouts, coded output label
- metadata blobs through the registry (core 0.1.40)
- palette-alpha record on the registry path (core 0.1.40)
- untrack fuzz/target build artifacts and ignore them

### Changed

- Licence metadata corrected to MIT (the crate's licence): `Cargo.toml` `license` field and README now agree with `LICENSE`.
- edition 2024, MSRV 1.95

### Fixed

- An `exif` blob framed with the `Exif\0\0` prefix more than once lost
  one prefix on write and a second on read, so it read back shorter
  than written (`registry_encode` fuzz finding). The demuxer and the
  encoder / muxer now strip every leading prefix, so a written payload
  reads back unchanged.
- demux → mux of an animation now keeps the file as it was: the
  demuxer's own animation packets split the file, so the muxer no
  longer drops a Comment / metadata extension the file repeats in a
  later frame, and no longer adds a "loop forever" NETSCAPE2.0 block to
  a file that had none unless the stream's `loop_count` option is set
  (`demux` fuzz finding against the new identity check).
- The registry encoder's `output_params` drop the container `extradata`
  record their input parameters carried (decode → re-encode keeps the
  source's parameters): its packets are whole streams, and a decoder /
  muxer opened on the stale animation marker treated them as the
  demuxer's split animation.

### Added

- **`Muxer::set_metadata` / `carries_metadata_key` on the GIF muxer**
  (container string metadata, round 481 follow-up): `comment` pairs
  become §24 Comment Extensions ahead of the first image (one per pair,
  in order; a comment a packet or `gif-comment` blob already carries
  with the same text is written once, the blob's raw bytes kept), and
  `loop_count` replaces the NETSCAPE2.0 *Looping* block (`-1` = none,
  out-of-range = `InvalidData`). Every other key is dropped and
  reported as not carried — GIF has no field for it. The keys are
  `container::METADATA_KEYS`, the same pairs `Demuxer::metadata`
  reports, so `mux.set_metadata(demux.metadata())` round-trips (still
  and animation; demuxed, re-encoded and metadata-free packets).

- **Palette-alpha record on the registry path** (core 0.1.40,
  image-crate contract r473/r476 rulings): a still GIF with a
  §23.c.viii Transparency Index — or a sub-rectangle image that gets
  the synthetic transparent entry — now decodes through the framework
  as `Pal8` **with** `VideoFrame::palette_alpha` (`0` at that entry,
  `255` elsewhere; opaque tables attach no record) instead of `Pal8`
  with the transparency dropped. `GifImage::from_video_frame` reads the
  record back (uncovered entries opaque), so the registry encoder maps
  it to a Transparency Index by the `ALPHA_OPAQUE_THRESHOLD` rule
  (first entry below 128; other such entries fold onto it; ≥ 128 is
  written opaque). New helpers `palette_alpha_record(&Palette)` and
  `palette_from_frame(&VideoFrame)`. Animations still composite as
  `Rgba`; `Rgba` stills remain the 256-opaque-entries-plus-uncovered-
  canvas case only. README table of the rules.

- **Metadata blobs through the registry** (core 0.1.40
  `oxideav_core::blob`): the demuxer puts the `ICCRGBG1012` profile
  (`BlobKind::ICC`), the `Exif` extension (`BlobKind::EXIF`, TIFF
  structure from the byte-order mark — a leading `Exif\0\0` is
  stripped) and the `XMP DataXMP` packet (`BlobKind::XMP`) on
  `CodecParameters::blobs`, plus one crate-named custom `gif-comment`
  blob per §24 Comment Extension (raw bytes; `COMMENT_BLOB_KIND`,
  `comment_blob`). The registry encoder writes the stream's blobs —
  each kind overridden by the frame's own blob record — back as the
  three Application Extensions and leading Comment blocks
  (`embed_metadata=false` writes none; kinds GIF cannot carry are
  dropped). The muxer keeps one copy of each metadata extension /
  Comment across merged packets and inserts stream blobs no packet
  carries (a single foreign packet is re-serialised in that case).
  Public helpers `metadata_blobs(&GifFile)`, `blobs_to_gif`,
  `effective_blobs`. Eleven integration tests, demux → encode → mux →
  demux round trip included.

- **The registry encoder declares its input layouts** (contract r476
  ruling): `ACCEPTED_PIXEL_FORMATS` — 21 `PixelFormat`s
  (`Pal8`; `Rgba` / `Bgra` / `Argb` / `Abgr` / `Gbrap8` / `Ya8`;
  `Rgb24` / `Bgr24` / `Gbrp8` / `Gray8`; `MonoBlack` / `MonoWhite`;
  `Rgba64Le` / `Gbrap16Le` / `Ya16Le` / `Rgb48Le` / `Gbrp16Le` /
  `Gray16Le` / `Gray12Le` / `Gray10Le`) — is what
  `CodecCapabilities::accepted_pixel_formats` lists (was `Rgba` /
  `Rgb24` / `Pal8`). `GifImage::from_video_frame` normalises every one
  to `Pal8` / `Rgba` / `Rgb24` as the README table documents (channel
  reorder, plane interleave, grey replication, 1-bit unpacking, 16 → 8
  by the high byte, 12 / 10-bit by shift), validating every plane
  against its own row length, so the registry and standalone paths
  produce identical bytes; an undeclared layout (YCbCr, CMYK, float)
  is a typed `Unsupported` naming the accepted set instead of a
  plane-count message.
- **Truthful output label**: `GifEncoder::output_params()` reports
  `pixel_format = Pal8` (the coded layout every packet decodes to),
  not the input layout; the capabilities declare both `lossy` and
  `lossless`.

- **`quality` option on the registry encoder** (contract r476 ruling):
  the framework's `quality` 0..=100 is the colour-table budget
  `round(256 × quality / 100)` entries, at least 2
  (`quality_to_max_colors`; 100 = the full table, the default), applied
  only when `max_colors` is not given explicitly. Distinct bytes at
  100 / 90 / 50 / 10 on truecolour input; out-of-range values are
  refused by `make_encoder`.

- **Fuzz**: new `registry_encode` harness (declared and undeclared
  input layouts, palette-alpha records of any length, stream / frame
  blobs of every kind, options; every emitted packet must parse,
  decode, demux with the predicted blobs and mux); the `demux` harness
  now checks the stream blobs against the Layer 1 parse, the alpha
  record against the Layer 1 palette, re-encodes the first frame with
  the stream's blobs and muxes the tail packets under them. Seeds for
  both under `fuzz/seed_corpus/`; `fuzz/Cargo.lock` moved to core
  0.1.40.

### Other

- `fuzz/target/` (cargo-fuzz build artifacts) untracked and ignored.

## [0.0.14](https://github.com/OxideAV/oxideav-gif/compare/v0.0.13...v0.0.14) - 2026-10-05

### Other

- container demuxer + muxer behind register_containers; decoder/encoder drain contract

### Added

- **The `gif` container** (`oxideav_gif::container`, installed by
  `register` / `register_containers` next to the codec): a demuxer that
  declares the native layout `decode` returns for a still (`Pal8` +
  palette in `extradata`, or `Rgba`) as one packet, and cuts an
  animation into one standalone single-frame GIF packet per
  graphic-rendering block (time base 1/100 s — GIF's own Delay Time
  tick — `pts` cumulative, `duration` = the frame's delay, `extradata`
  marks the animation layout; `metadata()` carries `loop_count` and
  `comment`s); a muxer that writes one packet verbatim and merges
  several into one animated GIF (packet durations → Delay Time, Global
  Color Tables carried as Local ones when they differ, NETSCAPE2.0 loop
  from the encoder's `loop_count` option); the content probe. The
  framework (and `oxideav-image`) can now open and write GIF files
  through the registry. Pinned: registry frames byte-identical to
  `decode` / `decode_all` on `Pal8` (full-screen and sub-rectangle with
  a synthetic transparent entry), `Rgba` stills and a mixed-disposal
  animation; `demux(mux(frames)) == frames`; demux → mux → demux
  round trip; hostile inputs.
- `GifDecoder::from_params`: honours the container's `extradata` record
  (compositing one canvas across per-frame packets) and tightens the
  decode limits from `CodecParameters::limits`.
- `container::is_animation_stream` / `container::extradata_palette` /
  `container::TIME_BASE` and the `EXTRADATA_*` constants describing the
  record.
- Fuzz target `demux` (file → demuxer → decoder → muxer).

### Fixed

- `GifEncoder::receive_packet` returned `InvalidData("no packet queued")`
  when drained; it now returns `NeedMore` while frames may still come
  and `Eof` after `flush` (the framework contract every other encoder
  follows). `GifDecoder::receive_frame` likewise (`NeedMore` / `Eof`
  instead of `InvalidData`), `flush` no longer discards queued frames,
  and `reset` clears the canvas and the end-of-stream latch. Encoder
  packets carry the frame's `pts` / `dts` and the keyframe flag.

## [0.0.13](https://github.com/OxideAV/oxideav-gif/compare/v0.0.12...v0.0.13) - 2026-10-04

### Other

- from_video_frame returns GifError (contract ruling); adapter maps to core
- README examples use the current registry API
- fleet sweep — encode_all, native Pal8 registry output for stills, crates.io exclude

### Added

- `encode_all(&[Frame], &EncodeOptions)`, the contract's multi-image
  encoder (mirror of `decode_all`); `encode_animation` stays as the
  GIF-named alias with byte-identical output. Pinned:
  `decode_all(encode_all(frames)) == frames` for opaque frames of ≤ 256
  colours each.
- `Cargo.toml` `exclude = ["/tests", "/fuzz"]` (crates.io 10 MiB cap).

### Changed

- `GifImage::from_video_frame` and `TryFrom<(&VideoFrame, &CodecParameters)>`
  return the crate's `GifError` instead of `oxideav_core::Error` (contract
  ruling); the registry adapter maps it. `TryFrom<PixelFormat> for
  GifPixelFormat` still yields `oxideav_core::Error`.
- **Framework `GifDecoder` emits the native layout for still images.**
  A GIF with one graphic-rendering block now comes out exactly as
  `decode` returns it — `Pal8` with the palette side-channel (RGB), or
  `Rgba` only when the 256-entry table leaves no transparent slot —
  instead of a pre-expanded `Rgba` canvas. Animations (two or more
  blocks) still emit one composited `Rgba` frame per block, as
  `decode_all` does. Consumers reading still GIFs through the registry
  must expand `Pal8` via the frame's palette (as for `Pal8` PNG).

## [0.0.12](https://github.com/OxideAV/oxideav-gif/compare/v0.0.11...v0.0.12) - 2026-10-03

### Other

- IMAGE_CRATE_API part 6 — README in the contract's section order
- LZW code-width switch was one code early on both sides — fix encoder, decoder and fixtures
- IMAGE_CRATE_API part 4 — contract integration tests, contract fuzz target, ci-standalone job
- IMAGE_CRATE_API part 3 — registry adapter: make_decoder/make_encoder, GifImage <-> VideoFrame bridge, EncodeOptions schema
- IMAGE_CRATE_API part 2 — root vocabulary (probe/info/decode*/encode*), GifImage + contract types, DecodeOptions
- IMAGE_CRATE_API part 1 — GifFile / GifFrameData renames, GifError with LimitExceeded + Io
- hide internal pub surface from rustdoc/semver (fleet rule 2026-09-01)
- AnimationBuilder::interlaced fluent §20.c.vii toggle
- LZW decode emits entries with a bulk extend instead of a per-byte loop
- encode fuzz harness asserts interlace compose-equivalence
- README — document the set_frames_interlaced encode-side surface
- set_frames_interlaced mutator exposes §20.c.vii on the encode path
- add CI / crates.io / docs.rs / MIT-license badges
- integration test pins serpentine through the encode constructor
- serpentine error-diffusion scan option
- fixed-palette remap entry points (remap_rgb/rgba_to_palette)
- expose new dithers through encode constructors + fuzz + README
- five extra error-diffusion kernels + ordered Bayer dither
- README — document §23.c.vii presentation-timeline + seek surface
- end-to-end seek-timeline integration test through encode/decode
- §20.a frames bounding-box union + subregion query
- compose_frame_at_global ties the time-domain seek to pixels
- looping-aware seek frame_index_at_global across loop repeats
- §23.c.vii presentation timeline + frame_index_at seek lookup
- note new quantiser option coverage in the encode-fuzz README section
- fuzz the new quantiser box-priority + refinement paths in encode harness
- Lloyd (k-means) palette refinement for the truecolor quantiser
- population-weighted median-cut box selection (BoxPriority)
- extend encode fuzz harness to the truecolor quantiser paths
- shared-palette multi-frame quantisation (one GCT, no LCTs)
- Floyd-Steinberg dithering option for the truecolor encode path
- quantiser index plane is nearest-entry, not box-of-origin
- route registry encoder through quantiser + truecolor animation integration test
- GifImage::from_rgba_frame / from_rgba_frames truecolor constructors
- median-cut RGBA/RGB colour quantiser (quantize module)
- validate_strict hard-gate + Display for conformance report
- non-fatal Appendix-B + §7–§26 conformance reporting
- §25 Plain Text grid-geometry + draw-count accessors
- §26 ApplicationKind namespace classification + stream rollups
- §12 block classification + §11 palette-loader stream queries
- resync NETSCAPE2.0/ANIMEXTS1.0 loop parsing past unknown §15 sub-blocks
- dedicated Appendix F LZW codec harness (round 318)
- surface §23.e.ii indefinite-user-input-wait query
- refresh to current status, drop per-round changelog cruft
- wire Appendix-F clear-on-full LZW strategy into top-level encoder
- lzw::encode_with_clear_on_full Clear-on-full table strategy
- §20.a/§25.a all_blocks_fit_screen Logical Screen boundary queries
- §23.d apply GCE Transparency Index to §25 Plain Text rendering
- GifImage::optimize_frame_rects §20 inter-frame rect optimisation
- §23.c.viii Transparent Index stream-level roll-up accessors
- §23.c.iv Disposal Method stream-level roll-up
- Frame §20.c.ix Size of Local Color Table typed accessors
- drop release-plz.toml — use release-plz defaults across the workspace
- GifImage §20.c.vii Interlace Flag stream-level accessors
- GifImage::plain_texts §25 typed iterator + §25.e queries
- LzwEncoder reusable-state encoder amortising the dictionary
- GifImage §18.c.v / §20.c.viii Sort Flag accessors
- GifImage::frames_with_graphic_control §23 GCE pairing accessor
- §23 disposal-method edge-case sweep
- GifImage §18.c.iv Color Resolution + frame_count accessors
- §25 Plain Text Extension dedicated cargo-fuzz harness (round 200)

### Changed

- **Image-crate API contract (`IMAGE_CRATE_API`), part 1 — names.** The
  parsed GIF Data Stream model is now `GifFile` (was `GifImage`; the
  contract reserves `GifImage` for the first composed frame in its native
  `Pal8` layout) and the §20 Image Descriptor + raster record is
  `GifFrameData` (was `Frame`; the contract reserves `Frame` for
  `decode_all` entries). Every method, builder, compositor, playback and
  registry surface keeps its name on the renamed types. No alias is
  possible for either old name because both are re-used by the contract
  types.
- The error enum is `GifError` with `pub type Error = GifError`
  (`#[non_exhaustive]`); it gains the contract's `LimitExceeded(String)`
  and `Io(std::io::Error)` variants (`From<std::io::Error>`,
  `std::error::Error::source`) and the `invalid` / `unsupported` /
  `limit` / `invalid_input` constructors. Because it now carries an
  `io::Error` it no longer derives `Clone` / `PartialEq` / `Eq` — match on
  variants or `Display`. The framework conversion maps `LimitExceeded`
  to `oxideav_core::Error::InvalidData` and `Io` to `Io`.

- **Image-crate API contract, part 2 — the root vocabulary.** New
  framework-free root items: `probe`, `info -> ImageInfo`,
  `decode -> GifImage`, `decode_with(&DecodeOptions)`, `decode_rgb8 ->
  RgbImage`, `decode_rgba8 -> RgbaImage`, `decode_all -> Vec<Frame>`
  (+ `decode_all_with`), `decode_from<R: Read>`, `encode(&GifImage,
  &EncodeOptions)`, `encode_rgb8` / `encode_rgba8(w, h, &[u8], &opts)`,
  `encode_to<W: Write>`, `encode_animation(&[Frame], &opts)`; types
  `GifImage { width, height, format, planes, color, metadata, palette }`
  (`new -> Result` validating geometry, `packed`, `from_rgb8`,
  `from_rgba8`, `from_indexed`, `with_*`, `as_bytes`, `into_raw`,
  `to_rgb8`, `to_rgba8`, `has_alpha`), `GifPixelFormat { Pal8, Rgb24,
  Rgba }` + `PixelFormat` alias, `Plane`, `ColorInfo` / `ColorRange`,
  `Metadata`, `Palette` (RGBA entries, `from_color_table`,
  `transparent_index`), `RgbImage` / `RgbaImage`, `Frame { image, delay,
  disposal, user_input }`, `ImageInfo` (+ GIF extras: `version`,
  `image_count`, `has_global_palette`, `palette_entries`, `interlaced`,
  `loop_count`, `pixel_aspect_ratio`), `DecodeOptions { max_width,
  max_height, max_pixels, max_bytes, strict, lenient }` (limits enforced
  on the Logical Screen Descriptor and every Image Descriptor before any
  raster is expanded; default 1 GiB).
  - `decode` returns the **first §20 image composed onto the §18 Logical
    Screen** — pixels outside the image rectangle and at the §23.c.viii
    Transparency Index are transparent, as `compose` renders them — in
    `Pal8` with the frame's effective colour table (transparent index at
    alpha 0; a synthetic `[0,0,0,0]` entry is appended when the frame
    leaves screen pixels uncovered and has no transparent index), or in
    `Rgba` when the table has 256 opaque entries and transparent pixels
    remain. Only the first raster is LZW-expanded; the rest of the
    stream is walked structurally for the ICC / Exif / XMP extensions.
  - `decode_all` returns every graphic-rendering block as a composited
    `Rgba` canvas (`compose` semantics) with its GCE delay / disposal /
    user-input flag; `info` reports that count as `frames`.
  - `encode` writes a `Pal8` palette as the Global Color Table as given
    (first entry with alpha < 128 → Transparency Index, other such
    entries folded onto it) and quantises `Rgb24` / `Rgba` with the
    deterministic median-cut quantiser exactly as `encode_rgb8` /
    `encode_rgba8` do (alpha < 128 → transparent). ICC / Exif / XMP
    metadata is embedded as the de-facto Application Extensions.
  - `ColorInfo` is always `gif_default()` (full-range RGB, unspecified
    primaries / transfer): GIF carries no colour signalling.
- The GIF Data Stream depth API keeps its model under contract-free
  names: `parse` / `parse_with(&DecodeOptions)` / `parse_first_frame` /
  `parse_first_frame_with` / `parse_lenient` (were `decode` /
  `decode_first_frame` / `decode_lenient`) return `GifFile`;
  `encode_file` / `encode_file_with(&GifFile, &EncodeOptions)` (were
  `encode` / `encode_with_options`) serialise it; `GifFile::parse`,
  `GifFile::parse_with`, `GifFile::to_bytes`, `GifFile::to_bytes_with`,
  `GifFile::first_image`, `GifFile::frames_composited` and
  `GifFile::metadata` bridge the two layers.
- `EncodeOptions` is `#[non_exhaustive]` with `with_*` builders and
  gains `interlace`, `quantize` (`QuantizeOptions`), `loop_count`
  (default `Some(0)`) and `embed_metadata` (default `true`) next to
  `lzw_strategy`; it is no longer `Copy`.
- `parse_with` under `strict` maps the conformance walk's
  `InvalidInput` to `InvalidData` (a decode-side departure).
- **Image-crate API contract, part 3 — registry adapter** (`registry`
  feature): `make_decoder` / `make_encoder` are public factories with the
  fleet signature; `From<GifImage> for VideoFrame` (+ `From<&GifImage>`,
  palette and colour-signal side-channels), `GifImage::from_video_frame(&VideoFrame,
  &CodecParameters) -> Result` and `TryFrom<(&VideoFrame,
  &CodecParameters)>`; `to_core_pixel_format` / `From<GifPixelFormat> for
  PixelFormat` / `TryFrom<PixelFormat> for GifPixelFormat`;
  `to_color_signal` / `from_color_signal`. `GifDecoder` now calls
  `decode_all` and `GifEncoder` calls `encode` (one implementation);
  the encoder accepts `Rgba`, `Rgb24` and `Pal8` (palette side-channel)
  frames per `params.pixel_format` and parses `params.options` through
  `EncodeOptions`' new `CodecOptionsStruct` schema (`lzw_strategy`,
  `interlace`, `max_colors`, `dither`, `loop_count`, `embed_metadata`).
  The capability list advertises `Rgba` / `Rgb24` / `Pal8`.
- **Image-crate API contract, part 4 — gates.** `tests/contract_api.rs`
  pins, over 64 randomised animations (sub-rectangle frames, every
  disposal method, transparency, interlace): `decode(..).to_rgba8()`
  shows exactly what `compose(..)[0]` shows, `decode_all` equals
  `compose` frame for frame (pixels, delays), `info` predicts `decode`'s
  layout / alpha and `decode_all`'s length, `decode(encode(img)) == img`
  for every `Pal8` image the decoder produced, and `encode_animation`
  of `decode_all` output shows the same pixels; plus the deterministic
  quantiser, the alpha threshold, refusals and hostile inputs. The
  `decode` synthetic transparent slot is now padded to the next
  power-of-two table size so the round trip stays exact. New fuzz target
  `contract` (`probe` / `info` / `decode*` / `decode_all` with `strict` /
  `lenient`, asserting the `info` ↔ `decode` agreement and the `Pal8`
  round trip; 5 min clean locally). The fuzz sub-crate's lockfile moves
  from `oxideav-core` 0.1.26 to 0.1.37 (the registry bridge needs
  `ColorSignal`). CI gains the inline `ci-standalone` job
  (`--no-default-features` clippy + tests).

- **Image-crate API contract, part 6 — README** reordered to the
  contract: *Standalone use* (one-screen example + root-item table),
  *Framework use*, *Supported layouts* (decode / encode tables),
  *Options*, *Metadata and colour*, *Limits*, then *GIF specifics* (the
  `GifFile` model, compositor, playback, builder, quantiser, conformance
  walk — the former *Status* catalogue, with the depth entry points
  renamed). Crate docs follow the same order.

### Fixed

- **LZW code-width switch was one code early on both sides — streams
  written by this crate were misdecoded by every other GIF reader past
  the first dictionary growth, and streams written by other encoders
  failed here with `LZW code N exceeds dictionary size`.** Appendix F.4
  ("whenever the LZW code value would exceed the current code length,
  the code length is increased by one") is the index of the dictionary
  entry just assigned: the encoder widens once it has assigned entry
  2^w (the code it just emitted went out at w bits), and the decoder —
  one entry behind — widens once it has assigned entry 2^w − 1. The
  codec applied both thresholds one entry early (encoder at 2^w − 1,
  decoder at 2^w − 2) and so round-tripped with itself only. All three
  encoder paths (`lzw::encode`, `encode_with_clear_on_full`,
  `LzwEncoder::encode_frame`), their end-of-input phantom bump and the
  decoder are corrected; the hand-derived fixtures in `lzw` tests,
  `tests/spec_fixtures.rs` and `tests/conformance_report.rs` are
  re-derived under the corrected rule (`[0,1,2,3]` at code size 2 is
  `44 34 05`, not `44 64 0A`). Verified in both directions against two
  independent black-box GIF readers: our output for 2×2 / 4×4 / 37×23
  (interlaced, transparent, 256 colours) / 300×300 noise (table
  overflow under both `LzwStrategy` values) decodes pixel-identically
  there, and a 200-colour GIF written by one of them now decodes
  pixel-identically here. Encoded bytes change for every raster that
  grows its dictionary past 2^w − 1 entries (i.e. nearly all of them);
  decoded pixels of every stream this crate wrote before this fix are
  unchanged *only* when read by this crate's old decoder — re-encode
  such files.

### Deprecated

- `decode_first_frame` → `parse_first_frame`, `decode_lenient` →
  `parse_lenient`, `encode_with_options(&GifFile, EncodeOptions)` →
  `encode_file_with(&GifFile, &EncodeOptions)`. Kept for one release.
  The pre-contract `decode(&[u8]) -> GifImage(model)` and
  `encode(&GifImage(model))` could not be kept: both names now carry
  the contract signatures; use `parse` / `encode_file`.

### Added

- Serpentine (boustrophedon) error-diffusion scan, opt-in via
  `QuantizeOptions::serpentine` (default `false`, so Floyd–Steinberg output
  stays byte-stable). When enabled the error-diffusion kernels scan odd rows
  right-to-left with mirrored horizontal taps, breaking up the directional
  "worm" artifacts a one-directional raster scan leaves on smooth gradients;
  it is a no-op for `Dither::None` / `Dither::OrderedBayer8x8`. The diffuser,
  the ordered-Bayer mapper, and the dispatcher were refactored to take a
  bundled `DitherInput` (source grid + palette + transparency mask), keeping
  the helper signatures under clippy's argument-count lint. 4 new `quantize`
  unit tests pin default-off byte stability, the palette-preserving plane
  change, the non-diffusion no-op, and the retained block-average error win.
  The encode fuzz harness now toggles serpentine from a fuzz bit.

- Fixed-palette remap entry points `quantize::remap_rgb_to_palette` and
  `remap_rgba_to_palette` (re-exported at the crate root). They take a
  §19/§21 colour table as input and emit only the §22 index plane — median
  cut / box priority / Lloyd refinement are skipped entirely — so a caller
  can map a frame onto an existing Global Color Table, match another
  stream's palette, or re-use one table across an animation. Every `Dither`
  variant threads through the index-plane assignment. The RGBA form routes
  sub-threshold-alpha pixels to a caller-designated transparency slot, which
  must be the trailing palette entry so the opaque nearest-entry search
  (over `palette[..len-1]`) can never pick it; a fully-opaque frame yields
  `transparent_index: None` even when a slot was supplied. 7 new `quantize`
  unit tests pin nearest-entry mapping, fixed-palette dithering, transparent
  routing to the reserved last slot, the opaque-frame `None` case, and the
  non-trailing / out-of-range / one-entry rejection paths.

- Five additional error-diffusion dither kernels plus an ordered (Bayer)
  dither for the truecolor quantiser. `Dither` gains `JarvisJudiceNinke`,
  `Stucki`, `Burkes`, `Sierra`, `Atkinson`, and `OrderedBayer8x8` alongside
  the existing `None` / `FloydSteinberg`. All six error-diffusion kernels now
  route through one generic `(dx, dy, num)/divisor` kernel-driven diffuser
  backed by a ring of look-ahead error rows (two rows for the JJN / Stucki /
  Sierra / Atkinson kernels, one for Floyd–Steinberg / Burkes), so a kernel
  reaching two rows below the current scanline is handled uniformly. The
  Floyd–Steinberg output is byte-for-byte unchanged (its `e * num / 16`
  arithmetic is reproduced exactly), so every existing dithered fixture is
  stable. `OrderedBayer8x8` applies a fixed per-position bias from an 8×8
  recursive Bayer threshold matrix scaled to the palette's mean inter-entry
  spacing — no inter-pixel coupling, deterministic, cheap. Palette selection
  (median cut / box priority / Lloyd refinement) is identical for every
  variant; only the index-plane assignment changes, so the ≤256-entry
  §19/§21 output shape is unaffected. All variants thread through
  `quantize_rgb_with_options` / `quantize_rgba_with_options` /
  `quantize_frames_shared`, routing transparent pixels to the reserved
  §23.c.viii slot and keeping every index in palette range. 8 new `quantize`
  unit tests pin in-range output, solid-image flatness, transparent routing,
  shared-palette threading, the FS-wrapper/dispatcher agreement, the
  block-average error win for every error-diffusion kernel, the
  ordered-dither banding break, and the Bayer matrix being a 0..=63
  permutation.

- End-to-end `tests/seek_timeline.rs` (5 tests) drives the new seek surface
  through the full build → encode → decode → compose pipeline (real LZW +
  container bytes, not just an in-memory `GifImage`): the presentation
  timeline survives a round-trip; `frame_index_at` agrees with the
  `Playback` iterator's per-frame delays at every interval midpoint;
  `compose_frame_at_global` returns canvases byte-identical to the `compose`
  output across 3 loop passes and `None` past the finite run; an
  infinite-loop stream still resolves pass 100; and `frames_bounding_box` /
  `frames_inhabit_subregion` survive the round-trip on a corner-placed frame.

- §20.a / §25.a frame-union analysis. `GifImage::frames_bounding_box()`
  returns the union `(left, top, width, height)` of every §20 Image / §25
  Plain Text placement rectangle — the smallest rectangle the animation ever
  draws into — or `None` for a stream with no graphic-rendering blocks. The
  union maths widens each far edge to `u32` so a placement near the 65 535
  coordinate ceiling cannot wrap, then narrows back, saturating an oversize
  union *width*/*height* at `u16::MAX` (the conservative "covers everything
  representable" reading). `GifImage::frames_inhabit_subregion()` reports
  whether that box leaves a margin inside the §18 Logical Screen, the signal
  a partial-display / re-crop path needs to present the animation in a
  smaller viewport. 6 new `image` unit tests: two-corner union, single-frame
  identity, no-frames `None`, the ceiling no-wrap case, the oversize-width
  saturation, and the margin/full-screen subregion split.

- `compose::compose_frame_at_global(image, global)` ties the time-domain seek
  to pixels: it resolves a global playback offset to `(pass, frame_index)`
  via `GifImage::frame_index_at_global` then returns the matching composited
  RGBA canvas from the §23 disposal-method state machine as a `SeekResult
  { canvas, pass, frame_index }`, or `None` once a finite-loop run has
  finished. A player scrubbing a timeline blits the returned canvas without
  stepping every intermediate frame. `SeekResult` re-exported at the crate
  root. 1 new `compose` unit test seeks a 2-frame NETSCAPE2.0 Looping(1)
  animation at four global offsets (pass 0 frame 0, pass 0 frame 1, pass 1
  repeat frame 0, and past the 2-pass end → `None`), asserting both the
  `(pass, frame_index)` and the composited pixels.

- Looping-aware seek `GifImage::frame_index_at_global(global)`. Maps a
  *global* elapsed offset (measured across NETSCAPE2.0 / ANIMEXTS1.0 loop
  repeats from the very start of playback) to the `(pass, frame_index)` pair
  visible at that instant, reducing `global` modulo `single_pass_duration()`
  and seeking within the pass with `frame_index_at`. `pass` is zero-based
  (pass 0 = first playback, pass 1 = first repeat …); the reachable pass
  count follows the de-facto *Looping* semantics (`loop_count`: no sub-block
  → 1 pass, `Some(0)` → forever, `Some(n)` → `n + 1` passes), returning
  `None` once a finite run is exhausted. A zero-total-duration stream has no
  time axis, so only `global == 0` resolves (and only when a frame is
  showable). 4 new `image` unit tests: finite-loop walk across passes with
  the exhaustion boundary, infinite-loop reaching pass 50, single-pass
  no-loop-block, and the zero-duration-stream case.

- §23.c.vii presentation-timeline surface. `GifImage::presentation_timeline()`
  yields one `FramePresentation { start, duration }` per graphic-rendering
  block (§20 Image + §25 Plain Text) in source order, where `start` is the
  running sum of every earlier block's Delay Time ("the clock starts ticking
  immediately after the graphic is rendered") and `duration` is the block's
  own §23.c.vii Delay Time (1 centisecond = 10 ms; `Duration::ZERO` for a
  block with no §23 GCE or a zero Delay Time, matching `frame_delays`). The
  final entry's `start + duration` equals `single_pass_duration()`.
  `GifImage::frame_index_at(elapsed)` is the seeking-player lookup spine: it
  returns the zero-based graphic-rendering-block index visible at `elapsed`
  into one pass via the half-open `[start, start + duration)` rule, skipping
  zero-Delay-Time blocks (empty interval — rendered and immediately
  superseded, the "do not wait" reading) and returning `None` once the pass
  has finished or for a stream with no graphic-rendering blocks.
  `FramePresentation` is re-exported at the crate root. 5 new `image` unit
  tests pin the cumulative-start accumulation, the durations-match-frame_delays
  property, the half-open interval walk with boundary points, the
  zero-duration skip, and the empty-stream case.

- Lloyd (k-means) palette refinement for the truecolor quantiser. The
  `quantize` module gains a `palette_refine_iterations` field on
  `QuantizeOptions` (default `0` — no refinement). When non-zero, after
  median cut selects the initial palette it is sharpened by up to that many
  rounds of Lloyd relaxation: assign every sample to its nearest current
  entry, then move each entry to the rounded centroid of the samples
  assigned to it (the squared-error-minimising position for a fixed
  assignment), so the total squared error is monotone non-increasing across
  rounds and the loop stops early on convergence. An entry that captures no
  samples is left in place. Lloyd's algorithm is textbook k-means (a general
  image-processing technique; the GIF spec only constrains the ≤256-entry /
  index-plane output shape, unchanged). Refinement leaves exact-colour inputs
  (≤ budget distinct colours, where every entry is already its cluster's sole
  member and Lloyd converges immediately) byte-stable, so the lossless
  round-trip path is unaffected; on a structured field it cut total squared
  error materially (5–12 % at a 16-colour budget on prototyped photographic
  data). The default stays `0` so the bare `quantize_*` / `from_rgba_*` entry
  points are byte-identical; callers opt in via
  `QuantizeOptions::palette_refine_iterations(n)`, threaded unchanged through
  `quantize_rgb_with_options` / `quantize_rgba_with_options` /
  `quantize_frames_shared` and the `from_rgba_*_with_options` constructors. 7
  new `quantize` unit tests pin the default-is-zero contract, the
  zero-iterations-is-byte-identical guarantee, exact-colour byte-stability
  under refinement, the measured total-error reduction, per-round monotone
  non-increase, early convergence with a huge iteration count, and the
  end-to-end threading through `quantize_rgb_with_options`. Total `quantize`
  unit tests 30 → 37.

- Population-weighted median-cut box selection. The `quantize` module gains
  a `BoxPriority` enum (`Extent` / `Population`) on `QuantizeOptions`,
  choosing *which* colour box median cut splits next. The historical rule
  (`Extent`, the default) splits the box with the widest single-channel
  colour range regardless of how many pixels fall in it, so a wide-but-sparse
  outlier cluster can claim a disproportionate share of the palette while a
  tightly-packed, heavily-populated region is starved. `Population` splits the
  box maximising `population × longest_extent`, so densely-populated regions
  of colour space earn more entries — a textbook population-weighted
  refinement of median cut (a general image-processing technique; the GIF spec
  only constrains the ≤256-entry / index-plane output shape, unchanged). The
  two rules coincide on uniform-density inputs (every colour appears once) and
  on exact-colour inputs (≤ budget distinct colours, where every box is driven
  to a single colour regardless of order), so the lossless round-trip path
  stays byte-stable; they diverge — with `Population` lowering total
  quantisation error — on population-skewed distributions. The default stays
  `Extent` so the bare `quantize_*` / `from_rgba_*` entry points are
  byte-identical to before; callers opt in via
  `QuantizeOptions::box_priority(BoxPriority::Population)`, which threads
  unchanged through `quantize_rgb_with_options` /
  `quantize_rgba_with_options` / `quantize_frames_shared` and the
  `from_rgba_*_with_options` constructors. `BoxPriority` is re-exported at the
  crate root. 6 new `quantize` unit tests pin the default-is-extent contract,
  the knob-actually-diverges property, the uniform-density and exact-colour
  coincidences, the budget/range invariants under `Population`, and the
  measured total-error reduction on a verified skewed two-cluster input
  (303 239 → 194 672 squared error at a 5-colour budget). Total `quantize`
  unit tests 24 → 30.

- The `encode` fuzz harness now exercises the truecolor quantiser paths.
  Alongside the `AnimationBuilder` → `encode` pipeline it synthesises small
  (≤ 32×32) RGBA frames from the fuzz bytes and drives
  `quantize_rgba_with_options` + `quantize_frames_shared` under both
  `Dither::None` and `Dither::FloydSteinberg`, plus the
  `from_rgba_frame_with_options` / `from_rgba_frames_shared_palette`
  constructors through `encode` → `decode`, asserting in-palette-range
  indices and decoder acceptance. Clears 30 K+ runs crash-free.

- Shared-palette multi-frame quantisation. `quantize::quantize_frames_shared`
  pools every frame's opaque pixels and runs a single median cut over the
  union, returning a `SharedQuantized { palette, frame_indices,
  transparent_index }` whose one palette every frame's §22 index plane
  references. `GifImage::from_rgba_frames_shared_palette` builds the
  animation around it: the shared palette is installed as one §18 Global
  Color Table and no frame carries a §21 Local Color Table, so the encoded
  stream is smaller (one table, not N) and a viewer never re-loads a
  per-frame table between frames. A single §23.c.viii Transparency Index is
  reserved across the whole animation when any frame has transparent
  pixels; `opts.dither` applies per frame against the shared palette. The
  per-frame-LCT `from_rgba_frames` path is unchanged. 5 new `quantize`
  unit tests (empty/length-mismatch errors, union coverage, budget clamp
  across the union, shared transparent slot) + 2
  `tests/quantize_animation.rs` integration tests (one-GCT/no-LCT
  round-trip + compose, and a size comparison proving the shared encode is
  no larger than per-frame LCTs).

- Floyd–Steinberg error-diffusion dithering for the truecolor encode
  path. The `quantize` module gains a `Dither` strategy enum
  (`None` / `FloydSteinberg`) and a `QuantizeOptions { max_colors,
  dither }` bundle, plus `quantize_rgb_with_options` /
  `quantize_rgba_with_options` entry points. Palette *selection* is still
  median cut; the dither only changes the §22 index-plane assignment,
  diffusing each pixel's quantisation error onto its not-yet-visited
  neighbours (7/16 east, 3/16 south-west, 5/16 south, 1/16 south-east) so
  a smooth gradient that would band under a coarse palette breaks into a
  stippled mix of the two nearest entries that averages back to the source
  colour over a small neighbourhood. A general image-processing technique;
  the GIF spec only constrains the ≤256-entry / index-plane output shape,
  which is unchanged. Transparent pixels neither receive nor propagate
  error (they are never displayed). `GifImage::from_rgba_frame_with_options`
  / `from_rgba_frames_with_options` expose the choice at the constructor
  level. The bare `quantize_*` / `from_rgba_*` functions keep the flat
  nearest-entry default, so existing callers are unaffected. 7 new
  `quantize` unit tests (dither-none-equals-plain, in-range indices,
  solid-image no-op, banding broken into a mix, block-averaged error
  reduction on a gradient, transparent-slot exclusion) + 2
  `tests/quantize_animation.rs` integration tests (dithered still and
  dithered animation round-trip + compose/Playback parity).

### Changed

- Quantiser index-plane assignment is now nearest-entry rather than
  box-of-origin. After median cut averages each colour box to one palette
  entry, the `quantize` module maps every sample to its true nearest
  palette entry (squared-Euclidean RGB) instead of keeping the box it was
  partitioned into. A sample near a box boundary can be closer to a
  neighbouring box's average than to its own; the remap removes that
  residual error at no change to the selected palette. Exact-colour inputs
  (≤ budget distinct colours) are unaffected — each colour is still its
  own box average — so the lossless round-trip path is byte-stable. The
  index plane is now provably the per-pixel argmin over the final palette.

### Added

- Truecolor RGBA → GIF encode path. A new `quantize` module reduces
  arbitrary 24-bit RGB to a conformant ≤256-entry §19/§21 colour table +
  §22 index plane using **median cut** (a general, format-independent
  quantiser — the GIF spec only constrains the ≤256-entry/index-plane
  output shape). `quantize::quantize_rgba` folds GIF's lack of per-pixel
  alpha down to the single §23.c.viii Transparency Index (sub-threshold-
  alpha pixels route to one reserved slot returned as
  `Quantized::transparent_index`); `quantize::quantize_rgb` is the
  no-alpha entry point; `quantize::nearest_index` maps a colour to an
  existing palette. Two public `GifImage` constructors layer on top:
  `from_rgba_frame` builds a single-image §18 Logical Screen with a §19
  Global Color Table (attaching a §23 GCE with the reserved transparency
  index when needed, staying GIF87a when fully opaque), and
  `from_rgba_frames` builds a multi-frame animation — each frame
  quantised to its own §21 Local Color Table, each carrying a §23 GCE
  with its §23.c.vii delay + §23.c.iv disposal, and `loop_count`
  threading the NETSCAPE2.0 §26 looping Application Extension. The
  registry `GifEncoder` now uses this path: a fully-opaque ≤256-colour
  frame keeps its exact palette (lossless), a >256-colour or transparent
  frame is quantised instead of rejected (previously the encoder errored
  on any input with more than 256 distinct colours). 24 new tests (11
  `quantize` unit + 8 `image` constructor unit + 3 `registry` unit re-
  pinned/added + 5 `tests/quantize_animation.rs` integration: single
  truecolor still lossless round-trip, high-colour median-cut within the
  §19 limit, multi-frame R→G→B animation compose + lazy-Playback parity,
  animated transparency show-through, and repeated-palette hoist into a
  GCT).

- Non-fatal conformance reporting: `GifImage::conformance_report()`
  walks an in-memory image against the Appendix-B grammar and the
  surrounding §7–§26 field rules and returns a `ConformanceReport` —
  the diagnostic counterpart to `encode`'s fatal validation. It is a
  *superset* of the encoder's checks: alongside the §7 version, §19/§21
  colour-table-size, and §20/§22 indices-length rules `encode` also
  rejects, it surfaces the placement / range / recommendation
  departures the encoder *tolerates* — §20.a images escaping the
  Logical Screen, §18.c.vii Background Color Index past the GCT,
  §22/Appendix-F pixel indices past the active palette (one issue per
  frame, not per pixel), §23.c.viii Transparent Color Index past the
  palette, §25.c.x/xi Plain Text fg/bg indices past the active palette
  (and the no-active-table case), and the §23.e.ii User-Input-without-
  Delay *recommendation*. Each `ConformanceIssue` carries a
  machine-comparable `ConformanceRule`, a `ConformanceSeverity`
  (`Error` for spec *requirements*, `Recommendation` for spec
  *recommendations*), the offending `block_index` (or `None` for a
  Logical-Screen-Descriptor / Global-Color-Table stream-level issue),
  and a spec-cited `detail` string. `ConformanceReport` exposes
  `is_clean()` / `has_errors()` / `errors()` / `recommendations()` /
  `count(severity)` so a strict validator can gate on errors while a
  lint surfaces both tiers. `ConformanceIssue`, `ConformanceReport`,
  `ConformanceRule`, and `ConformanceSeverity` are re-exported at the
  crate root. New `conformance` unit tests pin every rule on hand-built
  images; a new `conformance_report` integration test pins the two
  cross-cutting properties — decoder/builder output reports no errors,
  and the report agrees with `encode` on the rules they share while
  reaching beyond it on placement / range / recommendation departures.
- `GifImage::validate_strict()` hard-gate convenience over the
  diagnostic report: returns `Ok(())` when no `ConformanceSeverity::Error`
  is found (recommendation-level departures tolerated), else
  `Error::InvalidInput` carrying every error issue one-per-line. Because
  the report is a superset of `encode`'s fatal checks,
  `validate_strict().is_ok()` implies `encode` accepts the image but not
  conversely. `Display` impls on `ConformanceSeverity`,
  `ConformanceIssue` (`error [block 2]: §20.a: …`), and
  `ConformanceReport` (one issue per line; `conformant: no issues` when
  clean) make the report log/surface-ready. New unit tests pin the
  Display shapes, the recommendation-tolerant strict pass, and the
  all-errors-collected strict failure; a new `conformance_report`
  integration test gates `validate_strict` end-to-end through decode +
  mutation.

### Changed

- `app_ext::LoopControl::from_application` and
  `AnimextsLoopControl::from_application` now resync past unrecognised
  bytes instead of abandoning the whole block at the first unknown
  sub-block ID. Because the decoder collapses the §15 sub-block
  boundaries into one flat `Application::data` buffer, the parser
  re-frames the payload by scanning for the known *Looping* (`0x01`) and
  *Buffering* (`0x02`) sub-block IDs; the previous "bail on first unknown
  ID" rule silently dropped a *Looping* loop count whenever a sub-block
  this parser does not recognise (e.g. a future NETSCAPE2.0 control or an
  encoder-private hint) preceded it. The scan now advances a single byte
  past anything it cannot frame and keeps looking, so the *Looping* count
  is recovered regardless of sub-block order or interleaved unknown
  sub-blocks. Each field is captured at its first complete occurrence (a
  later stray match cannot overwrite a resolved value), so the typed view
  stays stable and the existing `to_application` round-trips are
  unaffected. New `app_ext` unit tests pin loop-recovery-after-unknown,
  buffer-then-loop ordering, first-occurrence-wins, trailing-unknown, and
  the empty-payload default-view shapes.

### Added

- §25 Plain Text Extension grid-geometry accessors on `PlainText`.
  `grid_columns()` / `grid_rows()` decode the §25.c Text Grid
  Width/Height against the Character Cell Width/Height into whole-cell
  counts (floor; §25.a "fractional cells must be discarded", and `0`
  when the cell dimension is `0`); `grid_cell_count()` is their product.
  `rendered_char_count()` is `min(text.len(), grid_cell_count())` — the
  §25.a "rendered until the end of data is reached or the character grid
  is filled" draw count — with `text_overflows_grid()` and
  `has_empty_cells()` as the over/under-fill edge queries.
  `GifImage::all_plain_texts_fit_grid()` is the stream-level rollup
  confirming no block drops textual data off the bottom/right of its
  grid.
- §26 Application Extension namespace classification. The new
  `app_ext::ApplicationKind` enum classifies an `Application` block by
  its §26.c.iv / §26.c.v identifier + authentication-code key into the
  five recognised ecosystem namespaces (`Netscape`, `Animexts`, `Xmp`,
  `Icc`, `Exif`) or `Unknown`, following each typed view's own matching
  rule (auth-code-sensitive for all but EXIF, which matches on
  identifier only). `ApplicationKind::classify()` / `is_recognized()`
  are the core entry points; `Application::kind()` /
  `Application::is_recognized()` are the per-block shorthands. Stream
  rollups on `GifImage`: `application_kinds()` pairs every §26 block
  with its classification in source order,
  `unrecognized_application_extensions()` filters to the vendor-private
  (`Unknown`) blocks a re-encoding pipeline must preserve verbatim, and
  `find_application(identifier, auth_code)` is the general full-key
  lookup (distinct from the EXIF identifier-only `exif()` and the typed
  `loop_count()` / `xmp_packet()` / `icc_profile()` views). Classification
  is by namespace, not payload, so a NETSCAPE2.0 block with no recognised
  sub-block still classifies `Netscape`. New `app_ext` unit tests pin
  every-known-namespace, wrong-auth-code → `Unknown`, namespace-not-payload;
  a new `app_ext_roundtrip` integration test confirms classification +
  lookup survive encode → decode.
- §12 "Blocks, Extensions and Scope" classification + §11 palette-loader
  recognition. `Block::class()` returns the §12 `BlockClass`
  (`GraphicRendering` for §20 Image / §25 Plain Text, `SpecialPurpose`
  for §24 Comment / §26 Application; `Control` modelled for completeness
  — Header / §18 LSD / §23 GCE / §27 Trailer are structural fields or
  attached, never free-standing `Block`s). `Block::is_graphic_rendering()`
  and `is_special_purpose()` are the boolean forms;
  `GifImage::graphic_rendering_block_count()` (§20 + §25) and
  `special_purpose_block_count()` (§24 + §26) are the stream-level
  rollups, partitioning the block list exactly (no §12 Control block is
  ever a list entry). `GifImage::is_palette_loader_stream()` recognises
  the §11 "About Color Tables" table-install shape — a §18 Global Color
  Table present with no graphic-rendering block (§12-transparent Comment
  / Application blocks do not disqualify it), the "Header, Logical Screen
  Descriptor, a Global Color Table and the GIF Trailer" stream §11
  describes for loading a decoder with a palette ahead of subsequent
  tableless Data Streams. `BlockClass` is re-exported at the crate root.
  New `image` unit tests pin the §12 taxonomy, the rollup partition, and
  the §11 loader recognition (GCT-only, GCT+metadata-only,
  image/plain-text disqualification, no-GCT negative).

- `fuzz/fuzz_targets/lzw.rs` — dedicated Appendix F LZW codec fuzz
  harness (round 318, depth-mode fuzz). The decoder-facing harnesses
  (`decode`, `decode_panic_free`, `decode_lenient_panic_free`,
  `roundtrip`) reach `lzw::decode` only *through* the §17/§18/§20
  container parser, which constrains `min_code_size` to the §22.c.i
  byte, the compressed bytes to re-assembled §15 sub-blocks, and
  `expected_pixels` to exactly the Image Descriptor's `width × height`.
  This harness drives `lzw::decode` / `lzw::encode` directly with
  fuzzer-controlled parameters: the full `u8` `min_code_size` range
  (out-of-[2,8] values must `Err`, never panic on the
  `1 << min_code_size` shift), a 32-bit `expected_pixels` selector (a
  value near `u32::MAX` against a tiny payload forces the
  `expected_pixels.min(src.len() × MAX_TABLE_SIZE)` allocation clamp),
  and an arbitrary compressed bitstream. Surfaces §F.4 code-width
  growth on encoder-impossible code sequences, the KwKwK first-code /
  uninitialised-prefix branch, the over-dictionary (`code > next_code`)
  rejection, §F.1 Clear / §F.2 EOI at arbitrary positions, the
  no-EOI-before-end `Err`, and the deferred-clear 4096-entry saturation
  regime. Also asserts `lzw::decode(lzw::encode(x)) == x` on every
  index buffer the encoder accepts and that `LzwEncoder::encode_frame`
  is byte-identical to the free `lzw::encode`. Six tracked seeds in
  `fuzz/seed_corpus/lzw/` (two well-formed mcs=2 streams from the
  `lzw::decode` unit fixtures + four adversarial parameter perturbations)
  anchor each path; regenerable via `tools/seedgen.py`. Cleared 437K
  runs in 46 s with zero finds.

- `GifImage::blocks_indefinitely_for_user_input()` +
  `GraphicControl::waits_for_user_input_indefinitely()` — surface the
  §23.e.ii "wait for user input indefinitely" corner. Per §23.e.ii, when
  the §23.c.v User Input Flag is set with no §23.c.vii Delay Time
  (`delay_centis == 0`), "the decoder should wait for user input
  indefinitely" — an unbounded wait that a purely time-driven playback
  loop cannot serve. The per-GCE predicate flags exactly that pair; the
  stream-level any-block query is a strictly stronger condition than
  `requires_user_input()` (a stream can require user input yet never
  block indefinitely if every user-input GCE also carries a non-zero
  Delay Time, which §23.c.vii makes a bounded "user input *or* delay
  expiry, whichever first" wait). When the new query is `true`,
  `total_play_duration()` cannot bound the run and a renderer must be
  input-aware. Round 315.

- `encode_with_options()` + `EncodeOptions` + `LzwStrategy` — the
  top-level encoder now exposes the Appendix-F table-full strategy as a
  caller-selectable knob. `EncodeOptions { lzw_strategy }` chooses
  between `LzwStrategy::DeferredClear` (the byte-stable historical
  default: freeze the full 4096-entry dictionary and keep emitting 12-bit
  codes against it to end-of-image) and `LzwStrategy::ClearOnFull`
  (emit a Clear and rebuild the dictionary the instant the table fills,
  so it re-adapts to later content). Before this, the size-minimising
  `ClearOnFull` path added in round 299 was only reachable on the raw
  `lzw::encode_with_clear_on_full` free function — never through the GIF
  encoder; now every §20 Image frame's LZW stream routes through the
  selected strategy. `encode(image)` is unchanged and equals
  `encode_with_options(image, EncodeOptions::default())` byte-for-byte.
  Both strategies decode to identical pixels (`lzw::decode` honours a
  mid-stream §F.1 Clear) and emit byte-identical streams for any frame
  whose dictionary never reaches the 4096-entry ceiling — the choice
  only changes the bytes for table-filling frames, where `ClearOnFull`
  is strictly smaller on a regime-changing raster (pinned in
  `encoder` unit tests on a 192×192 two-regime fixture). Round 305.

- `lzw::encode_with_clear_on_full()` — an opt-in companion to
  `lzw::encode` implementing the *clear-on-full* table strategy from
  Appendix F's cover sheet. Where `lzw::encode` follows the *deferred
  clear* rule (freeze the 4096-entry dictionary at its maximum size and
  keep emitting 12-bit codes against it until end-of-image), this
  function emits a Clear code (value `2^min_code_size`, written at the
  current 12-bit width) and rebuilds the dictionary from the §F.3
  initial state the instant the table fills. The frozen-table path stops
  learning new patterns past the 4096-entry point, so on a large raster
  whose later content differs from its early content it codes that
  content against a dictionary tuned to the wrong regime; re-adapting
  typically yields a smaller stream. Both functions decode to identical
  pixels — `decode` already honours a mid-stream Clear (§F.1 "reset
  table state") — and emit byte-identical output for any raster that
  never fills the table, so the existing `encode` output stays
  byte-stable and this is purely an additive encoder size/speed
  trade-off. New lzw unit tests pin: multi-fill round-trip correctness
  through `decode`, byte-identity with `encode` below the table-full
  ceiling, a regime-change input where the re-adapting path is ~3.7 %
  smaller (166 077 → 159 854 B), and the shared empty-raster /
  out-of-palette / out-of-range-`min_code_size` reject paths. Round 299.

- `GifImage::all_blocks_fit_screen()` / `out_of_bounds_block_count()` —
  read-only §20.a / §25.a validation accessors. The spec makes "each
  image must fit within the boundaries of the Logical Screen" a hard
  requirement (not a recommendation), and `compose()` / `Playback`
  already reject an escaping placement with an error. These accessors
  surface the same check up front without rendering: `all_blocks_fit_
  screen()` is `true` when every §20 Image and §25 Plain Text grid's
  right edge (`left + width`) is within the §18.b Logical Screen Width
  and its bottom edge (`top + height`) within the Logical Screen
  Height; `out_of_bounds_block_count()` is the complementary count of
  escaping graphic-rendering blocks (zero exactly when the boolean is
  `true`). Edge sums widen to `u32` so a placement at the 65 535
  coordinate ceiling cannot wrap. §24 Comment / §26 Application
  Extensions have no placement and never contribute; a stream with no
  graphic-rendering block conforms vacuously.

- `GifImage::optimize_frame_rects()` — encoder-side inter-frame rect
  optimisation, the §20-placement companion to
  `optimize_color_tables()`. Re-runs the §23 disposal-method state
  machine over the block list and crops every §20 Image frame to the
  bounding rectangle of the pixels it actually changes on the composed
  logical screen: §20.c.ii–v give each Image its own `(left, top,
  width, height)` placement, so pixels outside the rectangle are
  simply never overwritten and the prior canvas shows through.
  Shrinks the §22 pixel payload (and the Appendix F LZW stream with
  it) while keeping `compose()` / `Playback` output byte-identical.
  Eligibility follows §23.c.iv: disposal values 0/1 (no disposal / do
  not dispose) are rect-independent and croppable; value 3 (restore to
  previous) is also safe — the pixels a cropped frame no longer
  overwrites already equal the pre-render canvas the disposal
  restores; value 2 (restore to background) is never cropped because
  "the area used by the graphic must be restored to the background
  color" and shrinking the rect would shrink the cleared region.
  §23.c.viii transparent pixels ("the corresponding pixel of the
  display device is not modified") and pixels re-drawing the colour
  already on the canvas count as unchanged; an exact-duplicate frame
  shrinks to a 1×1 rect at its original top-left (§20 has no zero-area
  image). Plan-then-apply: a stream that doesn't compose (placement
  escaping the §18 screen, missing palette, out-of-range index) is
  left completely unmodified, and the pass is idempotent (second call
  returns `0`). New `tests/optimize_frame_rects.rs` (8 tests) pins the
  changed-patch crop + encoded-size win + re-decode round-trip, the
  duplicate-frame 1×1 crop, the RestoreBackground exclusion, the
  RestorePrevious crop, the transparent-overlay opaque-bbox crop, §25
  Plain Text blocks participating in the state machine but never being
  modified, the non-composing-stream no-op, and a 24-seed randomized
  compose-equivalence + idempotency + size-monotonicity property. The
  end-to-end `decode` fuzz harness now *asserts* `compose(before) ==
  compose(after)` through `optimize_frame_rects` on every decodable
  input (219 k executions in 60 s locally, crash-free). Round 280.
- `GifImage::frame_transparent_indices()`, `transparent_index_count()`,
  `uses_transparent_index()`, and `all_frames_transparent()` —
  stream-level §23.c.viii Transparent Index roll-up, the
  transparent-index-side companion to the §23.c.iv Disposal Method
  family from round 266. `frame_transparent_indices()` yields the
  `Option<u8>` Transparent Index per graphic-rendering block (§20 Image
  **and** §25 Plain Text — both carry a §23-attachable GCE per §23.d)
  in source order; a block whose GCE leaves the §23.c.vi Transparency
  Flag clear (value `0`, "Transparent Index is not given") or carries
  no GCE at all contributes `None`, exactly the "no transparency for
  this block" case since §23.c.viii makes the index "present if and
  only if the Transparency Flag is set to 1".
  `transparent_index_count()` is the count of blocks that *do* give an
  index — `count == frame_count()` flags a stream where every frame
  reserves a transparent slot, a strict mid-range value flags a mixed
  stream. `uses_transparent_index(index)` is the per-slot any-block
  query (§21.a precedence: the index addresses the active table, LCT
  superseding GCT) so a palette-optimisation pass can check whether a
  slot is ever treated as transparent before reclaiming it.
  `all_frames_transparent()` is the every-block form, vacuously `true`
  for a metadata-only stream, matching the shape of
  `all_frames_use_disposal()` / `all_frames_interlaced()`. §24 Comment
  / §26 Application metadata blocks produce no rendered output and carry
  no Transparent Index; they are skipped, matching the
  `frame_delays()` / `frame_disposals()` / `has_transparency()` spine.
  Four new unit tests pin the source-order spine across §20 + §25
  blocks (no-GCE and flag-clear both mapping to `None`), the
  count-only-flagged mapping, the specific-slot match vs the opaque
  miss, the every-block / vacuously-true semantics, and the
  has_transparency / count cross-check. Total unit tests 215 → 219.
  Round 273.
- `GifImage::frame_disposals()`, `requires_canvas_snapshot()`,
  `uses_disposal()`, and `all_frames_use_disposal()` — stream-level
  §23.c.iv Disposal Method roll-up. `frame_disposals()` yields the
  `DisposalMethod` per graphic-rendering block (§20 Image **and** §25
  Plain Text — both carry §23-attachable Disposal Method per §23.d)
  in source order; a block with no attached GCE contributes
  `DisposalMethod::None` per §23.c.iv value `0` "No disposal specified"
  (the spec's "decoder is not required to take any action" default).
  `requires_canvas_snapshot()` is `true` when any block selects the
  §23.c.iv `RestorePrevious` (`3`) mode — the §23.e.i mode that
  "imposes severe demands on the decoder to store the section of the
  graphic that needs to be saved" — so a renderer can skip
  pre-allocating the snapshot buffer for streams that never use it
  rather than walking every frame's `GraphicControl::disposal`.
  `uses_disposal(method)` and `all_frames_use_disposal(method)` are
  the any-block / every-block queries; both treat the no-GCE case as
  `DisposalMethod::None`, and the every-block form is vacuously `true`
  for a zero-graphic-rendering-block stream, matching the shape of
  `all_frames_interlaced()` and `all_frames_palettes_sorted()`. §24
  Comment / §26 Application metadata blocks produce no rendered output
  and so carry no Disposal Method; they are skipped, matching the
  spine shared with `frame_delays()` / `has_transparency()` /
  `requires_user_input()`. Five new unit tests pin the source-order
  spine across §20 + §25 blocks, the no-GCE-counts-as-None mapping, the
  RestorePrevious-anywhere `requires_canvas_snapshot` semantics, the
  any-block / every-block / vacuously-true forms, and the
  `frame_disposals` vs `frames_with_graphic_control` cross-check.
  Total unit tests 210 → 215. Round 266.
- `Frame::local_color_table_size_field()` and
  `Frame::local_color_table_entry_count()` — typed accessors for the
  §20.c.ix "Size of Local Color Table" 3-bit field and its `2^(N+1)`
  on-disk entry count. Per §20.c.ix the field stores the smallest `N`
  in `0..=7` such that `2^(N+1)` is ≥ the LCT entry count; the §21 LCT
  then carries `3 × 2^(N+1)` bytes on disk. A 2-entry LCT encodes as
  `0`; a 256-entry LCT pins the field at `7`; mid-range counts round
  up — a 5-entry LCT slots into the 8-entry slot and encodes as `2`,
  matching the §18.c.vi rounding the encoder already applies. Both
  accessors return `None` when no LCT is attached (§20.c.vi flag clear,
  §20.c.ix undefined) so a caller never confuses the "absent LCT" case
  with a real "2-entry LCT" (encoded field `0`). Paired stream-level
  rollups: `GifImage::frames_with_local_color_table_size()` and
  `GifImage::frames_with_local_color_table_entry_count()` iterate every
  §20 Image block paired with its §20.c.ix field value / on-disk entry
  count in source order; `GifImage::max_local_color_table_size_field()`
  returns the largest §20.c.ix field across every LCT-carrying §20
  Image (`None` when no §20 frame attaches an LCT), so a decoder
  allocating a reusable scratch LCT buffer can size it once up front at
  `2^(max + 1)` entries rather than re-allocating per-frame. Only
  `Block::Image` entries contribute (§24 Comment / §25 Plain Text / §26
  Application carry no §20.c.ix at all). Nine new unit tests pin the
  round-up table across the full `1..=256` palette range, the
  None-without-LCT contract, the source-order pairing, the largest
  pick, non-image-block skipping, and the round-trip
  `entry_count == 1 << (size_field + 1)` consistency. Total unit tests
  201 → 210. Round 249.
- `GifImage::interlaced_frame_count()`, `has_interlaced_frames()`, and
  `all_frames_interlaced()` — stream-level §20.c.vii Interlace Flag
  queries. Counterpart to the §18.c.v / §20.c.viii Sort Flag accessors
  from round 246. Per §20.c.vii the Interlace Flag is a per-image
  property (a single stream may mix interlaced and progressive
  frames); the decoder already presents every frame de-interlaced into
  a row-major raster regardless, but `Frame::interlaced` preserves the
  on-disk flag for round-trip. The three new stream-level accessors
  roll that bit up so a renderer that wants to know whether the stream
  relies on the Appendix E four-pass row reordering — for example, to
  enable progressive-display of partial decoded data — can gate on a
  single query rather than walking every `Frame::interlaced`. Only
  `Block::Image` entries contribute (§24 Comment / §25 Plain Text /
  §26 Application have no Interlace Flag at all);
  `all_frames_interlaced()` is vacuously `true` for a zero-frame
  stream per `Iterator::all`'s empty-input contract, matching
  `all_frames_palettes_sorted()`'s shape. Nine new unit tests pin the
  counts-image-only / metadata-only-stream / all-progressive /
  any-interlaced / vacuous-all / mixed-progressive-interlaced /
  skip-Comment-and-PlainText-blocks semantics. Total unit tests
  191 → 200. Round 247.
- `GifImage::plain_texts()` — stream-level typed iterator yielding each
  §25 Plain Text Extension paired with its attached §23 Graphic Control
  Extension (`(&PlainText, Option<GraphicControl>)`) in source order.
  The §25 companion to `frames_with_graphic_control()`: where that
  accessor surfaces the §20 Image side of the §23.d "this block can
  modify the Image Descriptor Block and the Plain Text Extension"
  attachment, `plain_texts()` surfaces the §25 side, so callers walking
  "every Plain Text block and the GCE that controls it" don't have to
  re-derive the §23 → §25 pairing from `GifImage::blocks`. The shared
  timing / rendering-flag spine (`frame_delays()` /
  `has_transparency()` / `requires_user_input()`) already walks both
  §20 and §25 graphic-rendering blocks together; the new accessor is
  the §25-only typed entry point. Paired with two §25.e recommendation
  queries: `plain_texts_are_printable()` reports whether every payload
  byte of every §25 block sits in §25.e's recommended `0x20..=0xF7`
  range (anything outside would be substituted with a Space by a §25.e
  conforming renderer); `plain_texts_grid_fits_cells()` reports
  whether every §25.c text grid is an integer number of character
  cells across and down (`width % cell_width == 0` and
  `height % cell_height == 0`, with a zero cell dimension treated as
  non-conforming since it collapses the §25 grid layout entirely) so
  no glyph would be silently cropped at the right or bottom edge.
  Both queries treat §25.e as a *recommendation* — the encoder itself
  never enforces it — so a strict authoring pipeline can gate emission
  on them while the decoder continues to accept conforming and
  non-conforming streams alike. Ten new unit tests pin the
  pairing-with-GCE / zero-PlainText / printable-edge-0x20-0xF7 /
  below-range-0x1F / above-range-0xF8 / vacuous-printable / integer-
  cell-fit / fractional-width / fractional-height / zero-cell-dim /
  vacuous-grid-fit / GCE-pairing-matches-`frame_delays` semantics.
  Total unit tests 181 → 191. Round 236.
- `lzw::LzwEncoder` reusable-state encoder. Holds the Appendix F
  `(prefix_code, next_byte) → code` dictionary across many
  `encode_frame` calls so the ~2 MiB zero-init lands once at
  construction instead of once per frame. The per-frame reset walks
  an explicit `touched_keys` log (≤ 4094 entries; bounded by
  `MAX_TABLE_SIZE - first_entry`) and clears just the slots that
  were written rather than memsetting the whole table. Output is
  byte-identical to the stateless `lzw::encode` free function — same
  Clear emission, same width-bump rule, same EOI emission — pinned
  by `lzw_encoder_matches_free_function_byte_for_byte` over the
  spec corners (empty raster, hand-derived 4-colour fixture, 8-bit
  table-overflow stress, KwKwK monotone run, 16-colour width-bump
  stairstep). Four further unit tests pin the reset-between-frames
  state hygiene (`lzw_encoder_resets_dictionary_between_frames`),
  the error-path reset that keeps a hostile input from corrupting
  subsequent frames (`lzw_encoder_recovers_dictionary_after_error`),
  the saturated-then-tiny-frame transition through the deferred-
  clear regime (`lzw_encoder_resets_after_dictionary_overflow`),
  and the `Default` equivalence (`lzw_encoder_default_matches_new`).
  A dedicated `bench_lzw_encoder_reuse_anim_100x_64x64` Criterion
  scenario threads 100 frames through a single `LzwEncoder` and
  measures ~1.37 ms / 285 MiB/s versus ~2.44 ms / 160 MiB/s for the
  free-function path — a ~44 % wall-time drop on the call-out
  scenario `BENCHMARKS.md` flagged after round 194 as "useful
  baseline for any future amortise-the-encode-dictionary-across-
  frames optimisation". The free function path is unchanged
  (within noise of the round-194 baseline on `16x16` / `256x256` /
  `1024x1024` / `anim/100x_64x64`). LZW unit tests 13 → 18.
  Round 230.
- `GifImage::has_sorted_global_palette()` /
  `GifImage::frames_with_sorted_palette()` /
  `GifImage::all_frames_palettes_sorted()` — three accessors over the
  §18.c.v Global Color Table Sort Flag and the §20.c.viii Local Color
  Table Sort Flag. Both spec sections define the Sort Flag identically
  ("Ordered by decreasing importance, most important color first") so
  that a palette-display-constrained decoder "may use an initial
  segment of the table to render the graphic." The decoder already
  parsed the flag into [`GifImage::global_palette_sorted`] /
  [`Frame::palette_sorted`]; these accessors surface it at the
  semantic level a renderer cares about — *is this active palette
  truncatable in place?* `has_sorted_global_palette()` is the
  GCT-level query, conservative on §18.c.iii (returns `false` when no
  GCT is attached, since §18.c.v is undefined in that case).
  `frames_with_sorted_palette()` is the per-frame iterator: yields
  `(&Frame, Option<&[Rgb]>, bool)` following the same §21.a precedence
  as `frames_with_palette()` (LCT supersedes GCT for both the palette
  *and* its Sort Flag), and reports `(_, None, false)` for the §13 /
  §21 no-active-table fallback. `all_frames_palettes_sorted()`
  short-circuits the stream-level question in a single query (vacuous
  `true` for a zero-frame stream; `false` the moment any active palette
  is missing or has its Sort Flag clear). Thirteen new unit tests pin
  the GCT-present-and-sorted, no-GCT-with-flag-set, GCT-absent,
  LCT-supersedes-GCT-sort, GCT-fallback, no-active-table,
  LCT-clear-overrides-sorted-GCT, non-Image-block skip, mixed-LCT-GCT
  all-sorted, single-unsorted-flip, zero-frame-vacuous,
  no-active-palette-flips-false, and frame-handle-extends-
  `frames_with_palette` semantics. Total unit tests 163 → 176. Round
  224.
- `GifImage::frames_with_graphic_control()` — §23-side companion to
  the existing `frames_with_palette()` accessor. Yields each §20 Image
  Descriptor block paired with its attached §23 Graphic Control
  Extension (`Option<GraphicControl>`; `None` when no GCE preceded the
  image per §23.a "at most one Graphic Control Extension may precede
  a graphic rendering block"), in source order. Lets callers walk
  "every image and the GCE that controls it" without re-deriving the
  §23 → §20 attachment from `GifImage::blocks` themselves. Mirrors the
  §20-only shape of `frames_with_palette()` so the two accessors
  compose naturally; §25 Plain Text blocks remain reachable via the
  shared timing / rendering-flag spine (`frame_delays()` /
  `has_transparency()` / `requires_user_input()`). Six new unit tests
  pin the no-GCE / attached-GCE / per-frame-independence / non-image-
  block-skipping / `*const Frame`-handle-matches-`frames()` /
  delay-matches-`frame_delays()` semantics. Total unit tests 157 →
  163. Round 218.
- `tests/compose_disposal.rs` per-frame compositor edge-case sweep —
  the prior file covered each §23.c.iv disposal value (0–3) with one
  canonical non-overlapping fixture (4 tests). This sweep adds 7
  targeted scenarios for behaviour §23 leaves implicit:
  transparent-index (§23.c.viii) show-through, restore-to-background
  with no §18 Global Color Table (falls back to fully transparent
  black per §18.c.iii), restore-to-background only clearing the
  disposing frame's own rect rather than the entire prior-frame
  footprint, restore-to-previous capturing show-through state in its
  snapshot (not a pristine pre-everything canvas), nested
  RestorePrevious chains where each frame's pre-render snapshot is
  independent, restore-to-background on a full-screen frame wiping
  the whole canvas, and the implicit
  `ComposedFrame::delay_centis`-reports-the-disposing-frame's-own-delay
  contract (defaulting to 0 when no §23 GCE is attached). Compositor
  test count 4 → 11. Round 213.
- `GifImage::color_resolution_bits()` / `GifImage::original_palette_color_count()`
  / `GifImage::frame_count()` — three direct accessors over Logical Screen
  Descriptor §18 fields. `color_resolution_bits()` adds 1 to the §18.c.iv raw
  3-bit field (per §18.c.iv's "Number of bits per primary color available to
  the original image, minus 1") returning `1..=8`;
  `original_palette_color_count()` is the derived `2^(3 × bits)` source-palette
  colour count (`8..=16_777_216`), letting a renderer pick a display mode
  against the source palette's *richness*, not the per-frame palette
  truncation. `frame_count()` returns the number of §20 Image blocks (§24
  Comment / §25 Plain Text / §26 Application Extensions excluded) for the
  common "how many images" call site without forcing the caller to count the
  `frames()` iterator. Five new unit tests pin the bits-per-primary range,
  high-bit masking, the eight-row §18.c.iv colour-count table, image-block-only
  counting against a mixed block list, and the metadata-only zero case. Total
  unit tests 152 → 157. Round 207.
- `fuzz/fuzz_targets/plain_text.rs` dedicated §25 Plain Text Extension
  `cargo-fuzz` harness — synthesises `Block::PlainText` blocks (with
  optional §23 GCE attachment) directly via the in-process API,
  drives `encode` → `decode` (strict + lenient + cover-frame) →
  `compose` → `Playback` on the result, and asserts panic-freedom
  across §25.c.viii/ix `cell_width = 0`, §25.c.x/xi out-of-palette
  fg/bg-index clamping, multi-sub-block §15 text payload splitting,
  §25.e font fallback on non-ASCII bytes, and the §23.f.i snapshot/
  revert path when a `RestorePrevious` GCE is attached to a Plain
  Text block. Verified clean over 200 000 iterations seeded from
  three §25-walking seed inputs (round 200).
- `benches/lzw.rs` Criterion harness exercising the Appendix F LZW
  codec pair in isolation across four sizes (16×16 / 256×256 /
  1024×1024 / 100×(64×64)); baseline numbers + matrix recorded in
  `BENCHMARKS.md` (round 194).

### Fixed

- §23.d / §23.c.viii — a §23 Graphic Control Extension attached to a
  §25 Plain Text block now applies its Transparency Index to plain-text
  rendering, where previously it was ignored. §23.d states the GCE "can
  modify ... the Plain Text Extension", and §23.c.viii says a pixel
  whose index equals the Transparency Index "is not modified" on the
  display device. A plain-text cell foreground or background pixel
  whose Global-Color-Table index matches the transparency index is now
  skipped (the prior canvas shows through) in `compose()`, the lazy
  `Playback` iterator, and the `optimize_frame_rects()` crop-planning
  walk — matching how §20 image transparency already behaved. Four new
  unit tests (transparent background / transparent foreground /
  non-matching-index opaque, plus an eager-vs-lazy parity check) pin
  the three cases. Round 289.

## [0.0.11](https://github.com/OxideAV/oxideav-gif/compare/v0.0.10...v0.0.11) - 2026-05-29

### Other

- GifImage::has_transparency / requires_user_input §23 flag queries
- GifImage::frames_with_palette §21 active-table iterator
- GifImage::background_color accessor for §18.c.vii resolution
- tracked spec-derived seed corpus for the daily cargo-fuzz harnesses
- fix divide-by-zero in encode harness background-index reduction
- pin reproducible builds + verified zero-crash baseline (round 134)
- criterion harnesses + encoder fuzz target (round 129)
- fuzz/decode end-to-end harness + LZW pre-alloc DoS fix
- AnimationBuilder fluent encode-side animation assembler
- animation-timing accessors on GifImage
- Add §18.c.viii Pixel Aspect Ratio accessors on GifImage
- Round 89: §24 Comment Extension accessors on GifImage
- Enforce §7 Required Version on encode + add version-upgrade helper
- Add Plain Text rendering, ANIMEXTS1.0 view, and lenient decoder
- Add EXIF, GCT/LCT optimisation, cover-frame fast-path, LZW end-of-input fix
- Add lazy playback iterator with NETSCAPE2.0 loop-count semantics
- Add structured parsing for ecosystem GIF Application Extensions
- restore oxideav_core::register! macro (workspace registry contract)
- Add multi-frame compositor implementing GIF89a §23 disposal-method semantics
- Initial implementation of GIF87a / GIF89a codec
- Initial commit (clean-room rebuild — round 2)

### Added
- `GifImage::has_transparency()` / `GifImage::requires_user_input()` —
  stream-level boolean queries over the §23 Graphic Control Extension
  rendering flags. `has_transparency()` is true iff some
  graphic-rendering block (§20 Image **or** §25 Plain Text) carries a
  GCE with the §23.c.vi Transparency Flag set (a §23.c.viii Transparent
  Index given) — a renderer deciding whether to allocate an alpha
  channel can gate on this rather than walking every frame's
  `transparent_index`. `requires_user_input()` is true iff some GCE sets
  the §23.c.v User Input Flag, telling an interactive viewer whether it
  needs an input-aware playback loop at all. Both return `false` for a
  GCE-less still (every GIF87a) and for streams whose GCEs leave the
  flag clear. The two accessors plus `frame_delays()` now share a
  private `graphic_rendering_controls()` iterator (the §23.d
  "graphic-rendering block" spine, skipping §24 Comment / §26
  Application blocks that carry no GCE). Two new unit tests pin the
  no-GCE / flag-clear / flag-set / Plain-Text-block cases; total unit
  tests 150 → 152. Round 188.
- `GifImage::frames_with_palette()` — iterator that yields each
  image-bearing block paired with the colour table the decoder
  should render it against, applying the §21.a precedence rule
  ("If present, this color table temporarily becomes the active
  color table and the following image should be processed using
  it"): a frame's Local Color Table supersedes the §18 Global
  Color Table; when the LCT flag is clear the GCT applies; when
  neither is present the second tuple element is `None` (the §13
  / §21 fallback "a Data Stream which does not contain either a
  Global Color Table or a Local Color Table"). The yielded slice
  borrows from `self` so callers walking frames + palette together
  do not need to clone the palette or hand-roll the precedence
  lookup. Five new unit tests pin GCT-fallback / LCT-precedence /
  no-table / non-Image-block-skipping / `*const Frame`-handle-
  matches-`frames()` semantics; total unit tests 145 → 150. Round
  181.
- `GifImage::background_color` / `GifImage::background_color_rgba` —
  public accessors that resolve the §18.c.vii Background Color Index
  against the §18.c.ii Global Color Table. `background_color` returns
  `Option<Rgb>` (`None` when no Global Color Table is attached or when
  `background_index` falls past the end of the GCT — the conservative
  reading of §18.c.vii's "should be ignored" clause); the `_rgba`
  variant is the alpha-extended `[u8; 4]` form (`[r, g, b, 0xFF]` or
  fully-transparent black) used by the §23 dispose-to-background
  canvas clear. Consolidates the two existing private resolvers
  (`compose::compose`'s inline `match` and `playback::compute_background_rgba`)
  into one §18.c.vii implementation that the eager `compose` path and
  the lazy `Playback` iterator both call through. Round 175.
- `fuzz/seed_corpus/{decode,decode_panic_free,decode_lenient_panic_free}/` —
  tracked, audit-grade seed inputs for the daily cargo-fuzz harnesses
  (round 153). Five payloads per target: the 1×1 GIF87a minimal and
  2×2 GIF89a + GCE fixtures (byte-for-byte copies of the spec walks
  in `tests/spec_fixtures.rs`), plus three malformed inputs that
  hit the spec's classic problem areas — truncated §27 trailer
  (EOF on trailer state machine), §22.c.i LZW min-code-size = 12
  (illegal per Appendix F's 12-bit code-width clamp), and a §26
  Application Extension whose sub-block length byte claims 0x42
  follow-on bytes when only 3 exist before the §16 terminator. The
  `fuzz/corpus/` flywheel stays gitignored; the seed corpus is a
  separate tracked tree under `fuzz/seed_corpus/<target>/` so a fresh
  clone can `cp -n fuzz/seed_corpus/<target>/* fuzz/corpus/<target>/`
  before invoking `cargo fuzz run`. Verified locally: each well-formed
  seed decodes via both `decode()` and `decode_lenient()`; each
  malformed seed surfaces `Err(_)` on `decode()` (no panic) and a
  recovered `Ok(_)` on `decode_lenient()` (no panic). See
  `fuzz/seed_corpus/README.md` for the seed inventory.
- `tools/seedgen.py` — reproducible Python generator for the
  `fuzz/seed_corpus/` payloads. Pure-Python (no external deps), no
  GIF library invoked; each seed is a literal walk of the GIF89a
  spec sections it exercises. Idempotent — re-running on a populated
  tree only writes files whose SHA-1 isn't already on disk.
- `benches/decode.rs`, `benches/encode.rs`, `benches/roundtrip.rs` —
  Criterion bench harnesses for the decode / encode / build → encode →
  decode hot paths. Mirrors the per-crate shape that `oxideav-cinepak`,
  `oxideav-tta`, `oxideav-magicyuv`, `oxideav-h264`, `oxideav-pixfmt`
  already track so future LZW / sub-block / disposal-state-machine
  optimisation rounds can A/B against the round-129 baseline. 14 bench
  scenarios across the three files; each synthesises its inputs on the
  fly via `AnimationBuilder` + `encode`, no committed fixture files.
  Run with `cargo bench -p oxideav-gif --bench <name>`.
- `fuzz/fuzz_targets/encode.rs` — encode-side end-to-end cargo-fuzz
  harness, sibling to the decode-side `fuzz/fuzz_targets/decode.rs`
  from r126. Builds a `GifImage` out of arbitrary fuzz bytes via
  `AnimationBuilder` (rect placement, palette size, frame count, loop
  behaviour all derived from the input), then runs
  `encode` → `decode` → `decode_lenient` → `decode_first_frame` →
  `compose` → `Playback::frames` / `looping_frames` on the result.
  Reaches builder-only encoder configurations (mismatched-palette-size
  frames, sub-screen frames at non-zero origins, ANIMEXTS / NETSCAPE
  loop blocks, multi-frame disposal sequences) that the
  decoder-output-only fuzzer can't construct. Bounds canvas at
  `screen_w × screen_h ≤ 1 Mpx` (256 × 256 cap) and frame count at
  `MAX_FUZZ_FRAMES = 16` to keep fuzzer RSS bounded.

### Fixed
- `fuzz/fuzz_targets/encode.rs` background-index reduction no longer
  divides by zero. The cap `palette_size.min(256) as u8` wrapped the
  maximum legal palette size (256) to `0u8`, so `data[5] % 0` panicked
  whenever the fuzzer picked `palette_size == 256` — a harness bug, not
  a `src/` bug, surfaced by the daily scheduled `Fuzz` run. The modulus
  is now computed in `u16` (`palette_size.min(256)`, always `1..=256`)
  before the index is narrowed back to `u8`, keeping the result a valid
  `< palette_size` background index. 60 s re-run of all five targets is
  crash-free.
- LZW decoder no longer pre-allocates `width × height` bytes from the
  §20.c Image Descriptor before reading any compressed bytes. A hostile
  65535 × 65535 declaration used to trick `Vec::with_capacity` into
  reserving ~4 GiB and aborting the process — a trivial decode-side DoS
  reachable from any GIF parser. The up-front reservation is now
  clamped to `compressed_bytes_len * MAX_TABLE_SIZE` (a generous-but-
  bounded ceiling on legitimate LZW expansion), regression-tested in
  `lzw::tests::decode_caps_upfront_allocation_by_input_length`.

### Added
- `fuzz/fuzz_targets/decode.rs` — end-to-end decode-side cargo-fuzz
  harness that exercises every spec-classic problem area (LZW code
  table growth, §23 Graphic Control / §26 Application Extension
  nesting, §15 sub-block chains, §23.c.iv frame-disposal arithmetic,
  §19/§21/§23.c.viii palette + transparency handling, NETSCAPE2.0
  loop-count) through one input. Caps downstream work at
  `screen_width × screen_height ≤ 1 Mpx` and `MAX_PLAYBACK_FRAMES = 64`
  to keep fuzzer RSS bounded; surfaced the LZW decode-side OOM above
  on its first multi-minute run.
- `builder::AnimationBuilder` — fluent encode-side assembler for an
  animated `GifImage`. `AnimationBuilder::new(width, height, palette)`
  targets a §18 Logical Screen sharing one Global Color Table;
  `add_full_frame(indices, delay_centis, disposal)` appends a
  full-screen frame and `add_placed_frame(left, top, w, h, …)` a
  sub-rectangle, each attaching a §23 Graphic Control Extension that
  carries the §23.c.vii Delay Time and §23.c.iv Disposal Method.
  `loop_forever()` / `loop_count(n)` / `play_once()` select the
  looping behaviour, emitting a NETSCAPE2.0 *Looping* Application
  Extension (§26) ahead of the first frame for the non-"play once"
  cases per the de-facto convention in
  `docs/image/gif/netscape2.0-loop-extension.md`; `play_once` emits no
  block. `background_index(i)` threads the §18.c.vii Background Color
  Index. `build()` validates placement (frame rectangles must fit the
  Logical Screen, matching the compositor's bounds check), index counts
  (`len == width × height`), palette-index range, the §19 1..=256
  palette-size limit, and a non-empty frame list, then returns a
  `Version::Gif89a` `GifImage` ready for `encode`. The result's
  `frame_delays()` / `single_pass_duration()` / `total_play_duration()`
  / `loop_count()` report back exactly what was set — the builder is
  the encode-side counterpart to the timeline accessors — and a build →
  `encode` → `decode` round-trip is value-stable.
- Animation-timing accessors on `GifImage`. `frame_delays()` is the
  source-order iterator over each graphic-rendering block's §23.c.vii
  Delay Time as a `core::time::Duration` (1 centi-second = 10 ms; a
  block with no Graphic Control Extension, or a Delay Time of 0,
  contributes `Duration::ZERO`); it covers both §20 Images and §25
  Plain Text blocks, matching the playback iterator's per-frame delay
  exactly. `is_animated()` returns `true` only when the stream carries
  more than one graphic-rendering block (a single-frame still is not
  "animated" even with a NETSCAPE loop block). `single_pass_duration()`
  sums one pass through the timeline; `total_play_duration()` multiplies
  that by the NETSCAPE2.0 / ANIMEXTS1.0 pass count (no loop block →
  1 pass, `Some(n)` → `n + 1` passes per the documented de-facto
  convention, `Some(0)` → loops forever → returns `None`), with
  saturating arithmetic guarding the unreachable `Duration` overflow.
- §18.c.viii Pixel Aspect Ratio accessors on `GifImage`. The decoder
  already stored the raw byte (`pixel_aspect_ratio`); these helpers
  apply the §18.c.viii formula. `pixel_aspect_ratio_value()` decodes
  the raw byte into the pixel width ÷ height ratio via
  `Aspect Ratio = (Pixel Aspect Ratio + 15) / 64`, returning `None`
  for the raw value `0` ("no aspect ratio information is given").
  `raw_pixel_aspect_ratio_for(ratio)` is the inverse, mapping a
  desired ratio back to the raw byte (`round(ratio × 64) − 15`) and
  returning `None` for ratios outside the spec's representable span
  (the widest pixel ~4:1 at raw 255 down to the tallest 1:4 at raw 1;
  square pixels are raw 49). The two are exact inverses across the
  whole `1..=255` raw range.
- §24 Comment Extension accessors on `GifImage`. `comments()` is the
  source-order iterator over every `Block::Comment` payload (mirrors
  the existing `application_extensions()` accessor);
  `concatenated_comment()` returns every payload joined with a single
  LF as a single buffer, returning `None` when no Comment Extension is
  present so callers can distinguish "no comments" from "one empty
  comment". `comments_are_7bit_ascii()` and
  `comments_in_recommended_position()` surface the §24.e.i / §24.e.ii
  *recommendations* (ASCII-only payload; leading-or-trailing position
  relative to graphic-rendering blocks) as boolean queries — the
  encoder itself does not enforce a recommendation, so consumers that
  want to refuse non-conforming streams gate on these checks
  themselves.
- §7 "Required Version" enforcement on encode. The encoder now
  refuses to emit a `GIF87a`-labeled stream that contains any
  89a-only block (§23 Graphic Control, §24 Comment, §25 Plain Text,
  §26 Application Extension) with an `InvalidInput` naming the
  offending block kind. Two new accessors on `GifImage`:
  `required_version()` (the earliest version that covers every
  contained block, per the per-block "Required Version" table) and
  `upgrade_version_if_needed()` (bumps the declared version to the
  required minimum in one call). The upgrade helper never
  *down*grades — a caller's explicit choice of `Gif89a` for an
  87a-compatible payload is preserved. Also exposes
  `Block::required_version()` for callers that want per-block
  granularity, plus `Ord` / `PartialOrd` impls on `Version` so
  `version.max(required)` works in arithmetic contexts.
- `font` module — clean-room minimal 8×8 stylised bitmap font for
  ASCII 0x20..=0x7E. `font::glyph` returns the 8-byte bitmap (MSB =
  leftmost pixel) for the given code point and falls back to the
  all-zero space glyph for anything outside the supported range,
  matching the §25.e fallback rule.
- §25 Plain Text Extension glyph rendering in `compose` and
  `playback`. Plain Text blocks now participate in the §23
  disposal-method state machine and render against the active Global
  Color Table using the new `font` module; previously they were
  no-ops on the canvas. Blocks without an active GCT remain no-ops
  per §25.a ("This block requires a Global Color Table to be
  available").
- `app_ext::AnimextsLoopControl` + the corresponding
  `ANIMEXTS_IDENTIFIER` / `ANIMEXTS_AUTH_CODE` constants — typed view
  over the legacy ANIMEXTS1.0 Application Extension, which reuses the
  NETSCAPE2.0 *Looping* sub-block layout under a different
  identifier+auth. `GifImage::loop_count()` now falls back to
  ANIMEXTS1.0 when NETSCAPE2.0 is absent, so consumers don't need to
  pick between the two.
- `decode_lenient` error-recovery decoder. Skips malformed sub-blocks,
  corrupt extensions, and rejected image frames by scanning forward
  to the next §20 Image Separator / §27 Trailer instead of returning
  an error. The strict `decode` entry point stays the default
  byte-stable round-trip behaviour; the new entry point is opt-in for
  viewers / thumbnailers / recovery tools.
- `fuzz_targets/decode_lenient_panic_free.rs` — companion fuzz target
  asserting `decode_lenient` returns on arbitrary input without
  panicking. 200k iterations clean locally.
- `app_ext::ExifMetadata` + `GifImage::exif()` — typed view over the
  `Exif    ` Application Extension (Exif 2.3 §4.7.2). Mirrors the
  XMP / ICC pass-through pattern: identifier match yields the raw
  TIFF EXIF blob; the 3-byte authentication code is preserved on
  the typed struct so a decode → re-encode round-trip is byte-stable
  even when the producer used a non-default auth code.
- `GifImage::optimize_color_tables()` — encoder helper that hoists a
  shared per-frame Local Color Table into the §18 Global Color
  Table when every image frame carries the same palette. Saves
  `3 × 2^(size_bits + 1)` bytes per frame. Refuses to hoist when
  palettes differ (no-op, stream byte-identical to baseline).
- `decode_first_frame()` cover-frame fast-path that short-circuits
  at the first image-bearing block and discards every trailing
  block. Useful for thumbnail-style consumers that don't need the
  full animation timeline.

### Fixed
- LZW codec width-bump symmetry at end-of-input. The encoder now
  performs a phantom dictionary extension on its final-prefix
  emission, mirroring the decoder's own entry add. Without this,
  rasters whose penultimate in-loop assignment lands exactly on
  `2^W − 2` (e.g., a 16-pixel monochrome image at
  `min_code_size = 3`) wrote EOI at the old width while the decoder
  read at the new one. The fix is internal — encoded byte streams
  for the unaffected case are byte-identical to before.

- `playback` module — lazy `Playback` / `FrameIter` /
  `LoopingFrameIter` iterators that walk the §23 disposal-method
  state machine one frame at a time. Yields `PlaybackFrame`
  (`RgbaCanvas` + `Duration`) so a downstream player can `sleep` on
  the §23.c.vii delay directly. `LoopingFrameIter` honours the
  NETSCAPE2.0 *Looping* sub-block: no extension → 1 pass,
  `loop_count = 0` → infinite, `loop_count = N` → `N + 1` total
  passes per the de-facto convention. Works with the registry feature
  on or off.
- `app_ext` module — typed parsers + constructors for the three
  ecosystem-defined Application Extensions that ride on top of GIF89a
  §26: NETSCAPE2.0 *Looping* + *Buffering* sub-blocks
  (`LoopControl`), the Adobe XMP packet (`XmpPacket`), and the ICC
  colour profile (`IccProfile`). These layer on top of the raw
  `Block::Application` representation — the raw block stays in
  `GifImage::blocks` for byte-stable round-trip.
- `GifImage::loop_count()` / `netscape_buffer_hint()` /
  `xmp_packet()` / `icc_profile()` / `application_extensions()`
  convenience accessors.
- Initial implementation per GIF87a / GIF89a specs.
- `compose` module — multi-frame compositor that walks every image
  block and applies the GIF89a §23 disposal-method state machine
  (None / Keep / RestoreBackground / RestorePrevious), honouring the
  §23.c.viii transparent index and the §18 Logical Screen background
  colour. Returns a `Vec<ComposedFrame>` of `RgbaCanvas` + per-frame
  delay.
- `registry` module + default-on `registry` Cargo feature wiring the
  GIF codec into `oxideav-core`'s `RuntimeContext` via the
  `oxideav_core::register!` macro. Exposes `GifDecoder` / `GifEncoder`
  trait impls + `register` / `register_codecs` / `register_containers`
  entry points. The macro-generated `__oxideav_entry` is re-exported at
  the crate root so `oxideav-meta`'s `register_all` can dispatch to it
  (this is the "workspace registry contract" — see workspace memory
  `project_register_macro_dispatch_contract`). Standalone consumers can
  opt out with `default-features = false` and the `oxideav-core` dep
  drops out of the build entirely.

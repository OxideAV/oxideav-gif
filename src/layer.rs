//! The per-frame layer record of a multi-frame image, as it travels
//! through the framework: where a picture sits on the animation's
//! canvas, what happens to its rectangle after its delay, and how it is
//! combined with the canvas.
//!
//! The record is the image gateway's (`oxideav-image`, `LayerRecord` in
//! its `src/layer.rs`, described under *Layers* → *Through the registry*
//! in its `ENGINEERING.md`): a frame metadata blob of kind
//! [`LAYER_BLOB_KIND`] holding [`LayerRecord::WIRE_LEN`] bytes. This
//! crate does not depend on the gateway; the layout is restated here and
//! pinned by a test vector.
//!
//! | bytes | field |
//! |---|---|
//! | 0 | version, `1` |
//! | 1 | disposal: `0` unspecified, `1` none, `2` background, `3` previous — the §23.c.iv Disposal Method values |
//! | 2 | blending: `0` over, `1` source |
//! | 3 | reserved, `0` |
//! | 4..8, 8..12 | canvas width, height (`u32` LE; `0` = the stream's) |
//! | 12..16, 16..20 | offset x, y (`i32` LE) |
//! | 20..24, 24..28 | picture width, height (`u32` LE, non-zero) |
//!
//! # How GIF maps onto the record
//!
//! | record | GIF |
//! |---|---|
//! | stream `width × height` (canvas words `0`) | §18 Logical Screen Width / Height |
//! | offset x, y | §20 Image Left / Top Position |
//! | picture width, height | §20 Image Width / Height |
//! | disposal `0`–`3` | §23.c.iv Disposal Method `0`–`3` ([`DisposalMethod`]) |
//! | blending | always *over*: a pixel at the §23.c.viii Transparency Index leaves the canvas as it is, every other pixel replaces it |
//!
//! With the `registry` feature the `gif` decoder attaches the record to
//! the frames it emits when its `layers` option is set (see
//! [`crate::GifDecoder`]) and the `gif` encoder reads it from the frames
//! it is sent (see [`crate::GifEncoder`]).

use crate::image::DisposalMethod;

/// The metadata-blob kind of the layer record.
pub const LAYER_BLOB_KIND: &str = "image-layer";

/// How a layer's pixels are combined with the canvas under its
/// rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LayerBlend {
    /// Composite over the canvas: transparent pixels leave it as it is.
    /// The only blending GIF stores.
    #[default]
    Over,
    /// Replace the rectangle, transparency included. GIF cannot store
    /// it; the encoder writes such a layer as [`Over`](Self::Over),
    /// which shows the same picture whenever the layer has no
    /// transparent pixel or the canvas under its transparent pixels is
    /// already transparent.
    Source,
}

/// One frame's layer record (see the module docs for the wire form).
///
/// `#[non_exhaustive]`: build it with [`new`](Self::new) and the
/// `with_*` builders, read the fields directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LayerRecord {
    /// Canvas width in pixels; `0` = the stream's width.
    pub canvas_width: u32,
    /// Canvas height in pixels; `0` = the stream's height.
    pub canvas_height: u32,
    /// Column of the picture's left edge on the canvas.
    pub x: i32,
    /// Row of the picture's top edge on the canvas.
    pub y: i32,
    /// The picture's own width in pixels.
    pub width: u32,
    /// The picture's own height in pixels.
    pub height: u32,
    /// What happens to the rectangle once the delay is over.
    pub dispose: DisposalMethod,
    /// How the picture is combined with the canvas.
    pub blend: LayerBlend,
}

impl LayerRecord {
    /// Length of the wire form in bytes.
    pub const WIRE_LEN: usize = 28;

    /// A `width × height` picture at `(x, y)` on the stream's canvas,
    /// disposal unspecified ([`DisposalMethod::None`]),
    /// [`LayerBlend::Over`].
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            canvas_width: 0,
            canvas_height: 0,
            x,
            y,
            width,
            height,
            dispose: DisposalMethod::None,
            blend: LayerBlend::Over,
        }
    }

    /// The same record on an explicit `width × height` canvas (`0 × 0`
    /// = the stream's).
    pub fn with_canvas(mut self, width: u32, height: u32) -> Self {
        self.canvas_width = width;
        self.canvas_height = height;
        self
    }

    /// The same record with another disposal.
    pub fn with_dispose(mut self, dispose: DisposalMethod) -> Self {
        self.dispose = dispose;
        self
    }

    /// The same record with another blending.
    pub fn with_blend(mut self, blend: LayerBlend) -> Self {
        self.blend = blend;
        self
    }

    /// The wire form.
    pub fn to_bytes(&self) -> [u8; Self::WIRE_LEN] {
        let mut out = [0u8; Self::WIRE_LEN];
        out[0] = 1;
        out[1] = self.dispose.as_bits();
        out[2] = u8::from(self.blend == LayerBlend::Source);
        out[4..8].copy_from_slice(&self.canvas_width.to_le_bytes());
        out[8..12].copy_from_slice(&self.canvas_height.to_le_bytes());
        out[12..16].copy_from_slice(&self.x.to_le_bytes());
        out[16..20].copy_from_slice(&self.y.to_le_bytes());
        out[20..24].copy_from_slice(&self.width.to_le_bytes());
        out[24..28].copy_from_slice(&self.height.to_le_bytes());
        out
    }

    /// Read the wire form. `None` for another length or version, an
    /// unknown disposal or blending code, a non-zero reserved byte or a
    /// picture with a zero side.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; Self::WIRE_LEN] = bytes.try_into().ok()?;
        if bytes[0] != 1 || bytes[1] > 3 || bytes[2] > 1 || bytes[3] != 0 {
            return None;
        }
        let word = |at: usize| [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        let (width, height) = (u32::from_le_bytes(word(20)), u32::from_le_bytes(word(24)));
        if width == 0 || height == 0 {
            return None;
        }
        Some(Self {
            canvas_width: u32::from_le_bytes(word(4)),
            canvas_height: u32::from_le_bytes(word(8)),
            x: i32::from_le_bytes(word(12)),
            y: i32::from_le_bytes(word(16)),
            width,
            height,
            dispose: DisposalMethod::from_bits(bytes[1]),
            blend: if bytes[2] == 1 {
                LayerBlend::Source
            } else {
                LayerBlend::Over
            },
        })
    }

    /// The part of the picture that lies on a `canvas_width ×
    /// canvas_height` canvas, as `(left, top, width, height)` in canvas
    /// coordinates; `None` when the picture is entirely outside (or the
    /// canvas is empty).
    pub fn visible_rect(
        &self,
        canvas_width: u32,
        canvas_height: u32,
    ) -> Option<(u32, u32, u32, u32)> {
        let span = |at: i32, len: u32, limit: u32| {
            let start = i64::from(at).clamp(0, i64::from(limit));
            let end = (i64::from(at) + i64::from(len)).clamp(0, i64::from(limit));
            (end > start).then_some((start as u32, (end - start) as u32))
        };
        let (left, width) = span(self.x, self.width, canvas_width)?;
        let (top, height) = span(self.y, self.height, canvas_height)?;
        Some((left, top, width, height))
    }
}

#[cfg(feature = "registry")]
impl LayerRecord {
    /// The blob kind of the record ([`LAYER_BLOB_KIND`]).
    pub fn kind() -> oxideav_core::BlobKind {
        oxideav_core::BlobKind::from_static(LAYER_BLOB_KIND)
    }

    /// The record as a frame metadata blob of kind [`LAYER_BLOB_KIND`].
    pub fn to_blob(&self) -> oxideav_core::MetadataBlob {
        oxideav_core::MetadataBlob::new(Self::kind(), self.to_bytes().to_vec())
    }

    /// The record a frame carries: `Ok(None)` without one, an error for
    /// a blob of the kind that does not parse.
    pub fn from_frame(frame: &oxideav_core::VideoFrame) -> crate::Result<Option<Self>> {
        Self::from_blobs(&frame.blobs())
    }

    /// [`from_frame`](Self::from_frame) on an already decoded blob list.
    pub(crate) fn from_blobs(blobs: &[oxideav_core::MetadataBlob]) -> crate::Result<Option<Self>> {
        let kind = Self::kind();
        let Some(blob) = blobs.iter().find(|b| b.is(&kind)) else {
            return Ok(None);
        };
        Self::from_bytes(&blob.data).map(Some).ok_or_else(|| {
            crate::GifError::invalid(format!(
                "GIF: malformed `{LAYER_BLOB_KIND}` record ({} bytes)",
                blob.data.len()
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact bytes of the gateway's record.
    #[test]
    fn wire_form_is_the_documented_28_bytes() {
        let record = LayerRecord::new(-2, 0x0102_0304, 40, 30)
            .with_canvas(640, 480)
            .with_dispose(DisposalMethod::RestorePrevious)
            .with_blend(LayerBlend::Source);
        let bytes = record.to_bytes();
        assert_eq!(
            bytes,
            [
                1, 3, 1, 0, // version, disposal, blending, reserved
                0x80, 0x02, 0, 0, // canvas width 640
                0xE0, 0x01, 0, 0, // canvas height 480
                0xFE, 0xFF, 0xFF, 0xFF, // x = -2
                0x04, 0x03, 0x02, 0x01, // y
                40, 0, 0, 0, // width
                30, 0, 0, 0, // height
            ]
        );
        assert_eq!(LayerRecord::from_bytes(&bytes), Some(record));

        // The form a decoder attaches: the canvas left to the stream.
        let plain = LayerRecord::new(3, 5, 7, 9).with_dispose(DisposalMethod::RestoreBackground);
        assert_eq!(
            plain.to_bytes(),
            [
                1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 5, 0, 0, 0, 7, 0, 0, 0, 9, 0, 0, 0
            ]
        );
    }

    #[test]
    fn every_disposal_code_round_trips() {
        for (code, dispose) in [
            (0, DisposalMethod::None),
            (1, DisposalMethod::Keep),
            (2, DisposalMethod::RestoreBackground),
            (3, DisposalMethod::RestorePrevious),
        ] {
            let bytes = LayerRecord::new(0, 0, 1, 1)
                .with_dispose(dispose)
                .to_bytes();
            assert_eq!(bytes[1], code);
            assert_eq!(LayerRecord::from_bytes(&bytes).unwrap().dispose, dispose);
        }
    }

    #[test]
    fn malformed_records_are_refused() {
        let good = LayerRecord::new(1, 2, 3, 4).to_bytes();
        assert!(LayerRecord::from_bytes(&good).is_some());
        assert!(LayerRecord::from_bytes(&good[..27]).is_none());
        assert!(LayerRecord::from_bytes(&[good.as_slice(), &[0]].concat()).is_none());
        assert!(LayerRecord::from_bytes(&[]).is_none());
        for (at, value) in [(0, 0), (0, 2), (1, 4), (1, 255), (2, 2), (3, 1)] {
            let mut bad = good;
            bad[at] = value;
            assert!(
                LayerRecord::from_bytes(&bad).is_none(),
                "byte {at} = {value}"
            );
        }
        // A zero side.
        for at in [20, 24] {
            let mut bad = good;
            bad[at..at + 4].fill(0);
            assert!(LayerRecord::from_bytes(&bad).is_none());
        }
    }

    #[test]
    fn visible_rect_clips_to_the_canvas() {
        let r = |x, y, w, h| LayerRecord::new(x, y, w, h).visible_rect(10, 8);
        assert_eq!(r(0, 0, 10, 8), Some((0, 0, 10, 8)));
        assert_eq!(r(2, 3, 4, 2), Some((2, 3, 4, 2)));
        assert_eq!(r(-3, -1, 6, 4), Some((0, 0, 3, 3)));
        assert_eq!(r(7, 6, 9, 9), Some((7, 6, 3, 2)));
        assert_eq!(r(10, 0, 1, 1), None);
        assert_eq!(r(0, -4, 5, 4), None);
        assert_eq!(r(i32::MIN, 0, u32::MAX, 1), Some((0, 0, 10, 1)));
        assert_eq!(r(i32::MAX, i32::MAX, u32::MAX, u32::MAX), None);
        assert_eq!(LayerRecord::new(0, 0, 1, 1).visible_rect(0, 5), None);
    }
}

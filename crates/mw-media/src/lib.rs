//! mw-media: native media processing basics.
//!
//! Stage-appropriate scope: image dimensions/inspection and thumbnail
//! generation via the pure-Rust `image` crate. No FFmpeg yet; audio/video
//! adaptors arrive when Stage 2 needs them.
//!
//! Principle: this crate never touches original files' content — callers
//! pass bytes (already read from storage) and receive derived outputs
//! (thumbnails, metadata). Derived files belong to the cache layer, not
//! the managed blob store.

use mw_common::Result;

/// Decoded image facts (no pixel data retained).
#[derive(Debug, Clone, PartialEq)]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
    /// Coarse content classification from decode, not AI.
    pub is_opaque: bool,
}

/// Generate a thumbnail for image bytes, fitting within `max_side`
/// (aspect ratio preserved). Returns PNG-encoded bytes.
pub fn thumbnail_png(bytes: &[u8], max_side: u32) -> Result<Vec<u8>> {
    let img = image::load_from_memory(bytes).map_err(media_err)?;
    let thumb = img.thumbnail(max_side, max_side);
    let mut out = std::io::Cursor::new(Vec::new());
    thumb
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(media_err)?;
    Ok(out.into_inner())
}

/// Read image dimensions without keeping decoded pixels.
pub fn inspect_image(bytes: &[u8]) -> Result<ImageInfo> {
    let img = image::load_from_memory(bytes).map_err(media_err)?;
    let (width, height) = (img.width(), img.height());
    // Sample alpha on the first pixel of each corner region cheaply.
    let is_opaque = match img.as_rgba8() {
        Some(rgba) => rgba.pixels().all(|p| p.0[3] == 255),
        None => true,
    };
    Ok(ImageInfo {
        width,
        height,
        is_opaque,
    })
}

fn media_err(e: image::ImageError) -> mw_common::Error {
    mw_common::Error::InvalidParam {
        message: format!("media processing failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4x4 red PNG built in-process (no fixture files needed).
    fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn inspect_reports_dimensions_and_opaque() {
        let info = inspect_image(&tiny_png()).unwrap();
        assert_eq!(info.width, 4);
        assert_eq!(info.height, 4);
        assert!(info.is_opaque);
    }

    #[test]
    fn thumbnail_fits_within_max_side() {
        let thumb = thumbnail_png(&tiny_png(), 2).unwrap();
        let info = inspect_image(&thumb).unwrap();
        assert!(info.width <= 2 && info.height <= 2);
    }

    #[test]
    fn invalid_bytes_report_invalid_param() {
        let err = inspect_image(b"not an image").unwrap_err();
        assert!(matches!(err, mw_common::Error::InvalidParam { .. }));
    }
}

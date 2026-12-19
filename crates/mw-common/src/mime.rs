//! Minimal extension → MIME mapping used at import time.
//!
//! Deliberately small: only the media types the product baseline cares
//! about in the early stages. Unknown extensions map to
//! `application/octet-stream`. This is a hint, not a claim — content
//! sniffing (magic bytes) is a later refinement.

/// Best-effort MIME type for a file, derived from its extension.
pub fn from_extension(path: &std::path::Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    let mime = match ext.as_str() {
        // Images
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "heic" | "heif" => "image/heic",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tiff" | "tif" => "image/tiff",
        "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng" => "image/x-raw",
        // Video
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        // Audio
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        // Subtitles
        "srt" => "application/x-subrip",
        "ass" | "ssa" => "text/x-ssa",
        "vtt" => "text/vtt",
        // Documents & text
        "pdf" => "application/pdf",
        "md" => "text/markdown",
        "txt" => "text/plain",
        "json" => "application/json",
        "csv" => "text/csv",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        // Design / 3D / archives
        "psd" => "image/vnd.adobe.photoshop",
        "ai" => "application/postscript",
        "svgz" => "image/svg+xml-compressed",
        "zip" => "application/zip",
        "rar" => "application/vnd.rar",
        "7z" => "application/x-7z-compressed",
        "blend" => "application/x-blender",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        // Fonts
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };

    mime.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_extensions() {
        assert_eq!(
            from_extension(std::path::Path::new("a/photo.JPG")),
            "image/jpeg"
        );
        assert_eq!(
            from_extension(std::path::Path::new("dir/clip.mp4")),
            "video/mp4"
        );
        assert_eq!(
            from_extension(std::path::Path::new("song.flac")),
            "audio/flac"
        );
        assert_eq!(
            from_extension(std::path::Path::new("notes.md")),
            "text/markdown"
        );
    }

    #[test]
    fn unknown_and_missing_extension_fall_back() {
        assert_eq!(
            from_extension(std::path::Path::new("mystery.qqq")),
            "application/octet-stream"
        );
        assert_eq!(
            from_extension(std::path::Path::new("noext")),
            "application/octet-stream"
        );
    }
}

//! Content hashing helpers (sha256, hex, prefixed).
//!
//! Hash strings are stored as `sha256:<hex>` so future algorithms can
//! coexist without ambiguity.
//!
//! All file hashing is streamed in bounded chunks: large assets never need
//! to be fully resident in memory.

use sha2::{Digest, Sha256};

/// Chunk size for streamed reads (64 KiB).
pub const HASH_CHUNK: usize = 64 * 1024;

/// Algorithm tag embedded in every hash string, so future algorithms can
/// coexist in the same column without ambiguity.
pub const ALGORITHM_PREFIX: &str = "sha256:";

/// Hash bytes with sha256, returning the `sha256:<hex>` form.
pub fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{}", hex(&hasher.finalize()))
}

/// Hash a file on disk. Streams in chunks so large files don't need to be
/// fully loaded into memory (64 KiB reads).
pub fn sha256_file_prefixed(path: &std::path::Path) -> std::io::Result<String> {
    hash_file(path).map(|h| h.to_prefixed())
}

/// Hash a file on disk into a [`ContentHash`]. Streams in 64 KiB chunks and
/// tolerates `ErrorKind::Interrupted` retries.
pub fn hash_file(path: &std::path::Path) -> std::io::Result<ContentHash> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; HASH_CHUNK];
    loop {
        let n = match file.read(&mut buf) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            other => other?,
        };
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(ContentHash::from_bytes(hasher.finalize().into()))
}

/// Hash an in-memory byte buffer.
pub fn hash_bytes(bytes: &[u8]) -> ContentHash {
    ContentHash::from_bytes(Sha256::digest(bytes).into())
}

/// A validated SHA-256 content hash.
///
/// The algorithm tag and hex casing are enforced by the type, so callers
/// cannot accidentally store a bare hex string or a different algorithm
/// without a conversion error surfacing.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    /// Wrap raw digest bytes (no validation — always a sha256 digest).
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The raw 32-byte digest.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Canonical database form: `sha256:<lowercase hex>`.
    pub fn to_prefixed(&self) -> String {
        format!("sha256:{}", hex(&self.0))
    }

    /// Bare lowercase hex (64 chars), without the algorithm prefix.
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    /// Parse from either the prefixed (`sha256:...`) form or bare hex.
    ///
    /// Rejects the wrong length, non-hex characters, and any other
    /// algorithm prefix (e.g. `blake3:`).
    pub fn parse(s: &str) -> Result<Self, crate::Error> {
        <Self as std::str::FromStr>::from_str(s)
    }
}

impl std::str::FromStr for ContentHash {
    type Err = crate::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_prefixed(s).ok_or_else(|| crate::Error::InvalidParam {
            message: format!("invalid content hash '{s}' (expected sha256:<64 hex>)"),
        })
    }
}

impl std::fmt::Display for ContentHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "sha256:{}", hex(&self.0))
    }
}

/// Parse `sha256:<hex>` (or bare hex) into bytes. `None` on any violation.
fn parse_prefixed(s: &str) -> Option<ContentHash> {
    let rest = s.strip_prefix("sha256:").unwrap_or(s);
    if rest.len() != 64 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0u8; 32];
    let (pairs, _) = rest.as_bytes().as_chunks::<2>();
    for (index, pair) in pairs.iter().enumerate() {
        bytes[index] = (nibble(pair[0]) << 4) | nibble(pair[1]);
    }
    Some(ContentHash(bytes))
}

const fn nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from_digit((b >> 4).into(), 16).unwrap());
        s.push(char::from_digit((b & 0x0f).into(), 16).unwrap());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vector() {
        // sha256 of the empty input is a well-known constant.
        assert_eq!(
            sha256_prefixed(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn file_hash_matches_bytes_hash() {
        let dir = std::env::temp_dir().join(format!("mw-hash-test-{}", crate::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.bin");
        std::fs::write(&path, b"hello hashing").unwrap();
        let from_file = sha256_file_prefixed(&path).unwrap();
        assert_eq!(from_file, sha256_prefixed(b"hello hashing"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn content_hash_roundtrips_through_strings() {
        let h = hash_bytes(b"some content");
        let prefixed = h.to_prefixed();
        let back = ContentHash::parse(&prefixed).unwrap();
        assert_eq!(h, back);

        // Bare hex parses too (tolerant of legacy rows).
        let from_hex = ContentHash::parse(&h.to_hex()).unwrap();
        assert_eq!(h, from_hex);

        // Display always emits the canonical prefixed form.
        assert_eq!(h.to_string(), prefixed);
    }

    #[test]
    fn content_hash_rejects_malformed_input() {
        // Wrong length.
        assert!(ContentHash::parse("sha256:abcd").is_err());
        // Non-hex characters.
        assert!(ContentHash::parse(&format!("sha256:{}", "z".repeat(64))).is_err());
        // A different algorithm prefix is not silently accepted as sha256.
        assert!(ContentHash::parse(&format!("blake3:{}", "a".repeat(64))).is_err());
        // Correct length but prefixed with garbage (strip_prefix leaves a
        // 70-char string) is rejected.
        assert!(ContentHash::parse(&format!("xx{}", "a".repeat(64))).is_err());
    }

    #[test]
    fn same_content_different_paths_hash_identically() {
        let dir = std::env::temp_dir().join(format!("mw-hash-dedup-{}", crate::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("one/copy.bin");
        let b = dir.join("two/copy.bin");
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        std::fs::write(&a, b"shared-content").unwrap();
        std::fs::write(&b, b"shared-content").unwrap();
        // Dedup is by content, never by name/size/mtime.
        assert_eq!(hash_file(&a).unwrap(), hash_file(&b).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn same_name_different_content_hashes_differently() {
        let dir = std::env::temp_dir().join(format!("mw-hash-name-{}", crate::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("same-name.bin");
        std::fs::write(&a, b"version one").unwrap();
        let h1 = hash_file(&a).unwrap();
        std::fs::write(&a, b"version two").unwrap();
        let h2 = hash_file(&a).unwrap();
        assert_ne!(h1, h2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn hashes_larger_file_than_the_chunk_size() {
        // Exercise the multi-chunk loop: 3.5 x 64 KiB.
        let dir = std::env::temp_dir().join(format!("mw-hash-big-{}", crate::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.bin");
        let bytes = vec![0x5Au8; HASH_CHUNK + HASH_CHUNK / 2 + 1234];
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(hash_file(&path).unwrap(), hash_bytes(&bytes));
        std::fs::remove_dir_all(&dir).ok();
    }
}

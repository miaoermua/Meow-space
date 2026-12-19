//! Path normalization and path identity.
//!
//! Two distinct jobs live here, and they must not be confused:
//!
//! 1. [`normalize_path`] turns whatever a caller (scanner, UI, DB row, drag &
//!    drop payload, user input) hands us into one canonical absolute form so
//!    that the *same* location written two ways compares equal. Pure
//!    lexical processing: no syscalls, no I/O, and the target need not exist
//!    (that is the point — we must be able to record "this used to be here
//!    and is gone now").
//! 2. [`path_identity`] answers "do these two names denote the same
//!    location?" for lookup/dedup keys. It is a **path** identity, not a
//!    **content** identity: content identity is SHA-256 (see
//!    `mw_common::hash`) and is computed elsewhere.
//!
//! Use [`normalize_path`] before storing or comparing raw paths; use
//! [`path_identity`] for equality / map keys.

use std::path::{Component, Path, PathBuf};

/// Lexically normalize `path` into a canonical absolute [`PathBuf`].
///
/// Rules:
///
/// - relative paths become absolute against [`std::env::current_dir`] (only
///   that call can fail, and its error is propagated unchanged);
/// - `.` components are dropped, `..` components are resolved, and `..` at
///   the root is dropped (it cannot climb above the root);
/// - on Windows both separators are accepted on input and emitted as `\`
///   (components are re-joined with the platform separator);
/// - on Windows the extended-length `\\?\` (and `\\.\`) prefix is stripped,
///   so `\\?\C:\a` and `C:\a` normalize to the same path.
///
/// **No filesystem access happens.** Symlinks are *not* resolved, the file
/// needs not exist, and no permission is required. This is deliberate:
/// callers index and compare locations that may have been deleted, may be
/// inaccessible, or may not be created yet (staging / publication paths in
/// `mw_storage`). `std::fs::canonicalize()` cannot express any of those —
/// it would also fail outright on a deleted path, so "record the path we
/// could no longer reach" would be impossible.
///
/// Do *not* use this for existence or permission checks; use
/// [`crate::check_access`] for that.
pub fn normalize_path(path: &Path) -> Result<PathBuf, std::io::Error> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        // The only fallible step: resolving the process working directory.
        let cwd = std::env::current_dir()?;
        cwd.join(path)
    };
    Ok(normalize_absolute(&absolute))
}

/// Normalize an already-absolute path, purely lexically.
///
/// Rebuilds the path component by component, which is what gives us the
/// canonical result: `Path::components()` already collapses repeated
/// separators, trailing separators and interior `.` components, so only
/// `..` needs explicit handling.
fn normalize_absolute(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => {
                // Root pieces: rewrite the Windows verbatim prefix on the way
                // in so `\\?\C:\x` lands as `C:\x`. Parts are pushed with the
                // platform separator by `PathBuf::push`.
                if out.as_os_str().is_empty() {
                    out.push(root_part(part));
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                // Resolve `..` against what we have so far; it may never climb
                // above the root (`/..` is `/`, `C:\..` is `C:\`).
                if has_normal_component(&out) {
                    out.pop();
                }
            }
            Component::Normal(name) => out.push(name),
        }
    }
    out
}

/// Whether `path` still has at least one normal (non-root) component, i.e.
/// whether a `..` can be resolved against it.
fn has_normal_component(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::Normal(_)))
}

/// Emit the root portion of a path, rewriting Windows verbatim prefixes.
#[cfg(unix)]
fn root_part(part: Component<'_>) -> std::ffi::OsString {
    // On Unix the root is simply "/" — nothing to rewrite.
    part.as_os_str().to_os_string()
}

/// Windows: `\\?\C:\` → `C:\`, `\\?\UNC\server\share` → `\server\share`,
/// `\\.\` handled the same way. Device paths (`\\.\COM1`) keep their prefix
/// because they have no plain spelling.
#[cfg(windows)]
fn root_part(part: Component<'_>) -> std::ffi::OsString {
    let lowered = part.as_os_str().to_string_lossy().to_lowercase();
    let text = lowered.as_str();
    if let Some(rest) = text
        .strip_prefix(r"\\?\")
        .or_else(|| text.strip_prefix(r"\\.\"))
    {
        if let Some(server_share) = rest.strip_prefix(r"unc\") {
            return format!(r"\{server_share}").into();
        }
        if let Some(drive) = rest.strip_prefix("disk") {
            // `\\?\disk\...` (a volume path) has no plain drive-letter form.
            return format!(r"\\?\disk{drive}").into();
        }
        return rest.to_os_string();
    }
    part.as_os_str().to_os_string()
}

/// A comparable key for "does this name denote that location?".
///
/// Normalizes first (see [`normalize_path`]), then folds case on Windows
/// (NTFS/FAT/ReFS are case-insensitive and so is Win32 name lookup). On
/// macOS and Linux the normalized string is returned unchanged: those
/// filesystems are case-sensitive, so `A.png` and `a.png` are two different
/// files and must not share a key.
///
/// Two deliberate caveats:
///
/// - it is a *path* identity. The same content reachable through different
///   paths (symlink, hard link, alias, bind mount) still yields different
///   keys. Use it for "same location", use SHA-256 for "same bytes".
/// - it costs no syscalls, so it cannot know that two names are two links
///   to one inode. Cheap key generation beats correctness at inode level
///   here; content identity is where that collapse belongs.
pub fn path_identity(path: &Path) -> String {
    let normalized = normalize_path(path).unwrap_or_else(|_| path.to_path_buf());
    let text = normalized.to_string_lossy().into_owned();
    identity_of(&text)
}

#[cfg(windows)]
fn identity_of(normalized: &str) -> String {
    normalized.to_lowercase()
}

#[cfg(not(windows))]
fn identity_of(normalized: &str) -> String {
    normalized.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mwfs-path-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    #[cfg(unix)]
    fn relative_resolves_against_current_dir() {
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(
            normalize_path(Path::new("sub/file.png")).unwrap(),
            cwd.join("sub/file.png")
        );
        assert_eq!(
            normalize_path(Path::new("./a/./b")).unwrap(),
            cwd.join("a/b")
        );
    }

    #[test]
    #[cfg(unix)]
    fn parent_dir_resolves_without_climbing_past_root() {
        assert_eq!(
            normalize_path(Path::new("/a/b/../c")).unwrap(),
            PathBuf::from("/a/c")
        );
        assert_eq!(
            normalize_path(Path::new("/a/b/../../c")).unwrap(),
            PathBuf::from("/c")
        );
        // Cannot go above the root: the extra `..` is dropped.
        assert_eq!(
            normalize_path(Path::new("/../../a")).unwrap(),
            PathBuf::from("/a")
        );
        assert_eq!(
            normalize_path(Path::new("/..")).unwrap(),
            PathBuf::from("/")
        );
        assert_eq!(
            normalize_path(Path::new("/a/..")).unwrap(),
            PathBuf::from("/")
        );
    }

    #[test]
    #[cfg(unix)]
    fn trailing_separator_is_dropped() {
        assert_eq!(
            normalize_path(Path::new("/a/b/")).unwrap(),
            PathBuf::from("/a/b")
        );
        assert_eq!(
            normalize_path(Path::new("/a/b//")).unwrap(),
            PathBuf::from("/a/b")
        );
    }

    #[test]
    #[cfg(unix)]
    fn unicode_paths_round_trip() {
        let dir = unique_dir("unicode");
        let p = dir.join("素材 目录").join("猫 咪 😺.png");
        assert_eq!(
            normalize_path(Path::new(&p)).unwrap().to_string_lossy(),
            p.to_string_lossy()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(unix)]
    fn identity_is_case_sensitive_but_position_insensitive() {
        let a = path_identity(Path::new("/a/File.png"));
        let b = path_identity(Path::new("/a/file.png"));
        let c = path_identity(Path::new("/a/./File.png"));
        let d = path_identity(Path::new("/a/b/../File.png"));
        assert_ne!(a, b);
        assert_eq!(a, c);
        assert_eq!(a, d);
    }

    #[test]
    #[cfg(windows)]
    fn windows_separators_are_unified() {
        assert_eq!(
            normalize_path(Path::new(r"C:\Users\me\Pictures\..\cat.png")).unwrap(),
            PathBuf::from(r"C:\Users\me\cat.png")
        );
        assert_eq!(
            normalize_path(Path::new("C:/Users/me/Pictures/cat.png")).unwrap(),
            PathBuf::from(r"C:\Users\me\Pictures\cat.png")
        );
        assert_eq!(
            normalize_path(Path::new(r"C:\a\b\")).unwrap(),
            PathBuf::from(r"C:\a\b")
        );
        // `..` at the drive root stays the drive root.
        assert_eq!(
            normalize_path(Path::new(r"C:\..\..\a")).unwrap(),
            PathBuf::from(r"C:\a")
        );
    }

    #[test]
    #[cfg(windows)]
    fn verbatim_prefix_is_stripped() {
        assert_eq!(
            normalize_path(Path::new(r"\\?\C:\Users\me\cat.png")).unwrap(),
            PathBuf::from(r"C:\Users\me\cat.png")
        );
        assert_eq!(
            normalize_path(Path::new(r"\\?\UNCserver\share\cat.png")).unwrap(),
            PathBuf::from(r"\\server\share\cat.png")
        );
    }

    #[test]
    #[cfg(windows)]
    fn unc_prefix_is_preserved() {
        assert_eq!(
            normalize_path(Path::new(r"\\server\share\a\..\b.png")).unwrap(),
            PathBuf::from(r"\\server\share\b.png")
        );
    }

    #[test]
    #[cfg(windows)]
    fn identity_folds_case_on_windows() {
        assert_eq!(
            path_identity(Path::new(r"C:\Users\me\Pictures\CAT.PNG")),
            path_identity(Path::new(r"c:\users\me\pictures\cat.png"))
        );
        // But a different name is still a different identity.
        assert_ne!(
            path_identity(Path::new(r"C:\a\cat.png")),
            path_identity(Path::new(r"C:\a\dog.png"))
        );
    }

    #[test]
    fn missing_paths_are_normalized_not_rejected() {
        // The whole point: we can record paths that do not exist.
        // `/definitely/not/here/../here` resolves lexically to
        // `/definitely/not/here` — the `..` pops one level, whatever the real
        // filesystem says. That is the point: no syscalls happen.
        let ghost = Path::new("/definitely/not/here/../here/./ghost.png");
        assert_eq!(
            normalize_path(ghost).unwrap(),
            PathBuf::from("/definitely/not/here/ghost.png")
        );
    }

    #[test]
    #[cfg(unix)]
    fn absolute_paths_stay_absolute() {
        for p in ["/", "/a", "/a/b", "/a/b/"] {
            let n = normalize_path(Path::new(p)).unwrap();
            assert!(n.is_absolute(), "{p} -> {}", n.display());
        }
    }

    #[test]
    fn identity_is_total_and_stable() {
        // Never panics on hostile input; several spellings of one location
        // must agree on the key.
        for raw in [
            "/tmp/../tmp/./a.png",
            "/tmp/a.png",
            "///tmp///a.png",
            "/tmp//a.png",
            "",
            ".",
        ] {
            let id = path_identity(Path::new(raw));
            assert!(!id.is_empty(), "{raw}");
        }
        assert_eq!(
            path_identity(Path::new("/tmp/../tmp/./a.png")),
            path_identity(Path::new("/tmp/a.png"))
        );
    }
}

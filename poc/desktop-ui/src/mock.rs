//! Deterministic mock assets for the UI skeleton.
//!
//! Identity, timestamps, versions and storage locations come from the real
//! domain crates (`mw-common` / `mw-domain`); only the descriptive fields are
//! invented here. Nothing in this module touches a database or the filesystem.

use gpui::SharedString;
use mw_common::{DateTime, Id};
use mw_domain::{Asset, AssetMetadata, StorageLocation};

pub const ASSET_COUNT: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetKind {
    Image,
    Video,
    Audio,
    Document,
    Other,
}

impl AssetKind {
    pub fn label(self) -> &'static str {
        match self {
            AssetKind::Image => "图片",
            AssetKind::Video => "视频",
            AssetKind::Audio => "音频",
            AssetKind::Document => "文档",
            AssetKind::Other => "其他",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            AssetKind::Image => "IMG",
            AssetKind::Video => "VID",
            AssetKind::Audio => "AUD",
            AssetKind::Document => "DOC",
            AssetKind::Other => "OTH",
        }
    }
}

/// The shape GPUI draws inside a thumbnail tile. Keeps previews the visual
/// focus without loading external images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbShape {
    Coastline,
    Mountain,
    Portrait,
    Architecture,
    FilmStrip,
    Timeline,
    Waveform,
    MusicNote,
    TextPage,
    TablePage,
    Archive,
    FontSheet,
}

#[derive(Clone)]
pub struct MockAsset {
    /// Real domain asset: identity, name, mime, version and timestamps.
    pub asset: Asset,
    /// Physical location in domain terms (managed or reference).
    pub location: StorageLocation,
    pub kind: AssetKind,
    pub thumb: ThumbShape,
    pub size_bytes: u64,
    pub modified: DateTime,
    pub dimensions: Option<SharedString>,
    pub duration: Option<SharedString>,
    pub tags: Vec<SharedString>,
    pub collection: SharedString,
    pub license: SharedString,
    pub source_url: SharedString,
    pub version_notes: Vec<(u32, SharedString)>,
}

impl MockAsset {
    pub fn name(&self) -> &str {
        &self.asset.name
    }

    pub fn display_name(&self) -> &str {
        self.asset
            .metadata
            .display_name
            .as_deref()
            .unwrap_or(&self.asset.name)
    }

    pub fn source(&self) -> &str {
        self.asset.metadata.source.as_deref().unwrap_or("未记录")
    }

    pub fn author(&self) -> &str {
        self.asset.metadata.author.as_deref().unwrap_or("未记录")
    }

    pub fn size_label(&self) -> String {
        let mut size = self.size_bytes as f64;
        for unit in ["B", "KB", "MB", "GB"] {
            if size < 1024.0 || unit == "GB" {
                if unit == "B" {
                    return format!("{} B", self.size_bytes);
                }
                return format!("{size:.1} {unit}");
            }
            size /= 1024.0;
        }
        unreachable!()
    }

    pub fn modified_label(&self) -> String {
        let raw = self.modified.to_rfc3339();
        raw.get(..16).unwrap_or(&raw).replace('T', " ")
    }

    pub fn short_id(&self) -> String {
        let raw = self.asset.id.to_string();
        raw.get(..8).unwrap_or(&raw).to_string()
    }

    pub fn storage_label(&self) -> &'static str {
        self.location.mode.as_str()
    }
}

fn metadata(display: &str, source: &str, author: &str) -> AssetMetadata {
    AssetMetadata {
        display_name: Some(display.into()),
        source: Some(source.into()),
        author: Some(author.into()),
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn asset(
    name: &str,
    display: &str,
    mime: &str,
    kind: AssetKind,
    thumb: ThumbShape,
    size_bytes: u64,
    version: u32,
    modified: i64,
    source: &str,
    author: &str,
    collection: &str,
    tags: &[&str],
    license: &str,
    location: StorageLocation,
    dimensions: Option<&str>,
    duration: Option<&str>,
) -> MockAsset {
    let modified = DateTime::from_timestamp(modified);
    let created = DateTime::from_timestamp(modified.timestamp() - 86_400);
    let id = Id::new();
    let mut version_notes = vec![(1, SharedString::from("初始导入"))];
    for v in 2..=version {
        version_notes.push((v, SharedString::from(format!("版本 {v} · 轻量修订"))));
    }
    MockAsset {
        asset: Asset {
            id,
            name: name.into(),
            mime_type: mime.into(),
            current_blob_id: Id::new(),
            latest_version: version,
            created_at: created,
            updated_at: modified,
            deleted_at: None,
            metadata: metadata(display, source, author),
        },
        location,
        kind,
        thumb,
        size_bytes,
        modified,
        dimensions: dimensions.map(Into::into),
        duration: duration.map(Into::into),
        tags: tags.iter().map(|t| SharedString::from((*t).to_string())).collect(),
        collection: collection.into(),
        license: license.into(),
        source_url: "https://example.invalid/source".into(),
        version_notes,
    }
}

/// A small but varied library: every material category is represented, and
/// thumbnail shapes differ enough to make grid vs list differences visible.
pub fn mock_assets() -> Vec<MockAsset> {
    vec![
        asset(
            "coast-morning.jpg", "海岸 · 清晨", "image/jpeg", AssetKind::Image,
            ThumbShape::Coastline, 4_820_000, 3, 1_768_473_600,
            "相机导入", "林喵", "旅行 / 2026", &["自然", "海岸", "收藏"],
            "CC BY 4.0", StorageLocation::managed("managed/blobs/7a/coast.jpg"),
            Some("4032 × 3024"), None,
        ),
        asset(
            "ridge-line.png", "山脊线", "image/png", AssetKind::Image,
            ThumbShape::Mountain, 7_340_000, 1, 1_768_387_200,
            "网页下载", "Miao", "风景", &["自然", "山"],
            "个人使用", StorageLocation::reference("/Volumes/Archive/ridge.png"),
            Some("2560 × 1440"), None,
        ),
        asset(
            "studio-portrait.jpg", "棚拍肖像 07", "image/jpeg", AssetKind::Image,
            ThumbShape::Portrait, 2_160_000, 2, 1_768_300_800,
            "相机导入", "陈鱼", "人物", &["肖像", "收藏"],
            "未标注", StorageLocation::managed("managed/blobs/3c/portrait.jpg"),
            Some("2400 × 3600"), None,
        ),
        asset(
            "concrete-facade.jpg", "混凝土立面", "image/jpeg", AssetKind::Image,
            ThumbShape::Architecture, 3_980_000, 1, 1_768_214_400,
            "屏幕截图", "Miao", "建筑", &["建筑", "灰阶"],
            "CC0", StorageLocation::managed("managed/blobs/9b/facade.jpg"),
            Some("3000 × 4000"), None,
        ),
        asset(
            "harbor-timelapse.mov", "港口延时", "video/quicktime", AssetKind::Video,
            ThumbShape::FilmStrip, 842_000_000, 4, 1_768_128_000,
            "相机导入", "林喵", "旅行 / 2026", &["视频", "海岸"],
            "未标注", StorageLocation::reference("/Volumes/Drive/harbor.mov"),
            Some("3840 × 2160"), Some("00:42"),
        ),
        asset(
            "desk-capture.mp4", "桌面录制 · 剪辑", "video/mp4", AssetKind::Video,
            ThumbShape::Timeline, 318_000_000, 2, 1_768_041_600,
            "屏幕录制", "Miao", "教程素材", &["视频", "录制"],
            "内部使用", StorageLocation::managed("managed/blobs/1d/desk.mp4"),
            Some("1920 × 1080"), Some("12:08"),
        ),
        asset(
            "room-tone.wav", "房间底噪", "audio/wav", AssetKind::Audio,
            ThumbShape::Waveform, 96_400_000, 1, 1_767_955_200,
            "录音", "阿舟", "声音样本", &["音频", "环境"],
            "CC BY 4.0", StorageLocation::managed("managed/blobs/6e/room.wav"),
            None, Some("03:21"),
        ),
        asset(
            "ui-theme-notes.aiff", "界面提示音", "audio/aiff", AssetKind::Audio,
            ThumbShape::MusicNote, 2_400_000, 1, 1_767_868_800,
            "手工制作", "Miao", "声音样本", &["音频", "短音"],
            "未标注", StorageLocation::managed("managed/blobs/0f/note.aiff"),
            None, Some("00:04"),
        ),
        asset(
            "meow-design-notes.pdf", "Meow 设计笔记", "application/pdf", AssetKind::Document,
            ThumbShape::TextPage, 8_600_000, 5, 1_767_782_400,
            "网页下载", "设计组", "文档", &["文档", "规范"],
            "内部使用", StorageLocation::managed("managed/blobs/b2/notes.pdf"),
            None, None,
        ),
        asset(
            "asset-ledger.xlsx", "资产清单", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            AssetKind::Document, ThumbShape::TablePage, 1_280_000, 2, 1_767_696_000,
            "手工制作", "Miao", "文档", &["文档", "表格"],
            "内部使用", StorageLocation::reference("/Users/miaoer/Documents/asset-ledger.xlsx"),
            None, None,
        ),
        asset(
            "source-archive.zip", "素材归档 2026-01", "application/zip", AssetKind::Other,
            ThumbShape::Archive, 1_260_000_000, 1, 1_767_609_600,
            "批量导入", "系统", "归档", &["归档"],
            "未标注", StorageLocation::managed("managed/blobs/f1/archive.zip"),
            None, None,
        ),
        asset(
            "type-specimen.svg", "字形样张", "image/svg+xml", AssetKind::Other,
            ThumbShape::FontSheet, 640_000, 3, 1_767_523_200,
            "手工制作", "设计组", "文档", &["排版", "收藏"],
            "CC0", StorageLocation::managed("managed/blobs/88/specimen.svg"),
            Some("1600 × 900"), None,
        ),
    ]
}

pub fn kind_counts(assets: &[MockAsset]) -> [(AssetKind, usize); 5] {
    let kinds = [
        AssetKind::Image,
        AssetKind::Video,
        AssetKind::Audio,
        AssetKind::Document,
        AssetKind::Other,
    ];
    let mut counts = [0usize; 5];
    for item in assets {
        if let Some(index) = kinds.iter().position(|kind| *kind == item.kind) {
            counts[index] += 1;
        }
    }
    let mut out = [(AssetKind::Image, 0usize); 5];
    for (slot, (kind, count)) in out.iter_mut().zip(kinds.into_iter().zip(counts)) {
        *slot = (kind, count);
    }
    out
}

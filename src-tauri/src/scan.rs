use rayon::prelude::*;
use serde::Serialize;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "ico", "avif", "heic", "heif", "svg",
];
const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mov", "webm", "ogv"];
const EXIF_EXTS: &[&str] = &["jpg", "jpeg", "tif", "tiff", "heic", "heif"];

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Video,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    path: String,
    name: String,
    kind: Kind,
    size: u64,
    modified: u64,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
pub struct ExifField {
    label: &'static str,
    value: String,
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let ext = extension(path);
    if IMAGE_EXTS.contains(&ext.as_str()) {
        Some(Kind::Image)
    } else if VIDEO_EXTS.contains(&ext.as_str()) {
        Some(Kind::Video)
    } else {
        None
    }
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

pub fn orientation(path: &Path) -> u32 {
    if !EXIF_EXTS.contains(&extension(path).as_str()) {
        return 1;
    }
    File::open(path)
        .ok()
        .and_then(|f| {
            exif::Reader::new()
                .read_from_container(&mut BufReader::new(f))
                .ok()
        })
        .and_then(|exif| {
            exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
        })
        .unwrap_or(1)
}

fn describe(path: PathBuf, kind: Kind) -> Option<MediaItem> {
    let meta = std::fs::metadata(&path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let (mut width, mut height) = match kind {
        Kind::Image => imagesize::size(&path)
            .map(|s| (s.width as u32, s.height as u32))
            .unwrap_or((0, 0)),
        Kind::Video => crate::video::dimensions(&path, &extension(&path)).unwrap_or((0, 0)),
    };
    if kind == Kind::Image && matches!(orientation(&path), 5..=8) {
        std::mem::swap(&mut width, &mut height);
    }

    Some(MediaItem {
        name: path.file_name()?.to_string_lossy().into_owned(),
        path: path.to_string_lossy().into_owned(),
        kind,
        size: meta.len(),
        modified,
        width,
        height,
    })
}

pub fn scan(dir: &Path, recursive: bool) -> Result<Vec<MediaItem>, String> {
    let walker = WalkDir::new(dir)
        .min_depth(1)
        .max_depth(if recursive { usize::MAX } else { 1 })
        .into_iter()
        .filter_entry(|e| !is_hidden(e.path()));

    let mut first_error = None;
    let candidates: Vec<(PathBuf, Kind)> = walker
        .filter_map(|entry| match entry {
            Ok(e) => Some(e),
            Err(e) => {
                first_error.get_or_insert(e);
                None
            }
        })
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| kind_of(e.path()).map(|k| (e.into_path(), k)))
        .collect();

    if candidates.is_empty() {
        if let Some(error) = first_error {
            return Err(error
                .io_error()
                .map(|e| e.to_string())
                .unwrap_or_else(|| error.to_string()));
        }
    }

    Ok(candidates
        .into_par_iter()
        .filter_map(|(path, kind)| describe(path, kind))
        .collect())
}

pub fn exif_fields(path: &Path) -> Vec<ExifField> {
    use exif::{In, Tag};
    const WANTED: &[(Tag, &str)] = &[
        (Tag::Make, "Make"),
        (Tag::Model, "Camera"),
        (Tag::LensModel, "Lens"),
        (Tag::FocalLength, "Focal length"),
        (Tag::FNumber, "Aperture"),
        (Tag::ExposureTime, "Shutter"),
        (Tag::PhotographicSensitivity, "ISO"),
        (Tag::ExposureBiasValue, "Exposure bias"),
        (Tag::DateTimeOriginal, "Taken"),
        (Tag::Software, "Software"),
    ];

    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(exif) = exif::Reader::new().read_from_container(&mut BufReader::new(file)) else {
        return Vec::new();
    };

    WANTED
        .iter()
        .filter_map(|(tag, label)| {
            let field = exif.get_field(*tag, In::PRIMARY)?;
            let value = field
                .display_value()
                .with_unit(&exif)
                .to_string()
                .trim_matches('"')
                .trim()
                .to_string();
            (!value.is_empty()).then_some(ExifField { label, value })
        })
        .collect()
}

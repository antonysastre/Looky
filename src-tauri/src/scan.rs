use rayon::prelude::*;
use serde::Serialize;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "ico", "avif", "heic", "heif",
    "svg", "nef", "dng",
];
const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mov", "webm", "ogv"];
const EXIF_EXTS: &[&str] = &["jpg", "jpeg", "tif", "tiff", "heic", "heif", "nef", "dng"];
const TIFF_EXIF_HEAD: u64 = 1024 * 1024;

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
    fps: f32,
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

pub fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

fn has_exif(path: &Path) -> bool {
    EXIF_EXTS.contains(&extension(path).as_str())
}

pub fn orientation(path: &Path) -> u32 {
    if !has_exif(path) {
        return 1;
    }
    File::open(path)
        .map(|f| orientation_in(path, &mut BufReader::new(f)))
        .unwrap_or(1)
}

pub fn read_exif(reader: &mut (impl BufRead + Seek)) -> Option<exif::Exif> {
    let head = reader.fill_buf().ok()?;
    if !(head.starts_with(b"II*\0") || head.starts_with(b"MM\0*")) {
        return exif::Reader::new().read_from_container(reader).ok();
    }
    let mut data = Vec::new();
    reader.take(TIFF_EXIF_HEAD).read_to_end(&mut data).ok()?;
    exif::Reader::new()
        .continue_on_error(true)
        .read_raw(data)
        .or_else(|e| e.distill_partial_result(|_| {}))
        .ok()
}

pub fn orientation_in(path: &Path, reader: &mut (impl BufRead + Seek)) -> u32 {
    if !has_exif(path) {
        return 1;
    }
    read_exif(reader)
        .and_then(|exif| {
            exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
        })
        .unwrap_or(1)
}

fn describe(path: PathBuf, kind: Kind) -> Option<MediaItem> {
    let meta = std::fs::metadata(&path)
        .ok()
        .filter(|meta| meta.len() > 0)?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let raw = kind == Kind::Image && crate::raw::is_raw(&path);
    let mut fps = 0.0;
    let (mut width, mut height) = match kind {
        Kind::Image if raw => crate::raw::inspect(&path)
            .and_then(|r| r.display_size())
            .unwrap_or((0, 0)),
        Kind::Image => imagesize::size(&path)
            .map(|s| (s.width as u32, s.height as u32))
            .unwrap_or((0, 0)),
        Kind::Video => match crate::video::inspect(&path, &extension(&path)) {
            Some(info) => {
                fps = info.fps;
                (info.width, info.height)
            }
            None => (0, 0),
        },
    };
    if kind == Kind::Image && !raw && matches!(orientation(&path), 5..=8) {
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
        fps,
    })
}

pub fn scan(
    dir: &Path,
    recursive: bool,
    on_progress: impl Fn(usize, usize) + Sync,
) -> Result<Vec<MediaItem>, String> {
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

    let total = candidates.len();
    let done = AtomicUsize::new(0);
    let describe_one = |(path, kind): (PathBuf, Kind)| {
        let item = describe(path, kind);
        on_progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
        item
    };
    Ok(if crate::disk::is_external(dir) {
        candidates
            .into_iter()
            .filter_map(|candidate| {
                let _io = crate::disk::take(crate::disk::Priority::Background);
                describe_one(candidate)
            })
            .collect()
    } else {
        candidates
            .into_par_iter()
            .filter_map(describe_one)
            .collect()
    })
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
    let Some(exif) = read_exif(&mut BufReader::new(file)) else {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_files_are_not_listed() {
        let root = std::env::temp_dir().join(format!("looky-scan-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("reserved.mp4"), b"").unwrap();
        std::fs::write(root.join("a.jpg"), b"x").unwrap();

        let items = scan(&root, false, |_, _| {});
        std::fs::remove_dir_all(&root).unwrap();

        let names: Vec<_> = items.unwrap().into_iter().map(|item| item.name).collect();
        assert_eq!(names, ["a.jpg"]);
    }
}

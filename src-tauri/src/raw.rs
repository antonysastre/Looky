use crate::disk::Priority;
use crate::jobs::Job;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};

pub const RAW_EXTS: &[&str] = &["nef", "dng"];

const MAX_IFDS: usize = 64;
const MAX_ENTRIES: u16 = 1024;
const MAX_VALUES: u32 = 64;
const MAX_MARKERS: usize = 64;
const BLOCK: u64 = 64 * 1024;
const NEAR_FULL: f64 = 0.9;
const WANTED: &[u16] = &[
    0x00FE, 0x0100, 0x0101, 0x0103, 0x0111, 0x0112, 0x0117, 0x014A, 0x0201, 0x0202, 0xC620,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preview {
    offset: u64,
    length: u64,
    pub width: u32,
    pub height: u32,
}

pub struct Raw {
    pub orientation: u32,
    previews: Vec<Preview>,
    size: Option<(u32, u32)>,
}

pub fn is_raw(path: &Path) -> bool {
    RAW_EXTS.contains(&crate::scan::extension(path).as_str())
}

impl Raw {
    fn largest(&self) -> Option<Preview> {
        self.previews.last().copied()
    }

    fn full_preview(&self) -> Option<Preview> {
        let preview = self.largest()?;
        match self.size {
            Some((w, h))
                if (preview.width.max(preview.height) as f64) < NEAR_FULL * w.max(h) as f64 =>
            {
                None
            }
            _ => Some(preview),
        }
    }

    pub fn thumbnail_preview(&self, bw: u32, bh: u32) -> Option<Preview> {
        self.previews
            .iter()
            .find(|p| p.width >= bw || p.height >= bh)
            .copied()
            .or_else(|| self.largest())
    }

    pub fn display_size(&self) -> Option<(u32, u32)> {
        let (w, h) = self
            .full_preview()
            .map(|p| (p.width, p.height))
            .or(self.size)?;
        Some(if matches!(self.orientation, 5..=8) {
            (h, w)
        } else {
            (w, h)
        })
    }
}

struct Tiff {
    file: File,
    len: u64,
    big_endian: bool,
    blocks: HashMap<u64, Vec<u8>>,
}

impl Tiff {
    fn read(&mut self, offset: u64, buf: &mut [u8]) -> Option<()> {
        if offset.checked_add(buf.len() as u64)? > self.len {
            return None;
        }
        let mut pos = offset;
        let mut filled = 0;
        while filled < buf.len() {
            let index = pos / BLOCK;
            let start = (pos - index * BLOCK) as usize;
            let block = self.block(index)?;
            let take = block.len().checked_sub(start)?.min(buf.len() - filled);
            if take == 0 {
                return None;
            }
            buf[filled..filled + take].copy_from_slice(&block[start..start + take]);
            filled += take;
            pos += take as u64;
        }
        Some(())
    }

    fn block(&mut self, index: u64) -> Option<&[u8]> {
        if !self.blocks.contains_key(&index) {
            let start = index * BLOCK;
            let mut data = vec![0u8; BLOCK.min(self.len.checked_sub(start)?) as usize];
            self.file.seek(SeekFrom::Start(start)).ok()?;
            self.file.read_exact(&mut data).ok()?;
            self.blocks.insert(index, data);
        }
        self.blocks.get(&index).map(Vec::as_slice)
    }

    fn u16(&mut self, offset: u64) -> Option<u16> {
        let mut b = [0u8; 2];
        self.read(offset, &mut b)?;
        Some(if self.big_endian {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    }

    fn u32(&mut self, offset: u64) -> Option<u32> {
        let mut b = [0u8; 4];
        self.read(offset, &mut b)?;
        Some(if self.big_endian {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    }

    fn values(&mut self, entry: u64) -> Option<Vec<u32>> {
        let kind = self.u16(entry + 2)?;
        let count = self.u32(entry + 4)?;
        let size: u64 = match kind {
            3 => 2,
            4 | 13 => 4,
            5 => 8,
            _ => return None,
        };
        let base = if size * count as u64 <= 4 {
            entry + 8
        } else {
            self.u32(entry + 8)? as u64
        };
        (0..count.min(MAX_VALUES) as u64)
            .map(|i| match kind {
                3 => self.u16(base + 2 * i).map(u32::from),
                5 => {
                    let n = self.u32(base + 8 * i)?;
                    let d = self.u32(base + 8 * i + 4)?;
                    Some(n.checked_div(d).unwrap_or(0))
                }
                _ => self.u32(base + 4 * i),
            })
            .collect()
    }

    fn jpeg_size(&mut self, offset: u64, length: u64) -> Option<(u32, u32)> {
        let end = offset.checked_add(length)?.min(self.len);
        let mut head = [0u8; 2];
        self.read(offset, &mut head)?;
        if head != [0xFF, 0xD8] {
            return None;
        }
        let mut pos = offset + 2;
        for _ in 0..MAX_MARKERS {
            let mut marker = [0u8; 4];
            self.read(pos, &mut marker)?;
            if marker[0] != 0xFF {
                return None;
            }
            if marker[1] == 0xFF {
                pos += 1;
                continue;
            }
            match marker[1] {
                0xC0..=0xC2 => {
                    let mut sof = [0u8; 4];
                    self.read(pos + 5, &mut sof)?;
                    let height = u16::from_be_bytes([sof[0], sof[1]]) as u32;
                    let width = u16::from_be_bytes([sof[2], sof[3]]) as u32;
                    return (width > 0 && height > 0).then_some((width, height));
                }
                0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD9 | 0xDA => return None,
                _ => {
                    pos += 2 + u16::from_be_bytes([marker[2], marker[3]]) as u64;
                    if pos >= end {
                        return None;
                    }
                }
            }
        }
        None
    }
}

pub fn inspect(path: &Path) -> Option<Raw> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut tiff = Tiff {
        file,
        len,
        big_endian: false,
        blocks: HashMap::new(),
    };
    let mut order = [0u8; 2];
    tiff.read(0, &mut order)?;
    tiff.big_endian = match &order {
        b"II" => false,
        b"MM" => true,
        _ => return None,
    };
    if tiff.u16(2)? != 42 {
        return None;
    }

    let mut raw = Raw {
        orientation: 1,
        previews: Vec::new(),
        size: None,
    };
    let mut seen = HashSet::new();
    let mut queue = vec![(tiff.u32(4)? as u64, true)];
    let mut first = true;
    while let Some((offset, chain)) = queue.pop() {
        if offset == 0 || seen.len() >= MAX_IFDS || !seen.insert(offset) {
            continue;
        }
        let Some(tags) = read_ifd(&mut tiff, offset) else {
            continue;
        };
        let get = |tag: u16| tags.get(&tag).and_then(|v| v.first().copied());
        if first {
            raw.orientation = get(0x0112).filter(|o| (1..=8).contains(o)).unwrap_or(1);
            first = false;
        }
        let subfile = get(0x00FE).unwrap_or(0);
        let compression = get(0x0103).unwrap_or(1);

        let candidate = match (get(0x0201), get(0x0202)) {
            (Some(o), Some(l)) => Some((o, l)),
            _ if subfile & 1 == 1 && matches!(compression, 6 | 7) => {
                match (tags.get(&0x0111), tags.get(&0x0117)) {
                    (Some(o), Some(l)) if o.len() == 1 && l.len() == 1 => Some((o[0], l[0])),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some((o, l)) = candidate {
            if let Some((width, height)) = tiff.jpeg_size(o as u64, l as u64) {
                raw.previews.push(Preview {
                    offset: o as u64,
                    length: l as u64,
                    width,
                    height,
                });
            }
        } else if subfile & 1 == 0 {
            let crop = tags
                .get(&0xC620)
                .filter(|v| v.len() == 2 && v[0] > 0 && v[1] > 0)
                .map(|v| (v[0], v[1]));
            let size = crop.or_else(|| Some((get(0x0100)?, get(0x0101)?)));
            if let Some((w, h)) = size {
                if raw
                    .size
                    .is_none_or(|(rw, rh)| w as u64 * h as u64 > rw as u64 * rh as u64)
                {
                    raw.size = Some((w, h));
                }
            }
        }

        for sub in tags.get(&0x014A).cloned().unwrap_or_default() {
            queue.push((sub as u64, false));
        }
        if chain {
            let count = tiff.u16(offset).unwrap_or(0) as u64;
            if let Some(next) = tiff.u32(offset + 2 + 12 * count) {
                queue.push((next as u64, true));
            }
        }
    }
    raw.previews
        .sort_by_key(|p| p.width as u64 * p.height as u64);
    raw.previews.dedup();
    Some(raw)
}

fn read_ifd(tiff: &mut Tiff, offset: u64) -> Option<HashMap<u16, Vec<u32>>> {
    let count = tiff.u16(offset)?;
    if count > MAX_ENTRIES {
        return None;
    }
    let mut tags = HashMap::new();
    for i in 0..count as u64 {
        let entry = offset + 2 + 12 * i;
        let tag = tiff.u16(entry)?;
        if WANTED.contains(&tag) {
            if let Some(values) = tiff.values(entry) {
                tags.insert(tag, values);
            }
        }
    }
    Some(tags)
}

pub fn read_preview(path: &Path, preview: &Preview) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(preview.offset)).ok()?;
    let mut bytes = vec![0u8; usize::try_from(preview.length).ok()?];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

pub fn full_jpeg(path: &Path, cache: &Path, key: &str) -> Option<Vec<u8>> {
    let (jpeg, orientation) = base_jpeg(path, cache, key, None)?;
    Some(with_orientation(jpeg, orientation))
}

pub fn extract_jpeg(path: &Path, cache: &Path, key: &str, job: &Job) -> Option<Vec<u8>> {
    let (jpeg, orientation) = base_jpeg(path, cache, key, Some(job))?;
    Some(match exif_segment(path, orientation) {
        Some(segment) => insert_segment(&strip_exif(&jpeg), &segment),
        None => with_orientation(jpeg, orientation),
    })
}

fn base_jpeg(path: &Path, cache: &Path, key: &str, job: Option<&Job>) -> Option<(Vec<u8>, u32)> {
    let priority = if job.is_some() {
        Priority::Background
    } else {
        Priority::Urgent
    };
    let (raw, full) = {
        let _io = crate::disk::turn(path, priority);
        let raw = inspect(path)?;
        let full = raw.full_preview().and_then(|p| read_preview(path, &p));
        (raw, full)
    };
    if let Some(bytes) = full {
        return Some((bytes, raw.orientation));
    }
    let cached = cache.join(format!("{key}.full"));
    let rendered = match std::fs::read(&cached) {
        Ok(bytes) => {
            let _ = File::options()
                .write(true)
                .open(&cached)
                .and_then(|f| f.set_modified(std::time::SystemTime::now()));
            Some(bytes)
        }
        Err(_) => render(path, cache, priority, job).inspect(|bytes| {
            if job.is_some() {
                return;
            }
            let tmp = cache.join(format!("{key}.full.tmp"));
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &cached);
            }
        }),
    };
    if let Some(bytes) = rendered {
        let rotated = matches!(raw.orientation, 5..=8)
            && imagesize::blob_size(&bytes)
                .ok()
                .zip(raw.size)
                .is_some_and(|(s, (w, h))| (s.width > s.height) != (w > h));
        return Some((bytes, if rotated { 1 } else { raw.orientation }));
    }
    if job.is_some() {
        return None;
    }
    let _io = crate::disk::turn(path, priority);
    raw.largest()
        .and_then(|p| read_preview(path, &p))
        .map(|b| (b, raw.orientation))
}

fn render(path: &Path, cache: &Path, priority: Priority, job: Option<&Job>) -> Option<Vec<u8>> {
    let scratch = crate::thumbs::Scratch::new(cache)?;
    let out = scratch.path("render.jpg");
    crate::thumbs::with_local(path, cache, priority, |source| {
        let child = Command::new("/usr/bin/sips")
            .args(["-s", "format", "jpeg", "-s", "formatOptions", "90"])
            .arg(source)
            .arg("--out")
            .arg(&out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        crate::jobs::wait(job, child).ok().filter(|s| s.success())
    })?;
    std::fs::read(&out).ok()
}

fn exif_segment(path: &Path, orientation: u32) -> Option<Vec<u8>> {
    use exif::{experimental::Writer, Context, Field, In, Tag, Value};
    const TIFF_TAGS: &[Tag] = &[
        Tag::Make,
        Tag::Model,
        Tag::Software,
        Tag::DateTime,
        Tag::Artist,
        Tag::Copyright,
        Tag::ImageDescription,
    ];
    const SKIPPED: &[Tag] = &[Tag::MakerNote, Tag::PixelXDimension, Tag::PixelYDimension];

    let exif = {
        let _io = crate::disk::exclusive(path);
        let file = File::open(path).ok()?;
        crate::scan::read_exif(&mut std::io::BufReader::new(file))?
    };
    let mut fields: Vec<Field> = exif
        .fields()
        .filter(|f| f.ifd_num == In::PRIMARY && !matches!(f.value, Value::Unknown(..)))
        .filter(|f| match f.tag.context() {
            Context::Tiff => TIFF_TAGS.contains(&f.tag),
            Context::Exif => !SKIPPED.contains(&f.tag),
            Context::Gps => true,
            _ => false,
        })
        .cloned()
        .collect();
    fields.push(Field {
        tag: Tag::Orientation,
        ifd_num: In::PRIMARY,
        value: Value::Short(vec![orientation as u16]),
    });
    let mut writer = Writer::new();
    for field in &fields {
        writer.push_field(field);
    }
    let mut tiff = std::io::Cursor::new(Vec::new());
    writer.write(&mut tiff, false).ok()?;
    let tiff = tiff.into_inner();
    let length = u16::try_from(tiff.len() + 8).ok()?;
    let mut segment = vec![0xFF, 0xE1];
    segment.extend_from_slice(&length.to_be_bytes());
    segment.extend_from_slice(b"Exif\0\0");
    segment.extend_from_slice(&tiff);
    Some(segment)
}

fn strip_exif(jpeg: &[u8]) -> Vec<u8> {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return jpeg.to_vec();
    }
    let mut out = Vec::with_capacity(jpeg.len());
    out.extend_from_slice(&jpeg[..2]);
    let mut pos = 2;
    while pos + 4 <= jpeg.len() && jpeg[pos] == 0xFF {
        let marker = jpeg[pos + 1];
        if marker == 0xDA || !(0xE0..=0xFE).contains(&marker) && marker != 0xDB && marker != 0xC4 {
            break;
        }
        let end = pos + 2 + u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]) as usize;
        if end < pos + 4 || end > jpeg.len() {
            break;
        }
        let is_exif = marker == 0xE1 && jpeg[pos + 4..end].starts_with(b"Exif\0\0");
        if !is_exif {
            out.extend_from_slice(&jpeg[pos..end]);
        }
        pos = end;
    }
    out.extend_from_slice(&jpeg[pos..]);
    out
}

fn insert_segment(jpeg: &[u8], segment: &[u8]) -> Vec<u8> {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return jpeg.to_vec();
    }
    let mut out = Vec::with_capacity(jpeg.len() + segment.len());
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(segment);
    out.extend_from_slice(&jpeg[2..]);
    out
}

pub fn with_orientation(jpeg: Vec<u8>, orientation: u32) -> Vec<u8> {
    if !(2..=8).contains(&orientation) {
        return jpeg;
    }
    let mut segment = vec![0xFF, 0xE1, 0x00, 0x22];
    segment.extend_from_slice(b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01");
    segment.extend_from_slice(&(orientation as u16).to_be_bytes());
    segment.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    insert_segment(&jpeg, &segment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_segment_is_well_formed() {
        let jpeg = with_orientation(vec![0xFF, 0xD8, 0xFF, 0xD9], 6);
        assert_eq!(&jpeg[2..4], &[0xFF, 0xE1]);
        let length = u16::from_be_bytes([jpeg[4], jpeg[5]]) as usize;
        assert_eq!(length, jpeg.len() - 2 - 2 - 2);
        assert_eq!(&jpeg[6..12], b"Exif\0\0");
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]);
        let exif = &jpeg[12..4 + length];
        assert_eq!(u16::from_be_bytes([exif[18], exif[19]]), 6);
    }

    #[test]
    fn strip_exif_survives_a_segment_shorter_than_its_header() {
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x00, 0xFF, 0xD9];
        assert_eq!(strip_exif(&jpeg), jpeg);
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x01, 0xFF, 0xD9];
        assert_eq!(strip_exif(&jpeg), jpeg);
    }

    #[test]
    fn upright_jpeg_is_untouched() {
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xD9];
        assert_eq!(with_orientation(jpeg.clone(), 1), jpeg);
    }
}

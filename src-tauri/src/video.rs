use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const ISO_BMFF_EXTS: &[&str] = &["mp4", "m4v", "mov"];
const MAX_BOXES: usize = 4096;

struct BoxRange {
    kind: [u8; 4],
    body: u64,
    end: u64,
}

pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
}

pub fn inspect(path: &Path, ext: &str) -> Option<VideoInfo> {
    if !ISO_BMFF_EXTS.contains(&ext) {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let moov = children(&mut file, 0, len)
        .into_iter()
        .find(|b| &b.kind == b"moov")?;

    children(&mut file, moov.body, moov.end)
        .into_iter()
        .filter(|b| &b.kind == b"trak")
        .find_map(|trak| {
            let boxes = children(&mut file, trak.body, trak.end);
            let tkhd = boxes.iter().find(|b| &b.kind == b"tkhd")?;
            let (width, height) = track_size(&mut file, tkhd.body)?;
            let fps = boxes
                .iter()
                .find(|b| &b.kind == b"mdia")
                .and_then(|mdia| frame_rate(&mut file, mdia))
                .unwrap_or(0.0);
            Some(VideoInfo { width, height, fps })
        })
}

fn child(file: &mut File, parent: &BoxRange, kind: &[u8; 4]) -> Option<BoxRange> {
    children(file, parent.body, parent.end)
        .into_iter()
        .find(|b| &b.kind == kind)
}

fn frame_rate(file: &mut File, mdia: &BoxRange) -> Option<f32> {
    let mdhd = child(file, mdia, b"mdhd")?;
    let minf = child(file, mdia, b"minf")?;
    let stbl = child(file, &minf, b"stbl")?;
    let stsz = child(file, &stbl, b"stsz")?;
    let (timescale, duration) = media_time(file, mdhd.body)?;
    let mut head = [0u8; 12];
    file.seek(SeekFrom::Start(stsz.body)).ok()?;
    file.read_exact(&mut head).ok()?;
    let samples = u32::from_be_bytes([head[8], head[9], head[10], head[11]]);
    (timescale > 0 && duration > 0 && samples > 1)
        .then(|| (samples as f64 * timescale as f64 / duration as f64) as f32)
}

fn media_time(file: &mut File, body: u64) -> Option<(u32, u64)> {
    let mut version = [0u8; 4];
    file.seek(SeekFrom::Start(body)).ok()?;
    file.read_exact(&mut version).ok()?;
    if version[0] == 1 {
        let mut rest = [0u8; 28];
        file.read_exact(&mut rest).ok()?;
        let timescale = u32::from_be_bytes([rest[16], rest[17], rest[18], rest[19]]);
        let duration = u64::from_be_bytes(rest[20..28].try_into().ok()?);
        Some((timescale, duration))
    } else {
        let mut rest = [0u8; 16];
        file.read_exact(&mut rest).ok()?;
        let timescale = u32::from_be_bytes([rest[8], rest[9], rest[10], rest[11]]);
        let duration = u32::from_be_bytes([rest[12], rest[13], rest[14], rest[15]]) as u64;
        Some((timescale, duration))
    }
}

fn children(file: &mut File, start: u64, end: u64) -> Vec<BoxRange> {
    let mut boxes = Vec::new();
    let mut pos = start;
    while pos + 8 <= end && boxes.len() < MAX_BOXES {
        let mut header = [0u8; 8];
        if file.seek(SeekFrom::Start(pos)).is_err() || file.read_exact(&mut header).is_err() {
            break;
        }
        let kind = [header[4], header[5], header[6], header[7]];
        let (size, header_len) =
            match u32::from_be_bytes([header[0], header[1], header[2], header[3]]) {
                0 => (end - pos, 8),
                1 => {
                    let mut large = [0u8; 8];
                    if file.read_exact(&mut large).is_err() {
                        break;
                    }
                    (u64::from_be_bytes(large), 16)
                }
                n => (n as u64, 8),
            };
        if size < header_len || pos + size > end {
            break;
        }
        boxes.push(BoxRange {
            kind,
            body: pos + header_len,
            end: pos + size,
        });
        pos += size;
    }
    boxes
}

fn track_size(file: &mut File, body: u64) -> Option<(u32, u32)> {
    let mut version = [0u8; 4];
    file.seek(SeekFrom::Start(body)).ok()?;
    file.read_exact(&mut version).ok()?;
    let times = if version[0] == 1 { 32 } else { 20 };
    file.seek(SeekFrom::Current(times + 16)).ok()?;

    let mut rest = [0u8; 44];
    file.read_exact(&mut rest).ok()?;
    let word = |i: usize| i32::from_be_bytes([rest[i], rest[i + 1], rest[i + 2], rest[i + 3]]);
    let (a, b) = (word(0), word(4));
    let width = (word(36) as u32) >> 16;
    let height = (word(40) as u32) >> 16;
    if width == 0 || height == 0 {
        return None;
    }
    let quarter_turn = a == 0 && b != 0;
    Some(if quarter_turn {
        (height, width)
    } else {
        (width, height)
    })
}

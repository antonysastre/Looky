use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use tauri::http::{response::Builder, Response, StatusCode};

const MAX_CHUNK: u64 = 16 * 1024 * 1024;

pub fn respond(path: &Path, range: Option<&str>) -> Response<Vec<u8>> {
    serve(path, range).unwrap_or_else(|_| builder(StatusCode::NOT_FOUND).body(Vec::new()).unwrap())
}

pub fn denied() -> Response<Vec<u8>> {
    builder(StatusCode::FORBIDDEN).body(Vec::new()).unwrap()
}

fn serve(path: &Path, range: Option<&str>) -> std::io::Result<Response<Vec<u8>>> {
    let _io = crate::disk::urgent(path);
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mime = mime_of(path);
    if len == 0 {
        return Ok(builder(StatusCode::OK)
            .header("Content-Type", mime)
            .header("Content-Length", "0")
            .body(Vec::new())
            .unwrap());
    }
    if range.is_none() && mime.starts_with("image/") {
        let mut body = Vec::with_capacity(len as usize);
        file.read_to_end(&mut body)?;
        return Ok(builder(StatusCode::OK)
            .header("Content-Type", mime)
            .header("Content-Length", body.len().to_string())
            .body(body)
            .unwrap());
    }
    let (start, end) = range
        .and_then(|r| parse_range(r, len))
        .unwrap_or((0, len - 1));
    if start >= len || end < start {
        return Ok(builder(StatusCode::RANGE_NOT_SATISFIABLE)
            .header("Content-Range", format!("bytes */{len}"))
            .body(Vec::new())
            .unwrap());
    }
    let end = end.min(len - 1).min(start + MAX_CHUNK - 1);
    let mut body = vec![0u8; (end - start + 1) as usize];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut body)?;
    Ok(builder(StatusCode::PARTIAL_CONTENT)
        .header("Content-Type", mime)
        .header("Content-Range", format!("bytes {start}-{end}/{len}"))
        .header("Content-Length", body.len().to_string())
        .body(body)
        .unwrap())
}

fn builder(status: StatusCode) -> Builder {
    Response::builder()
        .status(status)
        .header("Accept-Ranges", "bytes")
        .header("Access-Control-Allow-Origin", "*")
}

fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    match (a.is_empty(), b.is_empty()) {
        (false, true) => Some((a.parse().ok()?, len.saturating_sub(1))),
        (false, false) => Some((a.parse().ok()?, b.parse().ok()?)),
        (true, false) => {
            let suffix: u64 = b.parse().ok()?;
            (suffix > 0).then(|| (len.saturating_sub(suffix), len.saturating_sub(1)))
        }
        (true, true) => None,
    }
}

fn mime_of(path: &Path) -> &'static str {
    match crate::scan::extension(path).as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

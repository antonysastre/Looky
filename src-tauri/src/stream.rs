use crate::disk::Priority;
use crate::ffmpeg::DISK_FULL;
use crate::sync::lock;
use crate::thumbs::Scratch;
use std::collections::HashMap;
use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const FIRST_CHUNK: usize = 256 * 1024;
const MAX_CHUNK: usize = 4 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 64;
const MAX_REQUEST: u64 = 16 * 1024;
const REQUEST_LIMIT: Duration = Duration::from_secs(10);
const STALLED_LIMIT: Duration = Duration::from_secs(300);

static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

struct Connection;

impl Connection {
    fn open() -> Option<Self> {
        if CONNECTIONS.fetch_add(1, Ordering::Relaxed) < MAX_CONNECTIONS {
            Some(Self)
        } else {
            CONNECTIONS.fetch_sub(1, Ordering::Relaxed);
            None
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        CONNECTIONS.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Server {
    port: u16,
    files: Mutex<HashMap<String, PathBuf>>,
    keys: RandomState,
}

fn server() -> Option<&'static Server> {
    static SERVER: OnceLock<Option<Server>> = OnceLock::new();
    SERVER
        .get_or_init(|| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
            let port = listener.local_addr().ok()?.port();
            std::thread::Builder::new()
                .name("card-stream".into())
                .spawn(move || {
                    for stream in listener.incoming().flatten() {
                        let Some(connection) = Connection::open() else {
                            continue;
                        };
                        let _ = std::thread::Builder::new()
                            .name("card-stream-conn".into())
                            .spawn(move || {
                                let _connection = connection;
                                let _ = serve(stream);
                            });
                    }
                })
                .ok()?;
            Some(Server {
                port,
                files: Mutex::new(HashMap::new()),
                keys: RandomState::new(),
            })
        })
        .as_ref()
}

pub struct Input {
    arg: String,
    token: Option<String>,
}

impl Input {
    pub fn new(path: &Path) -> Self {
        let local = Self {
            arg: path.to_string_lossy().into_owned(),
            token: None,
        };
        if !crate::disk::is_external(path) {
            return local;
        }
        let Some(server) = server() else {
            return local;
        };
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let token = format!(
            "{:016x}",
            server
                .keys
                .hash_one((std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)))
        );
        lock(&server.files).insert(token.clone(), path.to_path_buf());
        Self {
            arg: format!("http://127.0.0.1:{}/{token}", server.port),
            token: Some(token),
        }
    }

    pub fn arg(&self) -> &str {
        &self.arg
    }

    pub fn is_streamed(&self) -> bool {
        self.token.is_some()
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        if let (Some(token), Some(server)) = (&self.token, server()) {
            lock(&server.files).remove(token);
        }
    }
}

fn serve(stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(REQUEST_LIMIT))?;
    stream.set_write_timeout(Some(STALLED_LIMIT))?;
    let mut reader = BufReader::new(stream.try_clone()?).take(MAX_REQUEST);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let token = parts
        .next()
        .unwrap_or_default()
        .trim_start_matches('/')
        .to_string();
    let mut range = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("range") {
                range = parse_range(value.trim());
            }
        }
    }
    let mut out = stream;
    let path = server().and_then(|s| lock(&s.files).get(&token).cloned());
    let Some(path) = path else {
        return out.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    };
    let mut file = File::open(&path)?;
    let len = file.metadata()?.len();
    let (start, end) = match range {
        Some((start, end)) => (start, end.unwrap_or(u64::MAX).min(len.saturating_sub(1))),
        None => (0, len.saturating_sub(1)),
    };
    if len > 0 && start >= len {
        return out.write_all(
            format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        );
    }
    let body = if len == 0 { 0 } else { end - start + 1 };
    let status = if range.is_some() {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    out.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\nContent-Length: {body}\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )?;
    if method.eq_ignore_ascii_case("HEAD") || body == 0 {
        return Ok(());
    }
    let external = crate::disk::is_external(&path);
    let mut buffer = vec![0u8; MAX_CHUNK];
    let mut chunk = FIRST_CHUNK;
    let mut pos = start;
    while pos <= end {
        let want = chunk.min((end - pos + 1) as usize);
        let read = {
            let _io = external.then(|| crate::disk::take(Priority::Background));
            file.seek(SeekFrom::Start(pos))?;
            file.read(&mut buffer[..want])?
        };
        if read == 0 {
            break;
        }
        out.write_all(&buffer[..read])?;
        pos += read as u64;
        chunk = (chunk * 2).min(MAX_CHUNK);
    }
    Ok(())
}

fn parse_range(value: &str) -> Option<(u64, Option<u64>)> {
    let (start, end) = value
        .strip_prefix("bytes=")?
        .split(',')
        .next()?
        .split_once('-')?;
    let start = start.trim().parse().ok()?;
    let end = end.trim();
    Some((
        start,
        if end.is_empty() {
            None
        } else {
            end.parse().ok()
        },
    ))
}

pub struct Output {
    target: PathBuf,
    render: PathBuf,
    _scratch: Option<Scratch>,
}

impl Output {
    pub fn new(target: PathBuf, cache: &Path) -> Self {
        let staged = target
            .parent()
            .filter(|folder| crate::disk::is_external(folder))
            .and_then(|_| Scratch::new(cache))
            .and_then(|scratch| {
                let render = scratch.path(target.file_name()?);
                Some((scratch, render))
            });
        match staged {
            Some((scratch, render)) => Self {
                target,
                render,
                _scratch: Some(scratch),
            },
            None => Self {
                render: target.clone(),
                target,
                _scratch: None,
            },
        }
    }

    pub fn render(&self) -> &Path {
        &self.render
    }

    pub fn target(&self) -> &Path {
        &self.target
    }

    pub fn publish(&self) -> Result<(), String> {
        if self.render == self.target {
            return Ok(());
        }
        crate::disk::copy_in_turns(&self.render, &self.target, Priority::Background, |_, _| {
            true
        })
        .map_err(|error| match error.raw_os_error() {
            Some(28) => DISK_FULL.to_string(),
            _ => error.to_string(),
        })?;
        let _ = std::fs::remove_file(&self.render);
        Ok(())
    }

    pub fn discard(&self) {
        let _ = std::fs::remove_file(&self.render);
        let _ = std::fs::remove_file(&self.target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_and_closed_ranges() {
        assert_eq!(parse_range("bytes=0-"), Some((0, None)));
        assert_eq!(parse_range("bytes=10-99"), Some((10, Some(99))));
        assert_eq!(parse_range("items=1-2"), None);
    }
}

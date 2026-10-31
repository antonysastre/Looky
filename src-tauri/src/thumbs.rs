use crate::scan::{extension, kind_of, orientation_in, Kind};
use image::{DynamicImage, GrayImage, ImageReader, RgbImage};
use std::fs::File;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::UNIX_EPOCH;

const BOX_W: u32 = 960;
const BOX_H: u32 = 480;
const QUALITY: u8 = 82;
const CACHE_VERSION: u32 = 2;
const CACHE_BUDGET: u64 = 1024 * 1024 * 1024;
const CACHE_FLOOR: u64 = 512 * 1024 * 1024;

type Job = Box<dyn FnOnce() + Send>;

struct Queue {
    jobs: Mutex<Vec<Job>>,
    ready: Condvar,
}

pub struct Thumbs {
    dir: PathBuf,
    queue: Arc<Queue>,
}

pub struct Thumb {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

impl Thumbs {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let sweep_dir = dir.clone();
        std::thread::spawn(move || sweep(&sweep_dir));
        let queue = Arc::new(Queue {
            jobs: Mutex::new(Vec::new()),
            ready: Condvar::new(),
        });
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 12);
        for i in 0..workers {
            let queue = queue.clone();
            std::thread::Builder::new()
                .name(format!("thumb-{i}"))
                .spawn(move || loop {
                    let job = {
                        let mut jobs = queue.jobs.lock().unwrap();
                        loop {
                            if let Some(job) = jobs.pop() {
                                break job;
                            }
                            jobs = queue.ready.wait(jobs).unwrap();
                        }
                    };
                    job();
                })
                .expect("spawn thumbnail worker");
        }
        Self { dir, queue }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn enqueue(&self, path: PathBuf, done: impl FnOnce(Option<Thumb>) + Send + 'static) {
        self.submit(move |dir| load_or_render(dir, &path), done);
    }

    pub fn enqueue_full(&self, path: PathBuf, done: impl FnOnce(Option<Thumb>) + Send + 'static) {
        self.submit(
            move |dir| {
                let _io = crate::disk::urgent(&path);
                let bytes = crate::raw::full_jpeg(&path, dir, &cache_key(&path)?)?;
                Some(Thumb {
                    mime: "image/jpeg",
                    bytes,
                })
            },
            done,
        );
    }

    fn submit(
        &self,
        work: impl FnOnce(&Path) -> Option<Thumb> + Send + 'static,
        done: impl FnOnce(Option<Thumb>) + Send + 'static,
    ) {
        let dir = self.dir.clone();
        self.queue.jobs.lock().unwrap().push(Box::new(move || {
            let thumb = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&dir)))
                .unwrap_or_default();
            done(thumb)
        }));
        self.queue.ready.notify_one();
    }
}

fn mime_of(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else {
        "image/jpeg"
    }
}

fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    let total: u64 = files.iter().map(|f| f.1).sum();
    if total <= CACHE_BUDGET {
        return;
    }
    files.sort_by_key(|f| f.0);
    let mut remaining = total;
    for (_, len, path) in files {
        if remaining <= CACHE_FLOOR {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            remaining -= len;
        }
    }
}

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for &byte in bytes {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

pub(crate) fn cache_key(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    fnv(&mut h, &CACHE_VERSION.to_le_bytes());
    fnv(&mut h, path.to_string_lossy().as_bytes());
    fnv(&mut h, &mtime.to_le_bytes());
    fnv(&mut h, &meta.len().to_le_bytes());
    Some(format!("{h:016x}"))
}

fn load_or_render(dir: &Path, path: &Path) -> Option<Thumb> {
    let key = cache_key(path)?;
    let cached = dir.join(&key);
    if let Ok(bytes) = std::fs::read(&cached) {
        let _ = File::options()
            .write(true)
            .open(&cached)
            .and_then(|f| f.set_modified(std::time::SystemTime::now()));
        return Some(Thumb {
            mime: mime_of(&bytes),
            bytes,
        });
    }

    let kind = kind_of(path)?;
    let rendered = match kind {
        Kind::Image if crate::raw::is_raw(path) => render_raw(path),
        Kind::Image => render_image(path),
        Kind::Video => None,
    };
    let bytes = rendered.or_else(|| {
        let _io = crate::disk::exclusive(path);
        match kind {
            Kind::Video => ffmpeg_frame(path),
            Kind::Image => None,
        }
        .or_else(|| system_thumbnail(path, dir, &key))
    })?;

    let tmp = dir.join(format!("{key}.tmp"));
    if std::fs::write(&tmp, &bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &cached);
    }
    Some(Thumb {
        mime: mime_of(&bytes),
        bytes,
    })
}

fn bounds(orientation: u32) -> (u32, u32) {
    if matches!(orientation, 5..=8) {
        (BOX_H, BOX_W)
    } else {
        (BOX_W, BOX_H)
    }
}

fn render_image(path: &Path) -> Option<Vec<u8>> {
    let bytes = {
        let _io = crate::disk::exclusive(path);
        std::fs::read(path).ok()?
    };
    let orient = orientation_in(path, &mut Cursor::new(&bytes));
    let (bw, bh) = bounds(orient);

    let ext = extension(path);
    let decoded = if ext == "jpg" || ext == "jpeg" {
        decode_jpeg_scaled(Cursor::new(&bytes), bw, bh).or_else(|| decode_generic(&bytes))
    } else {
        decode_generic(&bytes)
    }?;

    let thumb = if decoded.width() > bw || decoded.height() > bh {
        decoded.thumbnail(bw, bh)
    } else {
        decoded
    };
    encode(apply_orientation(thumb, orient))
}

fn render_raw(path: &Path) -> Option<Vec<u8>> {
    let (orientation, bytes) = {
        let _io = crate::disk::exclusive(path);
        let raw = crate::raw::inspect(path)?;
        let (bw, bh) = bounds(raw.orientation);
        let preview = raw.thumbnail_preview(bw, bh)?;
        (raw.orientation, crate::raw::read_preview(path, &preview)?)
    };
    let (bw, bh) = bounds(orientation);
    let decoded = decode_jpeg_scaled(Cursor::new(bytes), bw, bh)?;
    let thumb = if decoded.width() > bw || decoded.height() > bh {
        decoded.thumbnail(bw, bh)
    } else {
        decoded
    };
    encode(apply_orientation(thumb, orientation))
}

fn decode_generic(bytes: &[u8]) -> Option<DynamicImage> {
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()
}

fn decode_jpeg_scaled(reader: impl std::io::Read, bw: u32, bh: u32) -> Option<DynamicImage> {
    let mut decoder = jpeg_decoder::Decoder::new(reader);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    let scale = (bw as f32 / info.width as f32).max(bh as f32 / info.height as f32);
    let (w, h) = if scale < 1.0 {
        let tw = ((info.width as f32 * scale).ceil() as u16).max(1);
        let th = ((info.height as f32 * scale).ceil() as u16).max(1);
        decoder.scale(tw, th).ok()?
    } else {
        (info.width, info.height)
    };
    let pixels = decoder.decode().ok()?;
    let (w, h) = (w as u32, h as u32);

    use jpeg_decoder::PixelFormat;
    match decoder.info()?.pixel_format {
        PixelFormat::RGB24 => RgbImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgb8),
        PixelFormat::L8 => GrayImage::from_raw(w, h, pixels).map(DynamicImage::ImageLuma8),
        PixelFormat::L16 => {
            let bytes = pixels.chunks_exact(2).map(|c| c[0]).collect();
            GrayImage::from_raw(w, h, bytes).map(DynamicImage::ImageLuma8)
        }
        PixelFormat::CMYK32 => {
            let rgb = pixels
                .chunks_exact(4)
                .flat_map(|p| {
                    let k = p[3] as u32;
                    [
                        (p[0] as u32 * k / 255) as u8,
                        (p[1] as u32 * k / 255) as u8,
                        (p[2] as u32 * k / 255) as u8,
                    ]
                })
                .collect();
            RgbImage::from_raw(w, h, rgb).map(DynamicImage::ImageRgb8)
        }
    }
}

fn apply_orientation(img: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn encode(img: DynamicImage) -> Option<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    if img.color().has_alpha() {
        img.into_rgba8()
            .write_to(&mut out, image::ImageFormat::Png)
            .ok()?;
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY)
            .encode_image(&img.into_rgb8())
            .ok()?;
    }
    Some(out.into_inner())
}

pub(crate) fn find_binary(name: &str) -> Option<PathBuf> {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|p| p.is_file());
    if bundled.is_some() {
        return bundled;
    }
    let from_path = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default();
    from_path
        .into_iter()
        .chain(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from))
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

fn ffmpeg_frame(path: &Path) -> Option<Vec<u8>> {
    static FFMPEG: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let ffmpeg = FFMPEG.get_or_init(|| find_binary("ffmpeg")).as_ref()?;
    let scale = format!("scale=-2:'min({BOX_H},ih)'");
    ["1", "0"].iter().find_map(|seek| {
        let out = Command::new(ffmpeg)
            .args(["-v", "error", "-ss", seek, "-i"])
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &scale,
                "-q:v",
                "4",
                "-f",
                "mjpeg",
                "pipe:1",
            ])
            .output()
            .ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    })
}

#[cfg(target_os = "macos")]
fn system_thumbnail(path: &Path, dir: &Path, key: &str) -> Option<Vec<u8>> {
    let work = dir.join(format!("{key}.ql"));
    std::fs::create_dir_all(&work).ok()?;
    let status = Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", &BOX_W.to_string(), "-o"])
        .arg(&work)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let result = status.ok().filter(|s| s.success()).and_then(|_| {
        let png = std::fs::read_dir(&work)
            .ok()?
            .filter_map(Result::ok)
            .next()?;
        let img = image::open(png.path()).ok()?;
        let img = if img.height() > BOX_H {
            img.thumbnail(BOX_W, BOX_H)
        } else {
            img
        };
        encode(img)
    });
    let _ = std::fs::remove_dir_all(&work);
    result
}

#[cfg(not(target_os = "macos"))]
fn system_thumbnail(_path: &Path, _dir: &Path, _key: &str) -> Option<Vec<u8>> {
    None
}

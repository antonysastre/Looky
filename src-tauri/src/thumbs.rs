use crate::disk::Priority;
use crate::scan::{extension, kind_of, orientation_in, Kind};
use crate::sync::{lock, wait};
use image::{DynamicImage, GrayImage, ImageReader, RgbImage};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::UNIX_EPOCH;
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

const BOX_W: u32 = 960;
const BOX_H: u32 = 480;
const QUALITY: u8 = 82;
const CACHE_VERSION: u32 = 2;
const CACHE_BUDGET: u64 = 1024 * 1024 * 1024;
const CACHE_FLOOR: u64 = 512 * 1024 * 1024;
const SCRATCH: &str = "scratch";
#[cfg(target_os = "macos")]
const QUICKLOOK_LIMIT: Duration = Duration::from_secs(10);

const PREVIEWS_KEPT: usize = 4;

struct Job {
    work: Box<dyn FnOnce() -> Option<Thumb> + Send>,
    done: Box<dyn FnOnce(Option<Thumb>) + Send>,
}

impl Job {
    fn run(self) {
        let thumb =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(self.work)).unwrap_or_default();
        (self.done)(thumb)
    }

    fn skip(self) {
        (self.done)(None)
    }
}

#[derive(Default)]
struct Jobs {
    previews: VecDeque<Job>,
    thumbs: Vec<Job>,
}

impl Jobs {
    fn next(&mut self) -> Option<Job> {
        self.previews.pop_back().or_else(|| self.thumbs.pop())
    }

    fn add_preview(&mut self, job: Job) -> Option<Job> {
        self.previews.push_back(job);
        (self.previews.len() > PREVIEWS_KEPT)
            .then(|| self.previews.pop_front())
            .flatten()
    }
}

struct Queue {
    jobs: Mutex<Jobs>,
    ready: Condvar,
}

pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(cache: &Path) -> Option<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = cache.join(SCRATCH).join(format!(
            "{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).ok()?;
        Some(Self(dir))
    }

    pub(crate) fn path(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn clear_stale(scratch: &Path) {
    let own = std::process::id();
    let Ok(entries) = std::fs::read_dir(scratch) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let owner = entry
            .file_name()
            .to_string_lossy()
            .split('-')
            .next()
            .and_then(|pid| pid.parse::<u32>().ok());
        if owner.is_none_or(|pid| pid == own || !is_running(pid)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn is_running(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only asks whether the process exists; nothing is sent and no memory is shared.
    let signalled = unsafe { libc::kill(pid, 0) } == 0;
    signalled || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn is_running(_pid: u32) -> bool {
    false
}

pub(crate) fn store(cached: &Path, bytes: &[u8]) {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut name = cached.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = cached.with_file_name(name);
    let stored = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, cached));
    if stored.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

pub(crate) fn with_local<T>(
    path: &Path,
    cache: &Path,
    priority: Priority,
    work: impl FnOnce(&Path) -> Option<T>,
) -> Option<T> {
    if !crate::disk::is_external(path) {
        return work(path);
    }
    let scratch = Scratch::new(cache)?;
    let copy = scratch.path(path.file_name()?);
    crate::disk::copy_in_turns(path, &copy, priority, |_, _| true).ok()?;
    work(&copy)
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
        clear_stale(&dir.join(SCRATCH));
        let _ = std::fs::create_dir_all(&dir);
        let sweep_dir = dir.clone();
        std::thread::spawn(move || sweep(&sweep_dir));
        let queue = Arc::new(Queue {
            jobs: Mutex::new(Jobs::default()),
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
                        let mut jobs = lock(&queue.jobs);
                        loop {
                            if let Some(job) = jobs.next() {
                                break job;
                            }
                            jobs = wait(&queue.ready, jobs);
                        }
                    };
                    job.run();
                })
                .expect("spawn thumbnail worker");
        }
        Self { dir, queue }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn enqueue(
        &self,
        path: PathBuf,
        permitted: impl FnOnce(&Path) -> bool + Send + 'static,
        done: impl FnOnce(Option<Thumb>) + Send + 'static,
    ) {
        let job = self.job(
            move |dir| permitted(&path).then(|| load_or_render(dir, &path))?,
            done,
        );
        lock(&self.queue.jobs).thumbs.push(job);
        self.queue.ready.notify_one();
    }

    pub fn enqueue_full(
        &self,
        path: PathBuf,
        permitted: impl FnOnce(&Path) -> bool + Send + 'static,
        done: impl FnOnce(Option<Thumb>) + Send + 'static,
    ) {
        let job = self.job(
            move |dir| {
                if !permitted(&path) {
                    return None;
                }
                let bytes = crate::raw::full_jpeg(&path, dir, &cache_key(&path)?)?;
                Some(Thumb {
                    mime: "image/jpeg",
                    bytes,
                })
            },
            done,
        );
        let stale = lock(&self.queue.jobs).add_preview(job);
        self.queue.ready.notify_one();
        if let Some(stale) = stale {
            stale.skip();
        }
    }

    fn job(
        &self,
        work: impl FnOnce(&Path) -> Option<Thumb> + Send + 'static,
        done: impl FnOnce(Option<Thumb>) + Send + 'static,
    ) -> Job {
        let dir = self.dir.clone();
        Job {
            work: Box::new(move || work(&dir)),
            done: Box::new(done),
        }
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

    let bytes = match kind_of(path)? {
        Kind::Image if crate::raw::is_raw(path) => render_raw(path, dir),
        Kind::Image => render_image(path, dir),
        Kind::Video => render_video(path, dir),
    }?;

    store(&cached, &bytes);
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

fn render_image(path: &Path, dir: &Path) -> Option<Vec<u8>> {
    let bytes = {
        let _io = crate::disk::exclusive(path);
        std::fs::read(path).ok()?
    };
    decode_image(path, &bytes)
        .or_else(|| native_thumbnail(&bytes))
        .or_else(|| {
            if !crate::disk::is_external(path) {
                return system_thumbnail(path, dir);
            }
            let scratch = Scratch::new(dir)?;
            let copy = scratch.path(path.file_name()?);
            std::fs::write(&copy, &bytes).ok()?;
            system_thumbnail(&copy, dir)
        })
}

#[cfg(target_os = "macos")]
fn native_thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    crate::imageio::thumbnail(bytes, BOX_W, BOX_H, QUALITY)
}

#[cfg(not(target_os = "macos"))]
fn native_thumbnail(_bytes: &[u8]) -> Option<Vec<u8>> {
    None
}

fn decode_image(path: &Path, bytes: &[u8]) -> Option<Vec<u8>> {
    let orient = orientation_in(path, &mut Cursor::new(bytes));
    let (bw, bh) = bounds(orient);

    let ext = extension(path);
    let decoded = if ext == "jpg" || ext == "jpeg" {
        decode_jpeg_scaled(Cursor::new(bytes), bw, bh).or_else(|| decode_generic(bytes))
    } else {
        decode_generic(bytes)
    }?;

    let thumb = if decoded.width() > bw || decoded.height() > bh {
        decoded.thumbnail(bw, bh)
    } else {
        decoded
    };
    encode(apply_orientation(thumb, orient))
}

fn render_raw(path: &Path, dir: &Path) -> Option<Vec<u8>> {
    raw_preview_thumb(path).or_else(|| {
        with_local(path, dir, Priority::Background, |local| {
            system_thumbnail(local, dir)
        })
    })
}

fn render_video(path: &Path, dir: &Path) -> Option<Vec<u8>> {
    let _io = crate::disk::exclusive(path);
    ffmpeg_frame(path).or_else(|| system_thumbnail(path, dir))
}

fn raw_preview_thumb(path: &Path) -> Option<Vec<u8>> {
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
            let bytes = pixels.as_chunks::<2>().0.iter().map(|c| c[0]).collect();
            GrayImage::from_raw(w, h, bytes).map(DynamicImage::ImageLuma8)
        }
        PixelFormat::CMYK32 => {
            let rgb = pixels
                .as_chunks::<4>()
                .0
                .iter()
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
    let see_through = img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p[3] < 255);
    if see_through {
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
            .args(["-v", "error", "-noaccurate_seek", "-ss", seek, "-i"])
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
fn system_thumbnail(path: &Path, dir: &Path) -> Option<Vec<u8>> {
    let scratch = Scratch::new(dir)?;
    let work = scratch.path("ql");
    std::fs::create_dir_all(&work).ok()?;
    let child = Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", &BOX_W.to_string(), "-o"])
        .arg(&work)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    finished_within(child, QUICKLOOK_LIMIT).filter(|status| status.success())?;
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
}

#[cfg(target_os = "macos")]
fn finished_within(
    mut child: std::process::Child,
    limit: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn system_thumbnail(_path: &Path, _dir: &Path) -> Option<Vec<u8>> {
    None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn the_newest_previews_come_first_and_stale_ones_are_skipped() {
        let served = Arc::new(Mutex::new(Vec::new()));
        let preview = |id: u32| {
            let served = served.clone();
            Job {
                work: Box::new(move || {
                    Some(Thumb {
                        bytes: vec![id as u8],
                        mime: "image/jpeg",
                    })
                }),
                done: Box::new(move |thumb| lock(&served).push((id, thumb.is_some()))),
            }
        };
        let mut jobs = Jobs::default();

        for id in 1..=6 {
            if let Some(stale) = jobs.add_preview(preview(id)) {
                stale.skip();
            }
        }
        while let Some(job) = jobs.next() {
            job.run();
        }

        assert_eq!(
            *lock(&served),
            [
                (1, false),
                (2, false),
                (6, true),
                (5, true),
                (4, true),
                (3, true)
            ]
        );
    }

    #[test]
    fn only_see_through_pictures_are_kept_as_png() {
        let filled = |alpha| {
            DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                8,
                8,
                image::Rgba([9, 9, 9, alpha]),
            ))
        };

        assert_eq!(mime_of(&encode(filled(255)).unwrap()), "image/jpeg");
        assert_eq!(mime_of(&encode(filled(120)).unwrap()), "image/png");
    }

    #[test]
    fn startup_clears_only_scratch_left_by_copies_that_are_gone() {
        let scratch = std::env::temp_dir().join(format!("looky-scratch-{}", std::process::id()));
        let mut gone = Command::new("/usr/bin/true").spawn().unwrap();
        gone.wait().unwrap();
        let folders = [
            format!("{}-0", gone.id()),
            format!("{}-0", std::process::id()),
            format!("{}-0", std::os::unix::process::parent_id()),
        ];
        for folder in &folders {
            std::fs::create_dir_all(scratch.join(folder)).unwrap();
        }

        clear_stale(&scratch);

        let left: Vec<bool> = folders.iter().map(|f| scratch.join(f).exists()).collect();
        let _ = std::fs::remove_dir_all(&scratch);
        assert_eq!(left, [false, false, true]);
    }

    #[test]
    fn a_cached_file_appears_whole_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("looky-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        store(&dir.join("key"), b"first");
        store(&dir.join("key"), b"second");

        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let bytes = std::fs::read(dir.join("key")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(names, ["key"]);
        assert_eq!(bytes, b"second");
    }

    #[test]
    fn a_stalled_helper_is_stopped_at_its_limit() {
        let stalled = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let quick = Command::new("/usr/bin/true").spawn().unwrap();
        let started = Instant::now();

        let stopped = finished_within(stalled, Duration::from_millis(100));
        let waited = started.elapsed();
        let done = finished_within(quick, Duration::from_secs(10));

        assert!(stopped.is_none());
        assert!(waited < Duration::from_secs(5));
        assert!(done.is_some_and(|status| status.success()));
    }
}

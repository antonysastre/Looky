use crate::thumbs::find_binary;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, State};

pub const CANCELLED: &str = "Cancelled";

const STANDARD_RATES: &[(f64, &str)] = &[
    (23.976, "24000/1001"),
    (24.0, "24"),
    (25.0, "25"),
    (29.97, "30000/1001"),
    (30.0, "30"),
    (48.0, "48"),
    (50.0, "50"),
    (59.94, "60000/1001"),
    (60.0, "60"),
    (100.0, "100"),
    (119.88, "120000/1001"),
    (120.0, "120"),
];

#[derive(Default)]
pub struct Running(Mutex<HashMap<u32, Slot>>);

#[derive(Default)]
struct Slot {
    cancelled: bool,
    child: Option<Arc<Mutex<Child>>>,
}

impl Running {
    fn start(&self, id: u32) {
        self.0.lock().unwrap().insert(id, Slot::default());
    }

    fn finish(&self, id: u32) {
        self.0.lock().unwrap().remove(&id);
    }

    fn is_cancelled(&self, id: u32) -> bool {
        self.0
            .lock()
            .unwrap()
            .get(&id)
            .is_none_or(|slot| slot.cancelled)
    }

    fn attach(&self, id: u32, child: Arc<Mutex<Child>>) -> bool {
        match self.0.lock().unwrap().get_mut(&id) {
            Some(slot) if !slot.cancelled => {
                slot.child = Some(child);
                true
            }
            _ => false,
        }
    }

    fn cancel(&self, id: u32) {
        if let Some(slot) = self.0.lock().unwrap().get_mut(&id) {
            slot.cancelled = true;
            if let Some(child) = &slot.child {
                let _ = child.lock().unwrap().kill();
            }
        }
    }

    pub fn cancel_all(&self) {
        let ids: Vec<u32> = self.0.lock().unwrap().keys().copied().collect();
        for id in ids {
            self.cancel(id);
        }
    }
}

struct Job<'a> {
    id: u32,
    running: &'a Running,
}

#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<Stream>,
    format: Option<Format>,
}

#[derive(Deserialize)]
struct Format {
    duration: Option<String>,
}

#[derive(Deserialize, Clone, Default)]
struct Stream {
    #[serde(default)]
    codec_type: String,
    codec_name: Option<String>,
    profile: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    time_base: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u32>,
    channel_layout: Option<String>,
    color_primaries: Option<String>,
    color_transfer: Option<String>,
    color_space: Option<String>,
    #[serde(default)]
    side_data_list: Vec<SideData>,
    #[serde(default)]
    tags: Tags,
}

#[derive(Deserialize, Clone, Default)]
struct SideData {
    rotation: Option<f64>,
}

#[derive(Deserialize, Clone, Default)]
struct Tags {
    rotate: Option<String>,
}

struct Clip {
    path: PathBuf,
    ext: String,
    duration: f64,
    video: Stream,
    audio: Option<Stream>,
}

#[derive(Clone, Serialize)]
struct Progress {
    id: u32,
    progress: f64,
}

impl Clip {
    fn rotation(&self) -> i32 {
        let raw = self
            .video
            .side_data_list
            .iter()
            .find_map(|d| d.rotation)
            .or_else(|| {
                self.video
                    .tags
                    .rotate
                    .as_deref()
                    .and_then(|r| r.parse().ok())
            })
            .unwrap_or(0.0);
        (raw.round() as i32).rem_euclid(360)
    }

    fn display_size(&self) -> (u32, u32) {
        let (w, h) = (
            self.video.width.unwrap_or(0),
            self.video.height.unwrap_or(0),
        );
        if self.rotation() % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }

    fn fps(&self) -> f64 {
        rate(&self.video.avg_frame_rate)
            .or_else(|| rate(&self.video.r_frame_rate))
            .unwrap_or(30.0)
    }

    fn fps_expr(&self) -> String {
        let fps = self.fps();
        STANDARD_RATES
            .iter()
            .min_by(|a, b| (a.0 - fps).abs().total_cmp(&(b.0 - fps).abs()))
            .filter(|(f, _)| (f - fps).abs() / f < 0.01)
            .map(|(_, s)| s.to_string())
            .unwrap_or_else(|| format!("{fps:.3}"))
    }

    fn is_hevc(&self) -> bool {
        self.video.codec_name.as_deref() == Some("hevc")
    }

    fn signature(&self) -> String {
        let a = self.audio.as_ref();
        format!(
            "{}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{:?}|{}|{:?}|{:?}|{:?}",
            self.ext,
            self.video.codec_name,
            self.video.profile,
            self.video.width,
            self.video.height,
            self.video.pix_fmt,
            self.fps_expr(),
            self.video.time_base,
            self.rotation(),
            a.and_then(|a| a.codec_name.clone()),
            a.and_then(|a| a.sample_rate.clone()),
            a.and_then(|a| a.channels),
        )
    }
}

fn rate(value: &Option<String>) -> Option<f64> {
    let (a, b) = value.as_deref()?.split_once('/')?;
    let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
    (a > 0.0 && b > 0.0).then(|| a / b)
}

fn tool(name: &'static str) -> Result<&'static PathBuf, String> {
    static FFMPEG: OnceLock<Option<PathBuf>> = OnceLock::new();
    static FFPROBE: OnceLock<Option<PathBuf>> = OnceLock::new();
    let cell = if name == "ffmpeg" { &FFMPEG } else { &FFPROBE };
    cell.get_or_init(|| find_binary(name))
        .as_ref()
        .ok_or_else(|| "ffmpeg is missing from this installation".to_string())
}

fn probe(path: &Path) -> Result<Clip, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let out = Command::new(tool("ffprobe")?)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("Couldn’t read “{name}”"));
    }
    let probe: Probe = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let video = probe
        .streams
        .iter()
        .find(|s| s.codec_type == "video" && s.width.is_some())
        .cloned()
        .ok_or_else(|| format!("“{name}” has no video track"))?;
    let audio = probe
        .streams
        .iter()
        .find(|s| s.codec_type == "audio")
        .cloned();
    let duration = probe
        .format
        .and_then(|f| f.duration)
        .and_then(|d| d.parse().ok())
        .unwrap_or(0.0);
    Ok(Clip {
        path: path.to_path_buf(),
        ext: crate::scan::extension(path),
        duration,
        video,
        audio,
    })
}

#[tauri::command]
pub async fn video_format(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        probe(Path::new(&path)).map(|clip| describe(&clip))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn describe(clip: &Clip) -> String {
    let (w, h) = clip.display_size();
    let fps = format!("{:.2}", clip.fps());
    let fps = fps.trim_end_matches('0').trim_end_matches('.');
    let codec = clip
        .video
        .codec_name
        .as_deref()
        .unwrap_or("video")
        .to_uppercase();
    let audio = match clip.audio.as_ref().and_then(|a| a.channels) {
        None => "No audio".to_string(),
        Some(1) => "Mono".to_string(),
        Some(2) => "Stereo".to_string(),
        Some(n) => format!("{n} channels"),
    };
    format!("{w}×{h} · {fps} fps · {codec} · {audio}")
}

#[tauri::command]
pub async fn stitch_videos(
    app: AppHandle,
    running: State<'_, Arc<Running>>,
    id: u32,
    paths: Vec<String>,
) -> Result<String, String> {
    let running = running.inner().clone();
    running.start(id);
    let result = tauri::async_runtime::spawn_blocking({
        let running = running.clone();
        move || {
            let job = Job {
                id,
                running: &running,
            };
            stitch(&job, &paths, |progress| {
                let _ = app.emit("stitch-progress", Progress { id, progress });
            })
        }
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    running.finish(id);
    result
}

#[tauri::command]
pub fn cancel_stitch(running: State<'_, Arc<Running>>, id: u32) {
    running.cancel(id);
}

fn stitch(job: &Job, paths: &[String], on_progress: impl Fn(f64)) -> Result<String, String> {
    if paths.len() < 2 {
        return Err("Pick at least two videos".into());
    }
    let clips = paths
        .par_iter()
        .map(|p| probe(Path::new(p)))
        .collect::<Result<Vec<_>, _>>()?;
    if job.running.is_cancelled(job.id) {
        return Err(CANCELLED.into());
    }
    let key = &clips[0];
    let ext = match key.ext.as_str() {
        "webm" => "webm",
        "ogv" => "mp4",
        other => other,
    };
    let folder = key.path.parent().ok_or("Missing folder")?;
    let stem = key.path.file_stem().unwrap_or_default().to_string_lossy();
    let output = crate::files::reserve_path(folder, &format!("{stem} stitched"), ext)
        .map_err(|e| e.to_string())?;
    let total = clips.iter().map(|c| c.duration).sum::<f64>().max(0.001);

    let copyable = ext == key.ext && clips.iter().all(|c| c.signature() == key.signature());
    let list = std::env::temp_dir().join(format!(
        "looky-stitch-{}-{}.txt",
        std::process::id(),
        output.file_name().unwrap_or_default().to_string_lossy()
    ));
    let args = if copyable {
        concat_copy(&clips, &list, ext)
    } else {
        Ok(reencode(&clips, ext))
    };
    let result = args.and_then(|args| run_ffmpeg(job, args, &output, total, &on_progress));
    let _ = std::fs::remove_file(&list);
    match result {
        Ok(()) => {
            on_progress(1.0);
            Ok(output.to_string_lossy().into_owned())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&output);
            Err(e)
        }
    }
}

fn concat_copy(clips: &[Clip], list: &Path, ext: &str) -> Result<Vec<String>, String> {
    let body: String = clips
        .iter()
        .map(|c| {
            format!(
                "file '{}'\n",
                c.path.to_string_lossy().replace('\'', "'\\''")
            )
        })
        .collect();
    std::fs::write(list, body).map_err(|e| e.to_string())?;
    let mut args: Vec<String> = ["-f", "concat", "-safe", "0", "-i"]
        .map(String::from)
        .to_vec();
    args.push(list.to_string_lossy().into_owned());
    args.extend(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy"].map(String::from));
    if ext != "webm" {
        args.extend(["-movflags", "+faststart"].map(String::from));
    }
    Ok(args)
}

fn reencode(clips: &[Clip], ext: &str) -> Vec<String> {
    let key = &clips[0];
    let (w, h) = key.display_size();
    let (w, h) = (w & !1, h & !1);
    let fps = key.fps_expr();
    let webm = ext == "webm";
    let pix = if !webm
        && key.is_hevc()
        && key
            .video
            .pix_fmt
            .as_deref()
            .is_some_and(|p| p.contains("10"))
    {
        "yuv420p10le"
    } else {
        "yuv420p"
    };
    let audio = key.audio.as_ref().map(|a| {
        let rate = if webm {
            48000
        } else {
            a.sample_rate
                .as_deref()
                .and_then(|r| r.parse().ok())
                .unwrap_or(48000)
        };
        let layout = match (a.channel_layout.as_deref(), a.channels) {
            (Some(l), _) if !l.is_empty() && l != "unknown" => l.to_string(),
            (_, Some(1)) => "mono".to_string(),
            _ => "stereo".to_string(),
        };
        (rate, layout)
    });

    let mut args: Vec<String> = Vec::new();
    for clip in clips {
        args.push("-i".into());
        args.push(clip.path.to_string_lossy().into_owned());
    }
    let mut graph = String::new();
    let mut silent = clips.len();
    for (i, clip) in clips.iter().enumerate() {
        graph += &format!(
            "[{i}:v:0]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1,fps={fps},format={pix}[v{i}];"
        );
        if let Some((rate, layout)) = &audio {
            let source = if clip.audio.is_some() {
                format!("[{i}:a:0]")
            } else {
                args.extend(["-f", "lavfi", "-i"].map(String::from));
                args.push(format!("anullsrc=r={rate}:cl={layout}"));
                silent += 1;
                format!("[{}:a]", silent - 1)
            };
            graph += &format!(
                "{source}aresample={rate},aformat=sample_rates={rate}:channel_layouts={layout},apad,atrim=duration={:.3},asetpts=N/SR/TB[a{i}];",
                clip.duration
            );
        }
    }
    let streams: String = (0..clips.len())
        .map(|i| {
            if audio.is_some() {
                format!("[v{i}][a{i}]")
            } else {
                format!("[v{i}]")
            }
        })
        .collect();
    graph += &format!(
        "{streams}concat=n={}:v=1:a={}{}",
        clips.len(),
        u8::from(audio.is_some()),
        if audio.is_some() { "[v][a]" } else { "[v]" }
    );
    args.extend(["-filter_complex".into(), graph, "-map".into(), "[v]".into()]);
    if audio.is_some() {
        args.extend(["-map", "[a]"].map(String::from));
    }

    let video_codec: &[&str] = if webm {
        &[
            "-c:v",
            "libvpx-vp9",
            "-crf",
            "32",
            "-b:v",
            "0",
            "-row-mt",
            "1",
        ]
    } else if key.is_hevc() {
        &[
            "-c:v", "libx265", "-crf", "20", "-preset", "fast", "-tag:v", "hvc1",
        ]
    } else {
        &["-c:v", "libx264", "-crf", "18", "-preset", "fast"]
    };
    args.extend(video_codec.iter().map(|s| s.to_string()));
    for (flag, value) in [
        ("-color_primaries", &key.video.color_primaries),
        ("-color_trc", &key.video.color_transfer),
        ("-colorspace", &key.video.color_space),
    ] {
        if let Some(v) = value.as_deref().filter(|v| *v != "unknown") {
            args.extend([flag.to_string(), v.to_string()]);
        }
    }
    if audio.is_some() {
        let audio_codec: &[&str] = if webm {
            &["-c:a", "libopus", "-b:a", "160k"]
        } else {
            &["-c:a", "aac", "-b:a", "192k"]
        };
        args.extend(audio_codec.iter().map(|s| s.to_string()));
    }
    if !webm {
        args.extend(["-movflags", "+faststart"].map(String::from));
    }
    args
}

fn run_ffmpeg(
    job: &Job,
    args: Vec<String>,
    output: &Path,
    total: f64,
    on_progress: &impl Fn(f64),
) -> Result<(), String> {
    let mut child = Command::new(tool("ffmpeg")?)
        .args([
            "-hide_banner",
            "-v",
            "error",
            "-nostats",
            "-progress",
            "pipe:1",
            "-y",
        ])
        .args(&args)
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stderr = child.stderr.take().ok_or("No ffmpeg output")?;
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let stdout = child.stdout.take().ok_or("No ffmpeg output")?;
    let child = Arc::new(Mutex::new(child));
    if !job.running.attach(job.id, child.clone()) {
        let _ = child.lock().unwrap().kill();
    }
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(us) = line
            .strip_prefix("out_time_us=")
            .and_then(|v| v.parse::<f64>().ok())
        {
            on_progress((us / 1e6 / total).clamp(0.0, 0.99));
        }
    }
    let status = child.lock().unwrap().wait().map_err(|e| e.to_string())?;
    let errors = errors.join().unwrap_or_default();
    if job.running.is_cancelled(job.id) {
        Err(CANCELLED.into())
    } else if status.success() {
        Ok(())
    } else {
        Err(errors
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("ffmpeg failed")
            .to_string())
    }
}

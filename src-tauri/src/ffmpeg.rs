use crate::jobs::{Job, CANCELLED};
use crate::thumbs::find_binary;
use serde::Deserialize;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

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
    duration: Option<String>,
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

pub(crate) struct Clip {
    pub(crate) path: PathBuf,
    pub(crate) ext: String,
    pub(crate) duration: f64,
    video: Stream,
    audio: Option<Stream>,
}

pub(crate) struct Part {
    pub(crate) video: String,
    pub(crate) audio: String,
    pub(crate) duration: f64,
}

pub(crate) type Audio = Option<(u32, String)>;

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

    pub(crate) fn display_size(&self) -> (u32, u32) {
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

    pub(crate) fn fps(&self) -> f64 {
        rate(&self.video.avg_frame_rate)
            .or_else(|| rate(&self.video.r_frame_rate))
            .unwrap_or(30.0)
    }

    pub(crate) fn fps_expr(&self) -> String {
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

    pub(crate) fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    pub(crate) fn signature(&self) -> String {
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

    pub(crate) fn output_ext(&self) -> &str {
        match self.ext.as_str() {
            "webm" => "webm",
            "ogv" => "mp4",
            "m4v" if self.is_hevc() => "mp4",
            other => other,
        }
    }

    pub(crate) fn pixel_format(&self, webm: bool) -> &'static str {
        let ten_bit = self
            .video
            .pix_fmt
            .as_deref()
            .is_some_and(|p| p.contains("10"));
        if !webm && self.is_hevc() && ten_bit {
            "yuv420p10le"
        } else {
            "yuv420p"
        }
    }

    pub(crate) fn audio_format(&self, webm: bool) -> Audio {
        self.audio.as_ref().map(|a| {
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
        })
    }

    pub(crate) fn encoder_args(&self, webm: bool) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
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
        } else if self.is_hevc() {
            &[
                "-c:v", "libx265", "-crf", "20", "-preset", "fast", "-tag:v", "hvc1",
            ]
        } else {
            &["-c:v", "libx264", "-crf", "18", "-preset", "fast"]
        };
        args.extend(video_codec.iter().map(|s| s.to_string()));
        for (flag, value) in [
            ("-color_primaries", &self.video.color_primaries),
            ("-color_trc", &self.video.color_transfer),
            ("-colorspace", &self.video.color_space),
        ] {
            if let Some(v) = value
                .as_deref()
                .filter(|v| !matches!(*v, "unknown" | "gbr"))
            {
                args.extend([flag.to_string(), v.to_string()]);
            }
        }
        if self.audio.is_some() {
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

    pub(crate) fn cut_args(&self, ext: &str, spans: &[(f64, f64)]) -> Vec<String> {
        let webm = ext == "webm";
        let fps = self.fps_expr();
        let pix = self.pixel_format(webm);
        let audio = self.audio_format(webm);

        let first = spans.first().map_or(0.0, |s| s.0);
        let last = spans.last().map_or(0.0, |s| s.1);
        let mut args: Vec<String> = vec![
            "-ss".to_string(),
            format!("{first:.3}"),
            "-t".to_string(),
            format!("{:.3}", last - first),
            "-i".to_string(),
            self.path.to_string_lossy().into_owned(),
        ];
        let labels = |prefix: &str| -> String {
            (0..spans.len()).map(|i| format!("[{prefix}{i}]")).collect()
        };
        let mut prelude = format!("[0:v:0]split={}{};", spans.len(), labels("s"));
        if audio.is_some() {
            prelude += &format!("[0:a:0]asplit={}{};", spans.len(), labels("t"));
        }
        let parts: Vec<Part> = spans
            .iter()
            .enumerate()
            .map(|(i, (start, end))| {
                let (from, to) = (start - first, end - first);
                Part {
                    video: format!(
                        "[s{i}]trim=start={from:.3}:end={to:.3},setpts=PTS-STARTPTS,scale=trunc(iw/2)*2:trunc(ih/2)*2,setsar=1,fps={fps},format={pix}"
                    ),
                    audio: format!("[t{i}]atrim=start={from:.3}:end={to:.3},asetpts=PTS-STARTPTS,"),
                    duration: end - start,
                }
            })
            .collect();
        args.extend(concat_filter(&prelude, &parts, &audio));
        args.extend(self.encoder_args(webm));
        args
    }
}

pub(crate) fn concat_filter(prelude: &str, parts: &[Part], audio: &Audio) -> Vec<String> {
    let mut graph = prelude.to_string();
    for (i, part) in parts.iter().enumerate() {
        graph += &format!("{}[v{i}];", part.video);
        if let Some((rate, layout)) = audio {
            graph += &format!(
                "{}aresample={rate},aformat=sample_rates={rate}:channel_layouts={layout},apad,atrim=duration={:.3},asetpts=N/SR/TB[a{i}];",
                part.audio, part.duration
            );
        }
    }
    let streams: String = (0..parts.len())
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
        parts.len(),
        u8::from(audio.is_some()),
        if audio.is_some() { "[v][a]" } else { "[v]" }
    );
    let mut args = vec![
        "-filter_complex".to_string(),
        graph,
        "-map".to_string(),
        "[v]".to_string(),
    ];
    if audio.is_some() {
        args.extend(["-map", "[a]"].map(String::from));
    }
    args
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

pub(crate) fn probe(path: &Path) -> Result<Clip, String> {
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
    let seconds = |d: Option<String>| d.and_then(|d| d.parse::<f64>().ok()).filter(|d| *d > 0.0);
    let container = seconds(probe.format.and_then(|f| f.duration));
    let duration = match (seconds(video.duration.clone()), container) {
        (Some(v), Some(c)) => v.min(c),
        (v, c) => v.or(c).unwrap_or(0.0),
    };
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
        let path = Path::new(&path);
        let _io = crate::disk::urgent(path);
        probe(path).map(|clip| describe(&clip))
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

pub(crate) fn run_ffmpeg(
    job: &Job,
    args: Vec<String>,
    output: &Path,
    total: f64,
    on_progress: &(dyn Fn(f64) + Sync),
) -> Result<(), String> {
    if job.is_cancelled() {
        return Err(CANCELLED.into());
    }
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
    if !job.attach(child.clone()) {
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
    if job.is_cancelled() {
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

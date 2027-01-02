use crate::jobs::{Job, CANCELLED};
use crate::thumbs::find_binary;
use serde::Deserialize;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) const DISK_FULL: &str = "The disk is full";
const CLUSTER_GAP: f64 = 10.0;
const MAX_INPUTS: usize = 6;
const GRID_SLACK: f64 = 0.01;
const LOSSLESS_SLOW_FPS: f64 = 47.0;
const SOFTWARE_BITS_PER_PIXEL: f64 = 0.1;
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

#[derive(Deserialize, Default)]
struct Format {
    duration: Option<String>,
    start_time: Option<String>,
}

#[derive(Deserialize, Clone, Default)]
struct Stream {
    #[serde(default)]
    codec_type: String,
    codec_name: Option<String>,
    profile: Option<String>,
    start_time: Option<String>,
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
    #[serde(rename = "DURATION", alias = "DURATION-eng")]
    duration: Option<String>,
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
    #[cfg(test)]
    pub(crate) fn sample(duration: f64, audio: bool) -> Self {
        Self {
            path: PathBuf::from("sample.mp4"),
            ext: "mp4".into(),
            duration,
            video: Stream::default(),
            audio: audio.then(Stream::default),
        }
    }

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
            "p010le"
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

    pub(crate) fn encoder_args(&self, webm: bool, audio: bool, hardware: bool) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        let bitrate = self.software_bitrate().to_string();
        let video_codec: &[&str] = match (webm, self.is_hevc(), hardware) {
            (true, _, _) => &[
                "-c:v",
                "libvpx-vp9",
                "-crf",
                "32",
                "-b:v",
                "0",
                "-row-mt",
                "1",
                "-cpu-used",
                "4",
            ],
            (false, true, _) => &["-c:v", "hevc_videotoolbox", "-q:v", "60", "-tag:v", "hvc1"],
            (false, false, true) => &["-c:v", "h264_videotoolbox", "-q:v", "70"],
            (false, false, false) => &["-c:v", "h264_videotoolbox", "-b:v", &bitrate],
        };
        args.extend(video_codec.iter().map(|s| s.to_string()));
        if !webm && !hardware {
            args.extend(["-allow_sw", "1"].map(String::from));
        }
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
        if audio {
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

    fn software_bitrate(&self) -> u64 {
        let (w, h) = self.display_size();
        (f64::from(w) * f64::from(h) * self.fps() * SOFTWARE_BITS_PER_PIXEL) as u64
    }

    pub(crate) fn retimes_losslessly(&self) -> bool {
        self.fps() >= LOSSLESS_SLOW_FPS
            && matches!(self.ext.as_str(), "mp4" | "mov" | "m4v" | "webm")
    }

    pub(crate) fn slow_copy_args(&self, input: &str, ext: &str) -> Vec<String> {
        let mut args: Vec<String> = [
            "-itsscale",
            "2",
            "-i",
            input,
            "-map",
            "0:v:0",
            "-c:v",
            "copy",
            "-an",
        ]
        .map(String::from)
        .to_vec();
        if ext != "webm" {
            args.extend(["-movflags", "+faststart"].map(String::from));
        }
        args
    }

    fn slow_rate(&self) -> String {
        let fps = self.fps_expr();
        if self.fps() >= LOSSLESS_SLOW_FPS {
            half_rate(&fps)
        } else {
            fps
        }
    }

    pub(crate) fn cut_args(
        &self,
        input: &str,
        ext: &str,
        spans: &[(f64, f64)],
        slow: bool,
        hardware: bool,
    ) -> Vec<String> {
        let webm = ext == "webm";
        let fps = self.fps_expr();
        let rate = match fps.split_once('/') {
            Some((a, b)) => a.parse::<f64>().unwrap_or(30.0) / b.parse::<f64>().unwrap_or(1.0),
            None => fps.parse().unwrap_or(30.0),
        };
        let pix = self.pixel_format(webm);
        let audio = if slow { None } else { self.audio_format(webm) };
        let retime = if slow {
            format!("setpts=2*PTS,fps={},", self.slow_rate())
        } else {
            String::new()
        };

        let mut args: Vec<String> = Vec::new();
        let mut graph = String::new();
        let mut joined = String::new();
        let mut count = 0;
        for (k, group) in clusters(spans).iter().enumerate() {
            let origin = group[0].0;
            args.extend(decoder_args(webm, hardware));
            args.extend([
                "-noaccurate_seek".to_string(),
                "-ss".to_string(),
                format!("{origin:.3}"),
                "-i".to_string(),
                input.to_string(),
            ]);
            let labels = |kind: &str| -> String {
                (0..group.len())
                    .map(|j| format!("[{kind}{k}_{j}]"))
                    .collect()
            };
            graph += &format!(
                "[{k}:v:0]fps={fps}:start_time=0,split={}{};",
                group.len(),
                labels("sv")
            );
            if audio.is_some() {
                graph += &format!("[{k}:a:0]asplit={}{};", group.len(), labels("sa"));
            }
            for (j, (start, end)) in group.iter().enumerate() {
                let first = frame_at(start - origin, rate).max(0.0);
                let last = frame_at(end - origin, rate).max(first + 1.0);
                let (from, to) = (first / rate, last / rate);
                graph += &format!(
                    "[sv{k}_{j}]trim=start_pts={first}:end_pts={last},setpts=PTS-STARTPTS[cv{count}];"
                );
                joined += &format!("[cv{count}]");
                if audio.is_some() {
                    graph += &format!(
                        "[sa{k}_{j}]atrim=start={from:.6}:end={to:.6},asetpts=N/SR/TB,apad,atrim=duration={:.6}[ca{count}];",
                        to - from
                    );
                    joined += &format!("[ca{count}]");
                }
                count += 1;
            }
        }
        graph += &format!(
            "{joined}concat=n={count}:v=1:a={}{};[jv]{retime}scale=trunc(iw/2)*2:trunc(ih/2)*2,setsar=1,format={pix}[v]",
            u8::from(audio.is_some()),
            if audio.is_some() { "[jv][ja]" } else { "[jv]" }
        );
        if let Some((rate, layout)) = &audio {
            graph += &format!(
                ";[ja]aresample={rate},aformat=sample_rates={rate}:channel_layouts={layout}[a]"
            );
        }
        args.extend(["-filter_complex".to_string(), graph]);
        args.extend(["-map", "[v]"].map(String::from));
        if audio.is_some() {
            args.extend(["-map", "[a]"].map(String::from));
        }
        args.extend(self.encoder_args(webm, audio.is_some(), hardware));
        args
    }
}

pub(crate) fn decoder_args(webm: bool, hardware: bool) -> Vec<String> {
    if hardware && !webm {
        ["-hwaccel", "videotoolbox"].map(String::from).to_vec()
    } else {
        Vec::new()
    }
}

fn frame_at(seconds: f64, rate: f64) -> f64 {
    (seconds * rate - GRID_SLACK).ceil()
}

fn half_rate(expr: &str) -> String {
    if let Some((num, den)) = expr.split_once('/') {
        if let (Ok(num), Ok(den)) = (num.parse::<u64>(), den.parse::<u64>()) {
            return if num % 2 == 0 {
                format!("{}/{den}", num / 2)
            } else {
                format!("{num}/{}", den * 2)
            };
        }
    }
    let half = format!("{:.3}", expr.parse::<f64>().unwrap_or(30.0) / 2.0);
    half.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn clusters(spans: &[(f64, f64)]) -> Vec<Vec<(f64, f64)>> {
    let mut groups: Vec<Vec<(f64, f64)>> = Vec::new();
    for &span in spans {
        match groups.last_mut() {
            Some(group) if span.0 - group[group.len() - 1].1 < CLUSTER_GAP => group.push(span),
            _ => groups.push(vec![span]),
        }
    }
    while groups.len() > MAX_INPUTS {
        let gap = |i: usize| groups[i][0].0 - groups[i - 1][groups[i - 1].len() - 1].1;
        let closest = (1..groups.len())
            .min_by(|&a, &b| gap(a).total_cmp(&gap(b)))
            .unwrap_or(1);
        let next = groups.remove(closest);
        groups[closest - 1].extend(next);
    }
    groups
}

pub(crate) fn concat_filter(parts: &[Part], audio: &Audio) -> Vec<String> {
    let mut graph = String::new();
    for (i, part) in parts.iter().enumerate() {
        graph += &format!("{}[v{i}];", part.video);
        if let Some((rate, layout)) = audio {
            let fit = if part.duration > 0.0 {
                format!(",apad,atrim=duration={:.3}", part.duration)
            } else {
                String::new()
            };
            graph += &format!(
                "{}aresample={rate},aformat=sample_rates={rate}:channel_layouts={layout},asetpts=N/SR/TB{fit}[a{i}];",
                part.audio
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

fn clock(value: &str) -> Option<f64> {
    let mut seconds = 0.0;
    for part in value.trim().split(':') {
        seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(seconds)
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
    let seconds = |d: &Option<String>| d.as_deref().and_then(|d| d.parse::<f64>().ok());
    let format = probe.format.unwrap_or_default();
    let container = seconds(&format.duration).filter(|d| *d > 0.0);
    let offset = (seconds(&video.start_time).unwrap_or(0.0)
        - seconds(&format.start_time).unwrap_or(0.0))
    .max(0.0);
    let picture = seconds(&video.duration)
        .or_else(|| clock(video.tags.duration.as_deref()?))
        .filter(|d| *d > 0.0)
        .map(|d| offset + d);
    let duration = match (picture, container) {
        (Some(p), Some(c)) => p.min(c),
        (p, c) => p.or(c).unwrap_or(0.0),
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

pub(crate) fn run_encode(
    job: &Job,
    args: impl Fn(bool) -> Vec<String>,
    output: &Path,
    total: f64,
    on_progress: &(dyn Fn(f64) + Sync),
) -> Result<(), String> {
    let (fast, plain) = (args(true), args(false));
    if fast != plain {
        match run_ffmpeg(job, fast, output, total, on_progress) {
            Err(error) if error != CANCELLED && error != DISK_FULL => {}
            done => return done,
        }
    }
    run_ffmpeg(job, plain, output, total, on_progress)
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
        let _ = crate::sync::lock(&child).kill();
    }
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(us) = line
            .strip_prefix("out_time_us=")
            .and_then(|v| v.parse::<f64>().ok())
        {
            on_progress((us / 1e6 / total).clamp(0.0, 0.99));
        }
    }
    let status = crate::jobs::exit_of(&child).map_err(|e| e.to_string())?;
    let errors = errors.join().unwrap_or_default();
    if job.is_cancelled() {
        Err(CANCELLED.into())
    } else if status.success() {
        Ok(())
    } else if errors.contains("No space left on device") {
        Err(DISK_FULL.into())
    } else {
        Err(errors
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("ffmpeg failed")
            .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearby_sections_share_an_input_and_far_ones_seek() {
        assert_eq!(clusters(&[(1.0, 2.0), (117.0, 118.0)]).len(), 2);
        assert_eq!(clusters(&[(1.0, 2.0), (5.0, 6.0), (11.0, 12.0)]).len(), 1);
    }

    #[test]
    fn inputs_are_capped_by_joining_the_closest_groups() {
        let mut spans: Vec<(f64, f64)> = (0..10)
            .map(|i| (i as f64 * 100.0, i as f64 * 100.0 + 1.0))
            .collect();
        spans[5] = (420.0, 421.0);
        let groups = clusters(&spans);
        assert_eq!(groups.len(), MAX_INPUTS);
        assert_eq!(groups.iter().map(Vec::len).sum::<usize>(), 10);
        assert!(groups
            .iter()
            .any(|g| g.contains(&(420.0, 421.0)) && g.contains(&(400.0, 401.0))));
    }

    #[test]
    fn stepped_marks_keep_their_frame_count() {
        for rate in [24000.0 / 1001.0, 30000.0 / 1001.0, 30.0, 120000.0 / 1001.0] {
            let shown = f64::from(rate as f32);
            for frames in [1.0, 300.0, 36000.0] {
                assert_eq!(frame_at(frames / shown, rate), frames);
            }
        }
        assert_eq!(frame_at(10.5 / 30.0, 30.0), 11.0);
    }

    #[test]
    fn a_repeated_export_may_use_apples_software_encoder() {
        let clip = |codec: &str, pixels: &str| {
            let mut clip = Clip::sample(4.0, true);
            clip.video.codec_name = Some(codec.into());
            clip.video.pix_fmt = Some(pixels.into());
            clip.video.width = Some(5312);
            clip.video.height = Some(2988);
            clip.video.avg_frame_rate = Some("30/1".into());
            clip
        };
        let (h264, hevc) = (clip("h264", "yuv420p"), clip("hevc", "yuv420p10le"));
        let video = |clip: &Clip, webm, hardware| {
            clip.encoder_args(webm, false, hardware)
                .join(" ")
                .replace(" -movflags +faststart", "")
        };
        let cut = |hardware| h264.cut_args("in.mp4", "mp4", &[(0.0, 1.0)], false, hardware);

        assert_eq!(video(&h264, false, true), "-c:v h264_videotoolbox -q:v 70");
        assert_eq!(
            video(&h264, false, false),
            "-c:v h264_videotoolbox -b:v 47616768 -allow_sw 1"
        );
        assert_eq!(
            video(&hevc, false, false),
            "-c:v hevc_videotoolbox -q:v 60 -tag:v hvc1 -allow_sw 1"
        );
        assert_eq!(hevc.pixel_format(false), "p010le");
        assert_eq!(hevc.pixel_format(true), "yuv420p");
        assert_eq!(video(&h264, true, true), video(&h264, true, false));
        assert!(decoder_args(true, true).is_empty());
        assert_eq!(cut(true)[..2], ["-hwaccel", "videotoolbox"]);
        assert!(!cut(false).contains(&"-hwaccel".to_string()));
    }

    #[test]
    fn halves_frame_rates_exactly() {
        assert_eq!(half_rate("120"), "60");
        assert_eq!(half_rate("50"), "25");
        assert_eq!(half_rate("60000/1001"), "30000/1001");
        assert_eq!(half_rate("120000/1001"), "60000/1001");
        assert_eq!(half_rate("239.760"), "119.88");
    }

    #[test]
    fn reads_matroska_duration_tags() {
        assert_eq!(clock("00:00:03.000000000"), Some(3.0));
        assert_eq!(clock("01:02:03.5"), Some(3723.5));
        assert_eq!(clock("n/a"), None);
    }
}

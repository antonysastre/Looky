use crate::ffmpeg::{concat_filter, probe, run_ffmpeg, Clip, Part};
use crate::jobs::{run_job, Job, Running, CANCELLED};
use rayon::prelude::*;
use std::path::Path;
use std::sync::Arc;
use tauri::{AppHandle, State};

#[tauri::command]
pub async fn stitch_videos(
    app: AppHandle,
    running: State<'_, Arc<Running>>,
    id: u32,
    paths: Vec<String>,
) -> Result<String, String> {
    run_job(app, running.inner(), id, move |job, progress| {
        stitch(job, &paths, progress)
    })
    .await
}

fn stitch(
    job: &Job,
    paths: &[String],
    on_progress: &(dyn Fn(f64) + Sync),
) -> Result<String, String> {
    if paths.len() < 2 {
        return Err("Pick at least two videos".into());
    }
    let clips = paths
        .par_iter()
        .map(|p| {
            let path = Path::new(p);
            let _io = crate::disk::exclusive(path);
            probe(path)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if job.is_cancelled() {
        return Err(CANCELLED.into());
    }
    let key = &clips[0];
    let ext = key.output_ext();
    let folder = key.path.parent().ok_or("Missing folder")?;
    let stem = key.path.file_stem().unwrap_or_default().to_string_lossy();
    let output = crate::files::reserve_path(folder, &format!("{stem} stitched"), ext)
        .map_err(|e| e.to_string())?;
    job.claim(output.clone());
    let total = clips.iter().map(|c| c.duration).sum::<f64>().max(0.001);

    let copyable = ext == key.ext && clips.iter().all(|c| c.signature() == key.signature());
    let list = std::env::temp_dir().join(format!(
        "looky-stitch-{}-{}.txt",
        std::process::id(),
        output.file_name().unwrap_or_default().to_string_lossy()
    ));
    let args = if copyable {
        job.claim(list.clone());
        concat_copy(&clips, &list, ext)
    } else {
        Ok(reencode(&clips, ext))
    };
    let result = args.and_then(|args| run_ffmpeg(job, args, &output, total, on_progress));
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
    let pix = key.pixel_format(webm);
    let audio = key.audio_format(webm);

    let mut args: Vec<String> = Vec::new();
    for clip in clips {
        args.push("-i".into());
        args.push(clip.path.to_string_lossy().into_owned());
    }
    let mut silent = clips.len();
    let mut parts = Vec::new();
    for (i, clip) in clips.iter().enumerate() {
        let source = match &audio {
            Some((rate, layout)) if !clip.has_audio() => {
                args.extend(["-f", "lavfi", "-i"].map(String::from));
                args.push(format!("anullsrc=r={rate}:cl={layout}"));
                silent += 1;
                format!("[{}:a]", silent - 1)
            }
            _ => format!("[{i}:a:0]"),
        };
        parts.push(Part {
            video: format!(
                "[{i}:v:0]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1,fps={fps},format={pix}"
            ),
            audio: source,
            duration: clip.duration,
        });
    }
    args.extend(concat_filter("", &parts, &audio));
    args.extend(key.encoder_args(webm));
    args
}

use crate::ffmpeg::{concat_filter, decoder_args, probe, run_encode, run_ffmpeg, Clip, Part};
use crate::files::{output_folder, reserve_path};
use crate::jobs::{run_job, Job, Running, CANCELLED};
use crate::stream::{Input, Output};
use crate::thumbs::Thumbs;
use rayon::prelude::*;
use std::path::Path;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub async fn stitch_videos(
    app: AppHandle,
    running: State<'_, Arc<Running>>,
    id: u32,
    paths: Vec<String>,
    folder: Option<String>,
) -> Result<String, String> {
    let cache = app.state::<Thumbs>().dir().to_path_buf();
    run_job(app, running.inner(), id, move |job, progress| {
        let key = Path::new(paths.first().ok_or("Missing folder")?);
        let folder = output_folder(folder.as_deref(), key)?;
        stitch(job, &paths, folder, &cache, progress)
    })
    .await
}

fn stitch(
    job: &Job,
    paths: &[String],
    folder: &Path,
    cache: &Path,
    on_progress: &(dyn Fn(f64) + Sync),
) -> Result<String, String> {
    if paths.len() < 2 {
        return Err("Pick at least two videos".into());
    }
    let probe_one = |p: &String| {
        let path = Path::new(p);
        let _io = crate::disk::exclusive(path);
        probe(path)
    };
    let clips: Vec<Clip> = if paths.iter().any(|p| crate::disk::is_external(Path::new(p))) {
        paths.iter().map(probe_one).collect::<Result<_, String>>()
    } else {
        paths.par_iter().map(probe_one).collect()
    }?;
    if job.is_cancelled() {
        return Err(CANCELLED.into());
    }
    let key = &clips[0];
    let ext = key.output_ext();
    let same_container = ext == key.ext || (key.ext == "m4v" && ext == "mp4");
    let copyable = same_container && clips.iter().all(|c| c.signature() == key.signature());
    if let Some(clip) = (!copyable).then(|| endless(&clips)).flatten() {
        let name = clip.path.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("Couldn’t read the length of “{name}”"));
    }
    let _encoding = (!copyable).then(|| job.encode()).transpose()?;
    let stem = key.path.file_stem().unwrap_or_default().to_string_lossy();
    let target =
        reserve_path(folder, &format!("{stem} stitched"), ext).map_err(|e| e.to_string())?;
    let output = Output::new(target, cache);
    job.claim(output.target().to_path_buf());
    job.claim(output.render().to_path_buf());
    let total = clips.iter().map(|c| c.duration).sum::<f64>().max(0.001);

    let inputs: Vec<Input> = clips.iter().map(|c| Input::new(&c.path)).collect();
    let list = std::env::temp_dir().join(format!(
        "looky-stitch-{}-{}.txt",
        std::process::id(),
        output
            .target()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    ));
    let rendered = if copyable {
        job.claim(list.clone());
        concat_copy(&inputs, &list, ext)
            .and_then(|args| run_ffmpeg(job, args, output.render(), total, on_progress))
    } else {
        run_encode(
            job,
            |hardware| reencode(&clips, &inputs, ext, hardware),
            output.render(),
            total,
            on_progress,
        )
    };
    let result = rendered.and_then(|()| output.publish());
    let _ = std::fs::remove_file(&list);
    match result {
        Ok(()) => {
            on_progress(1.0);
            Ok(output.target().to_string_lossy().into_owned())
        }
        Err(e) => {
            output.discard();
            Err(e)
        }
    }
}

fn endless(clips: &[Clip]) -> Option<&Clip> {
    clips
        .iter()
        .find(|clip| clips[0].has_audio() && !clip.has_audio() && clip.duration <= 0.0)
}

fn concat_copy(inputs: &[Input], list: &Path, ext: &str) -> Result<Vec<String>, String> {
    let body: String = inputs
        .iter()
        .map(|input| format!("file '{}'\n", input.arg().replace('\'', "'\\''")))
        .collect();
    std::fs::write(list, body).map_err(|e| e.to_string())?;
    let mut args: Vec<String> = Vec::new();
    if inputs.iter().any(Input::is_streamed) {
        args.extend(["-protocol_whitelist", "file,http,tcp"].map(String::from));
    }
    args.extend(["-f", "concat", "-safe", "0", "-i"].map(String::from));
    args.push(list.to_string_lossy().into_owned());
    args.extend(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy"].map(String::from));
    if ext != "webm" {
        args.extend(["-movflags", "+faststart"].map(String::from));
    }
    Ok(args)
}

fn reencode(clips: &[Clip], inputs: &[Input], ext: &str, hardware: bool) -> Vec<String> {
    let key = &clips[0];
    let (w, h) = key.display_size();
    let (w, h) = (w & !1, h & !1);
    let fps = key.fps_expr();
    let webm = ext == "webm";
    let pix = key.pixel_format(webm);
    let audio = key.audio_format(webm);

    let mut args: Vec<String> = Vec::new();
    for input in inputs {
        args.extend(decoder_args(webm, hardware));
        args.push("-i".into());
        args.push(input.arg().to_string());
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
                "[{i}:v:0]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1,fps={fps}:start_time=0,format={pix}"
            ),
            audio: source,
            duration: clip.duration,
        });
    }
    args.extend(concat_filter(&parts, &audio));
    args.extend(key.encoder_args(webm, key.has_audio(), hardware));
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_clip_of_unknown_length_cannot_be_padded_with_silence() {
        let with_sound = |duration| Clip::sample(duration, true);
        let silent = |duration| Clip::sample(duration, false);

        assert!(endless(&[with_sound(4.0), silent(0.0)]).is_some());
        assert!(endless(&[with_sound(4.0), silent(2.0)]).is_none());
        assert!(endless(&[with_sound(4.0), with_sound(0.0)]).is_none());
        assert!(endless(&[silent(4.0), silent(0.0)]).is_none());
    }
}

use crate::ffmpeg::{probe, run_ffmpeg, DISK_FULL};
use crate::jobs::{run_job, Job, Running, CANCELLED};
use crate::stream::{Input, Output};
use crate::thumbs::Thumbs;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, State};

const PARALLEL_CLIPS: usize = 3;

type Span = (f64, f64);

#[derive(Deserialize)]
pub struct Section {
    start: f64,
    end: f64,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Keep,
    Remove,
    Clips,
}

#[derive(Serialize)]
pub struct Edited {
    outputs: Vec<String>,
    failures: Vec<String>,
}

#[tauri::command]
pub async fn edit_video(
    app: AppHandle,
    running: State<'_, Arc<Running>>,
    id: u32,
    path: String,
    sections: Vec<Section>,
    mode: Mode,
) -> Result<Edited, String> {
    let cache = app.state::<Thumbs>().dir().to_path_buf();
    run_job(app, running.inner(), id, move |job, progress| {
        edit(job, Path::new(&path), &cache, &sections, mode, progress)
    })
    .await
}

fn edit(
    job: &Job,
    path: &Path,
    cache: &Path,
    sections: &[Section],
    mode: Mode,
    on_progress: &(dyn Fn(f64) + Sync),
) -> Result<Edited, String> {
    let clip = {
        let _io = crate::disk::exclusive(path);
        probe(path)?
    };
    if job.is_cancelled() {
        return Err(CANCELLED.into());
    }
    if clip.duration <= 0.0 {
        return Err("Couldn’t read the video’s length".into());
    }
    let frame = 1.0 / clip.fps();
    let marked = merge(sections, clip.duration);
    if marked.is_empty() {
        return Err("None of the marked sections fall inside the video".into());
    }
    let spans = match mode {
        Mode::Keep => join(widen(&marked, frame, clip.duration)),
        Mode::Clips => widen(&marked, frame, clip.duration),
        Mode::Remove => complement(&marked, clip.duration, frame),
    };
    if spans.is_empty() {
        return Err("Everything is selected, so nothing would be left".into());
    }

    let outputs_spans: Vec<Vec<Span>> = match mode {
        Mode::Clips => spans.iter().map(|span| vec![*span]).collect(),
        _ => vec![spans],
    };
    let ext = clip.output_ext();
    let folder = path.parent().ok_or("Missing folder")?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut outputs: Vec<Output> = Vec::new();
    for i in 0..outputs_spans.len() {
        let name = match mode {
            Mode::Keep => format!("{stem} edit"),
            Mode::Remove => format!("{stem} cut"),
            Mode::Clips => format!("{stem} clip {}", i + 1),
        };
        match crate::files::reserve_path(folder, &name, ext) {
            Ok(target) => {
                let output = Output::new(target, cache);
                job.claim(output.target().to_path_buf());
                job.claim(output.render().to_path_buf());
                outputs.push(output);
            }
            Err(e) => {
                discard_all(&outputs);
                return Err(e.to_string());
            }
        }
    }

    let input = Input::new(path);
    let lengths: Vec<f64> = outputs_spans
        .iter()
        .map(|spans| spans.iter().map(|(start, end)| end - start).sum())
        .collect();
    let total = lengths.iter().sum::<f64>().max(0.001);
    let done = Mutex::new(vec![0.0; outputs.len()]);
    let full = AtomicBool::new(false);
    let render = |i: usize| -> Result<(), String> {
        if job.is_cancelled() {
            return Err(CANCELLED.into());
        }
        if full.load(Ordering::Relaxed) {
            outputs[i].discard();
            return Err(DISK_FULL.into());
        }
        let args = clip.cut_args(input.arg(), ext, &outputs_spans[i]);
        let result = run_ffmpeg(job, args, outputs[i].render(), lengths[i], &|fraction| {
            let mut done = done.lock().unwrap();
            done[i] = fraction * lengths[i];
            on_progress(done.iter().sum::<f64>() / total);
        })
        .and_then(|()| outputs[i].publish());
        if let Err(error) = &result {
            outputs[i].discard();
            if error == DISK_FULL {
                full.store(true, Ordering::Relaxed);
            }
        }
        result
    };
    let results = match run_parallel(outputs.len(), PARALLEL_CLIPS, render) {
        Ok(results) => results,
        Err(error) => {
            discard_all(&outputs);
            return Err(error);
        }
    };
    if job.is_cancelled() {
        discard_all(&outputs);
        return Err(CANCELLED.into());
    }
    let mut kept = Vec::new();
    let mut failures = Vec::new();
    for (output, result) in outputs.iter().zip(results) {
        match result {
            Ok(()) => kept.push(output.target().to_string_lossy().into_owned()),
            Err(error) => failures.push(error),
        }
    }
    if kept.is_empty() {
        return Err(failures
            .into_iter()
            .next()
            .unwrap_or_else(|| "ffmpeg failed".into()));
    }
    on_progress(1.0);
    Ok(Edited {
        outputs: kept,
        failures,
    })
}

fn run_parallel(
    count: usize,
    parallel: usize,
    render: impl Fn(usize) -> Result<(), String> + Sync,
) -> Result<Vec<Result<(), String>>, String> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(parallel.min(count).max(1))
        .build()
        .map_err(|e| e.to_string())?;
    Ok(pool.install(|| (0..count).into_par_iter().map(&render).collect()))
}

fn discard_all(outputs: &[Output]) {
    for output in outputs {
        output.discard();
    }
}

fn merge(sections: &[Section], duration: f64) -> Vec<Span> {
    join(
        sections
            .iter()
            .filter(|s| s.start.is_finite() && s.end.is_finite())
            .map(|s| (s.start.max(0.0), s.end.min(duration)))
            .filter(|(start, end)| end > start)
            .collect(),
    )
}

fn join(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut joined: Vec<Span> = Vec::new();
    for (start, end) in spans {
        match joined.last_mut() {
            Some(last) if start < last.1 => last.1 = last.1.max(end),
            _ => joined.push((start, end)),
        }
    }
    joined
}

fn widen(spans: &[Span], frame: f64, duration: f64) -> Vec<Span> {
    spans
        .iter()
        .map(|&(start, end)| {
            if end - start >= frame {
                (start, end)
            } else if start + frame <= duration {
                (start, start + frame)
            } else {
                ((duration - frame).max(0.0), duration)
            }
        })
        .collect()
}

fn complement(spans: &[Span], duration: f64, frame: f64) -> Vec<Span> {
    let mut gaps = Vec::new();
    let mut cursor = 0.0;
    for &(start, end) in spans {
        if start - cursor >= frame {
            gaps.push((cursor, start));
        }
        cursor = end;
    }
    if duration - cursor >= frame {
        gaps.push((cursor, duration));
    }
    gaps
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_24: f64 = 1.0 / 24.0;

    fn sections(spans: &[Span]) -> Vec<Section> {
        spans
            .iter()
            .map(|&(start, end)| Section { start, end })
            .collect()
    }

    #[test]
    fn merges_overlaps_and_clamps() {
        let merged = merge(
            &sections(&[(7.0, 8.0), (1.0, 3.0), (2.0, 5.0), (9.5, 12.0)]),
            10.0,
        );
        assert_eq!(merged, vec![(1.0, 5.0), (7.0, 8.0), (9.5, 10.0)]);
    }

    #[test]
    fn touching_sections_stay_apart() {
        let merged = merge(&sections(&[(5.0, 8.0), (2.0, 5.0)]), 10.0);
        assert_eq!(merged, vec![(2.0, 5.0), (5.0, 8.0)]);
    }

    #[test]
    fn keeps_short_marks_and_drops_invalid_ones() {
        let merged = merge(&sections(&[(5.0, 2.0), (3.0, 3.01), (f64::NAN, 4.0)]), 10.0);
        assert_eq!(merged, vec![(3.0, 3.01)]);
    }

    #[test]
    fn remove_takes_out_a_mark_shorter_than_two_frames() {
        assert_eq!(
            complement(&[(2.0, 2.06), (5.0, 6.0)], 10.0, FRAME_24),
            vec![(0.0, 2.0), (2.06, 5.0), (6.0, 10.0)]
        );
    }

    #[test]
    fn remove_drops_a_kept_tail_shorter_than_a_frame() {
        assert!(complement(&[(0.0, 5.98)], 6.0, FRAME_24).is_empty());
        assert_eq!(complement(&[(0.0, 5.9)], 6.0, FRAME_24), vec![(5.9, 6.0)]);
    }

    #[test]
    fn short_kept_sections_grow_to_one_frame_inside_the_video() {
        let widened = widen(&[(2.0, 2.01), (9.995, 10.0), (4.0, 5.0)], FRAME_24, 10.0);
        assert_eq!(widened[0], (2.0, 2.0 + FRAME_24));
        assert_eq!(widened[1], (10.0 - FRAME_24, 10.0));
        assert_eq!(widened[2], (4.0, 5.0));
    }
}

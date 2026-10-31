use crate::ffmpeg::{probe, run_ffmpeg};
use crate::jobs::{run_job, Job, Running, CANCELLED};
use rayon::prelude::*;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};

const MIN_SPAN: f64 = 0.04;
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

#[tauri::command]
pub async fn edit_video(
    app: AppHandle,
    running: State<'_, Arc<Running>>,
    id: u32,
    path: String,
    sections: Vec<Section>,
    mode: Mode,
) -> Result<Vec<String>, String> {
    run_job(app, running.inner(), id, move |job, progress| {
        edit(job, Path::new(&path), &sections, mode, progress)
    })
    .await
}

fn edit(
    job: &Job,
    path: &Path,
    sections: &[Section],
    mode: Mode,
    on_progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<String>, String> {
    let clip = probe(path)?;
    if job.is_cancelled() {
        return Err(CANCELLED.into());
    }
    if clip.duration <= 0.0 {
        return Err("Couldn’t read the video’s length".into());
    }
    let selected = merge(sections, clip.duration);
    if selected.is_empty() {
        return Err("None of the marked sections fall inside the video".into());
    }
    let spans = match mode {
        Mode::Keep | Mode::Clips => selected,
        Mode::Remove => complement(&selected, clip.duration),
    };
    if spans.is_empty() {
        return Err("Everything is selected, so nothing would be left".into());
    }

    let outputs_spans: Vec<Vec<Span>> = match mode {
        Mode::Clips => spans.iter().map(|span| vec![*span]).collect(),
        _ => vec![spans],
    };
    let ext = clip.output_ext();
    let folder = clip.path.parent().ok_or("Missing folder")?;
    let stem = clip.path.file_stem().unwrap_or_default().to_string_lossy();
    let mut outputs: Vec<PathBuf> = Vec::new();
    for i in 0..outputs_spans.len() {
        let name = match mode {
            Mode::Keep => format!("{stem} edit"),
            Mode::Remove => format!("{stem} cut"),
            Mode::Clips => format!("{stem} clip {}", i + 1),
        };
        match crate::files::reserve_path(folder, &name, ext) {
            Ok(output) => {
                job.claim(output.clone());
                outputs.push(output);
            }
            Err(e) => {
                remove_all(&outputs);
                return Err(e.to_string());
            }
        }
    }

    let lengths: Vec<f64> = outputs_spans
        .iter()
        .map(|spans| spans.iter().map(|(start, end)| end - start).sum())
        .collect();
    let total = lengths.iter().sum::<f64>().max(0.001);
    let done = Mutex::new(vec![0.0; outputs.len()]);
    let render = |i: usize| -> Result<(), String> {
        let args = clip.cut_args(ext, &outputs_spans[i]);
        run_ffmpeg(job, args, &outputs[i], lengths[i], &|fraction| {
            let mut done = done.lock().unwrap();
            done[i] = fraction * lengths[i];
            on_progress(done.iter().sum::<f64>() / total);
        })
    };
    let parallel = if crate::disk::is_external(path) {
        1
    } else {
        PARALLEL_CLIPS
    };
    if let Err(error) = run_parallel(job, outputs.len(), parallel, render) {
        remove_all(&outputs);
        return Err(error);
    }
    on_progress(1.0);
    Ok(outputs
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

fn run_parallel(
    job: &Job,
    count: usize,
    parallel: usize,
    render: impl Fn(usize) -> Result<(), String> + Sync,
) -> Result<(), String> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(parallel.min(count).max(1))
        .build()
        .map_err(|e| e.to_string())?;
    let errors: Vec<String> = pool.install(|| {
        (0..count)
            .into_par_iter()
            .filter_map(|i| {
                let result = render(i);
                if result.as_ref().is_err_and(|e| e != CANCELLED) {
                    job.cancel();
                }
                result.err()
            })
            .collect()
    });
    match errors.iter().find(|e| *e != CANCELLED).or(errors.first()) {
        Some(error) => Err(error.clone()),
        None => Ok(()),
    }
}

fn remove_all(paths: &[PathBuf]) {
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

fn merge(sections: &[Section], duration: f64) -> Vec<Span> {
    let mut spans: Vec<Span> = sections
        .iter()
        .filter(|s| s.start.is_finite() && s.end.is_finite())
        .map(|s| (s.start.max(0.0), s.end.min(duration)))
        .filter(|(start, end)| end - start >= MIN_SPAN)
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<Span> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

fn complement(spans: &[Span], duration: f64) -> Vec<Span> {
    let mut gaps = Vec::new();
    let mut cursor = 0.0;
    for &(start, end) in spans {
        if start - cursor >= MIN_SPAN {
            gaps.push((cursor, start));
        }
        cursor = end;
    }
    if duration - cursor >= MIN_SPAN {
        gaps.push((cursor, duration));
    }
    gaps
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn drops_reversed_tiny_and_invalid_sections() {
        let merged = merge(&sections(&[(5.0, 2.0), (3.0, 3.01), (f64::NAN, 4.0)]), 10.0);
        assert!(merged.is_empty());
    }

    #[test]
    fn complement_keeps_the_gaps() {
        assert_eq!(
            complement(&[(1.0, 5.0), (7.0, 8.0)], 10.0),
            vec![(0.0, 1.0), (5.0, 7.0), (8.0, 10.0)]
        );
        assert!(complement(&[(0.0, 10.0)], 10.0).is_empty());
    }
}

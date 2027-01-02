use crate::ffmpeg::{probe, run_encode, run_ffmpeg, DISK_FULL};
use crate::files::{output_folder, reserve_path, CLIP_PREFIX};
use crate::jobs::{run_job, Job, Running, CANCELLED};
use crate::stream::{Input, Output};
use crate::thumbs::Thumbs;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

type Span = (f64, f64);

#[derive(Deserialize)]
pub struct Section {
    start: f64,
    end: f64,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Remove,
    Clips,
    Slowmo,
}

#[derive(Serialize)]
pub struct Edited {
    outputs: Vec<String>,
    failures: Vec<String>,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn edit_video(
    app: AppHandle,
    running: State<'_, Arc<Running>>,
    id: u32,
    path: String,
    sections: Vec<Section>,
    mode: Mode,
    merge: bool,
    folder: Option<String>,
) -> Result<Edited, String> {
    let cache = app.state::<Thumbs>().dir().to_path_buf();
    run_job(app, running.inner(), id, move |job, progress| {
        let path = Path::new(&path);
        let folder = output_folder(folder.as_deref(), path)?;
        edit(job, path, folder, &cache, &sections, mode, merge, progress)
    })
    .await
}

#[allow(clippy::too_many_arguments)]
fn edit(
    job: &Job,
    path: &Path,
    folder: &Path,
    cache: &Path,
    sections: &[Section],
    mode: Mode,
    merge: bool,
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
    let whole = mode == Mode::Slowmo && sections.is_empty();
    let marked = marks(sections, clip.duration);
    if marked.is_empty() && !whole {
        return Err("None of the marked sections fall inside the video".into());
    }
    let spans = match mode {
        Mode::Slowmo if whole => vec![(0.0, clip.duration)],
        Mode::Clips | Mode::Slowmo if merge => join(widen(&marked, frame, clip.duration)),
        Mode::Clips | Mode::Slowmo => widen(&marked, frame, clip.duration),
        Mode::Remove => complement(&marked, clip.duration, frame),
    };
    if spans.is_empty() {
        return Err("Everything is selected, so nothing would be left".into());
    }

    let copies = whole && clip.retimes_losslessly();
    let _encoding = (!copies).then(|| job.encode()).transpose()?;
    let outputs_spans: Vec<Vec<Span>> = if mode == Mode::Remove || merge {
        vec![spans]
    } else {
        spans.iter().map(|span| vec![*span]).collect()
    };
    let ext = clip.output_ext();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut outputs: Vec<Output> = Vec::new();
    let name = match mode {
        Mode::Remove => format!("{stem} cut"),
        Mode::Clips => format!("{CLIP_PREFIX}{stem}"),
        Mode::Slowmo => format!("slowmo_{stem}"),
    };
    for _ in 0..outputs_spans.len() {
        match reserve_path(folder, &name, ext) {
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
    let stretch = if mode == Mode::Slowmo { 2.0 } else { 1.0 };
    let lengths: Vec<f64> = outputs_spans
        .iter()
        .map(|spans| stretch * spans.iter().map(|(start, end)| end - start).sum::<f64>())
        .collect();
    let total = lengths.iter().sum::<f64>().max(0.001);
    let mut finished = 0.0;
    let mut full = false;
    let mut results = Vec::new();
    for (i, output) in outputs.iter().enumerate() {
        if job.is_cancelled() {
            break;
        }
        let result = if full {
            Err(DISK_FULL.to_string())
        } else {
            let before = finished;
            let progress = |fraction: f64| on_progress((before + fraction * lengths[i]) / total);
            let slow = mode == Mode::Slowmo;
            let cut = |hardware| clip.cut_args(input.arg(), ext, &outputs_spans[i], slow, hardware);
            if copies {
                let args = clip.slow_copy_args(input.arg(), ext);
                run_ffmpeg(job, args, output.render(), lengths[i], &progress)
            } else {
                run_encode(job, cut, output.render(), lengths[i], &progress)
            }
            .and_then(|()| output.publish())
        };
        if let Err(error) = &result {
            output.discard();
            full |= error == DISK_FULL;
        }
        finished += lengths[i];
        results.push(result);
    }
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

fn discard_all(outputs: &[Output]) {
    for output in outputs {
        output.discard();
    }
}

fn marks(sections: &[Section], duration: f64) -> Vec<Span> {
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
        let merged = marks(
            &sections(&[(7.0, 8.0), (1.0, 3.0), (2.0, 5.0), (9.5, 12.0)]),
            10.0,
        );
        assert_eq!(merged, vec![(1.0, 5.0), (7.0, 8.0), (9.5, 10.0)]);
    }

    #[test]
    fn touching_sections_stay_apart() {
        let merged = marks(&sections(&[(5.0, 8.0), (2.0, 5.0)]), 10.0);
        assert_eq!(merged, vec![(2.0, 5.0), (5.0, 8.0)]);
    }

    #[test]
    fn keeps_short_marks_and_drops_invalid_ones() {
        let merged = marks(&sections(&[(5.0, 2.0), (3.0, 3.01), (f64::NAN, 4.0)]), 10.0);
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

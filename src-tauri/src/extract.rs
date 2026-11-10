use crate::jobs::{run_job, Job, Running, CANCELLED};
use crate::thumbs::Thumbs;
use rayon::prelude::*;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

const FOLDER: &str = "JPEG";
const PARALLEL: usize = 4;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Extracted {
    folder: String,
    written: usize,
    skipped: usize,
    failed: usize,
}

#[derive(PartialEq)]
enum Outcome {
    Written,
    Skipped,
    Failed,
}

#[tauri::command]
pub async fn extract_jpegs(
    app: AppHandle,
    running: State<'_, Arc<Running>>,
    id: u32,
    paths: Vec<String>,
) -> Result<Extracted, String> {
    let cache = app.state::<Thumbs>().dir().to_path_buf();
    run_job(app, running.inner(), id, move |job, progress| {
        extract(job, &paths, &cache, progress)
    })
    .await
}

fn extract(
    job: &Job,
    paths: &[String],
    cache: &Path,
    on_progress: &(dyn Fn(f64) + Sync),
) -> Result<Extracted, String> {
    let paths: Vec<PathBuf> = paths
        .iter()
        .map(PathBuf::from)
        .filter(|p| crate::raw::is_raw(p))
        .collect();
    let first = paths.first().ok_or("There are no RAW photos to extract")?;
    let folder = first.parent().ok_or("Missing folder")?.join(FOLDER);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(PARALLEL.min(paths.len()))
        .build()
        .map_err(|e| e.to_string())?;

    let done = AtomicUsize::new(0);
    let outcomes: Vec<Outcome> = pool.install(|| {
        paths
            .par_iter()
            .map(|path| {
                let outcome = if job.is_cancelled() {
                    Outcome::Failed
                } else {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        extract_one(job, path, cache)
                    }))
                    .unwrap_or(Outcome::Failed)
                };
                let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
                on_progress((finished as f64 / paths.len() as f64).min(0.99));
                outcome
            })
            .collect()
    });
    if job.is_cancelled() {
        return Err(CANCELLED.into());
    }

    let count = |kind: Outcome| outcomes.iter().filter(|o| **o == kind).count();
    let result = Extracted {
        folder: folder.to_string_lossy().into_owned(),
        written: count(Outcome::Written),
        skipped: count(Outcome::Skipped),
        failed: count(Outcome::Failed),
    };
    if result.written + result.skipped == 0 {
        return Err("Couldn’t extract a JPEG from any of the RAW photos".into());
    }
    on_progress(1.0);
    Ok(result)
}

fn extract_one(job: &Job, path: &Path, cache: &Path) -> Outcome {
    let (Some(parent), Some(stem), Some(name)) =
        (path.parent(), path.file_stem(), path.file_name())
    else {
        return Outcome::Failed;
    };
    let folder = parent.join(FOLDER);
    let target = folder.join(format!("{}.jpg", stem.to_string_lossy()));
    if target.exists() {
        return Outcome::Skipped;
    }
    let Some(bytes) = crate::thumbs::cache_key(path)
        .and_then(|key| crate::raw::extract_jpeg(path, cache, &key, job))
    else {
        return Outcome::Failed;
    };
    let _io = crate::disk::exclusive(path);
    if std::fs::create_dir_all(&folder).is_err() {
        return Outcome::Failed;
    }
    let staging = folder.join(format!(
        ".{}.{}.part",
        name.to_string_lossy(),
        std::process::id()
    ));
    job.claim(staging.clone());
    let modified = std::fs::metadata(path).and_then(|m| m.modified());
    let written = std::fs::write(&staging, &bytes)
        .and_then(|_| match modified {
            Ok(time) => std::fs::File::options()
                .write(true)
                .open(&staging)?
                .set_modified(time),
            Err(_) => Ok(()),
        })
        .and_then(|_| publish(&staging, &target));
    let _ = std::fs::remove_file(&staging);
    match written {
        Ok(()) => Outcome::Written,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Outcome::Skipped,
        Err(_) => Outcome::Failed,
    }
}

fn publish(staging: &Path, target: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(staging, target) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
            if target.exists() {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(staging, target)
        }
        linked => linked,
    }
}

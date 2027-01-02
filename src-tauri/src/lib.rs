mod disk;
mod edit;
mod extract;
mod ffmpeg;
mod files;
mod folders;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod imageio;
mod jobs;
mod media;
mod raw;
mod scan;
mod stitch;
mod stream;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod symbols;
mod sync;
mod thumbs;
mod video;

use percent_encoding::percent_decode_str;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sync::lock;
use tauri::http::{Response, StatusCode};
use tauri::{Emitter, Manager};
use thumbs::Thumbs;

struct PendingOpen(Mutex<Option<String>>);

struct Opened(Mutex<Vec<PathBuf>>);

impl Opened {
    fn allow(&self, dir: &Path) {
        let real = dir.canonicalize();
        let mut roots = lock(&self.0);
        for root in [dir.to_path_buf()].into_iter().chain(real) {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }

    fn permits(&self, path: &Path) -> bool {
        let Ok(real) = path.canonicalize() else {
            return false;
        };
        lock(&self.0).iter().any(|root| real.starts_with(root))
    }
}

fn permit(app: &tauri::AppHandle) -> impl FnOnce(&Path) -> bool + Send + 'static {
    let app = app.clone();
    move |path| app.state::<Opened>().permits(path)
}

const SCAN_PROGRESS_EVERY: Duration = Duration::from_millis(150);

#[tauri::command]
async fn scan_folder(
    app: tauri::AppHandle,
    path: String,
    recursive: bool,
) -> Result<Vec<scan::MediaItem>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = PathBuf::from(&path);
        if !dir.is_dir() {
            return Err(format!("{} is not a folder", dir.display()));
        }
        app.state::<Opened>().allow(&dir);
        let last = Mutex::new(Instant::now());
        scan::scan(&dir, recursive, |done, total| {
            let due = last.try_lock().is_ok_and(|mut last| {
                let due = last.elapsed() >= SCAN_PROGRESS_EVERY;
                if due {
                    *last = Instant::now();
                }
                due
            });
            if due {
                let _ = app.emit(
                    "scan-progress",
                    serde_json::json!({ "path": path, "done": done, "total": total }),
                );
            }
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn exif(path: String) -> Vec<scan::ExifField> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(path);
        let _io = disk::urgent(&path);
        scan::exif_fields(&path)
    })
    .await
    .unwrap_or_default()
}

#[tauri::command(async)]
fn is_dir(path: String) -> bool {
    PathBuf::from(path).is_dir()
}

#[tauri::command]
fn take_open_path(pending: tauri::State<PendingOpen>) -> Option<String> {
    lock(&pending.0).take()
}

fn resolve(path: PathBuf) -> String {
    std::fs::canonicalize(&path)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn thumb_response(thumb: Option<thumbs::Thumb>) -> Response<Vec<u8>> {
    match thumb {
        Some(t) => Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", t.mime)
            .header("Cache-Control", "max-age=31536000, immutable")
            .header("Access-Control-Allow-Origin", "*")
            .body(t.bytes),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header("Access-Control-Allow-Origin", "*")
            .body(Vec::new()),
    }
    .unwrap()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(jobs::Running::default()))
        .manage(Opened(Mutex::new(Vec::new())))
        .manage(folders::Watching::default())
        .manage(PendingOpen(Mutex::new(
            std::env::args()
                .skip(1)
                .find(|a| !a.starts_with('-'))
                .map(|a| resolve(PathBuf::from(a))),
        )))
        .setup(|app| {
            let dir = app.path().app_cache_dir()?.join("thumbs");
            app.manage(Thumbs::new(dir));
            Ok(())
        })
        .register_uri_scheme_protocol("symbol", |_ctx, request| {
            let name = request.uri().path().trim_start_matches('/');
            #[cfg(target_os = "macos")]
            return symbols::respond(name);
            #[cfg(not(target_os = "macos"))]
            return thumb_response(None);
        })
        .register_asynchronous_uri_scheme_protocol("media", |ctx, request, responder| {
            let raw = request.uri().path().trim_start_matches('/');
            let path = PathBuf::from(percent_decode_str(raw).decode_utf8_lossy().into_owned());
            let range = request
                .headers()
                .get("range")
                .and_then(|v| v.to_str().ok())
                .map(String::from);
            let permitted = permit(ctx.app_handle());
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(if permitted(&path) {
                    media::respond(&path, range.as_deref())
                } else {
                    media::denied()
                })
            });
        })
        .register_asynchronous_uri_scheme_protocol("preview", |ctx, request, responder| {
            let raw = request.uri().path().trim_start_matches('/');
            let path = PathBuf::from(percent_decode_str(raw).decode_utf8_lossy().into_owned());
            let app = ctx.app_handle();
            app.state::<Thumbs>()
                .enqueue_full(path, permit(app), move |thumb| {
                    responder.respond(thumb_response(thumb))
                });
        })
        .register_asynchronous_uri_scheme_protocol("thumb", |ctx, request, responder| {
            let raw = request.uri().path().trim_start_matches('/');
            let path = PathBuf::from(percent_decode_str(raw).decode_utf8_lossy().into_owned());
            let app = ctx.app_handle();
            app.state::<Thumbs>()
                .enqueue(path, permit(app), move |thumb| {
                    responder.respond(thumb_response(thumb))
                });
        })
        .invoke_handler(tauri::generate_handler![
            scan_folder,
            exif,
            files::move_to_trash,
            files::move_to_folder,
            files::move_as_clip,
            files::move_back,
            folders::list_folders,
            folders::watch_folders,
            folders::create_folder,
            folders::rename_folder,
            folders::remove_empty_folder,
            stitch::stitch_videos,
            ffmpeg::video_format,
            jobs::cancel_job,
            edit::edit_video,
            extract::extract_jpegs,
            is_dir,
            take_open_path
        ])
        .build(tauri::generate_context!())
        .expect("error while building looky");

    app.run(|_handle, _event| {
        if let tauri::RunEvent::Exit = _event {
            _handle.state::<Arc<jobs::Running>>().shutdown();
        }
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Opened { urls } = _event {
            if let Some(path) = urls.iter().find_map(|u| u.to_file_path().ok()) {
                let app = _handle.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let path = resolve(path);
                    *lock(&app.state::<PendingOpen>().0) = Some(path);
                    let _ = app.emit("open-path", ());
                });
            }
        }
    });
}

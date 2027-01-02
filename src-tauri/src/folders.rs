use notify::{Config, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

const SETTLE: Duration = Duration::from_millis(250);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    path: String,
    name: String,
    count: usize,
    has_folders: bool,
}

#[derive(Serialize)]
pub struct Listing {
    count: usize,
    folders: Vec<Folder>,
}

#[derive(Clone, Serialize)]
struct Changed<'a> {
    root: &'a str,
    folders: Option<Vec<String>>,
}

#[derive(Default)]
pub struct Watching(Mutex<Option<RecommendedWatcher>>);

#[tauri::command]
pub async fn list_folders(path: String) -> Result<Listing, String> {
    tauri::async_runtime::spawn_blocking(move || list(Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn watch_folders(app: tauri::AppHandle, path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let emitter = app.clone();
        let root = path.clone();
        let watcher = watch(PathBuf::from(path), move |folders| {
            let folders = folders.map(|changed| {
                changed
                    .iter()
                    .map(|folder| folder.to_string_lossy().into_owned())
                    .collect()
            });
            let _ = emitter.emit(
                "folders-changed",
                Changed {
                    root: &root,
                    folders,
                },
            );
        })?;
        let previous = crate::sync::lock(&app.state::<Watching>().0).replace(watcher);
        drop(previous);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e: notify::Error| e.to_string())
}

#[tauri::command]
pub async fn create_folder(parent: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || create(Path::new(&parent)))
        .await
        .map_err(|e| e.to_string())?
        .map(|folder| folder.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn rename_folder(path: String, name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || rename(Path::new(&path), &name))
        .await
        .map_err(|e| e.to_string())?
        .map(|folder| folder.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn remove_empty_folder(path: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || remove_empty(Path::new(&path)))
        .await
        .unwrap_or(false)
}

fn remove_empty(folder: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    if entries
        .flatten()
        .any(|entry| entry.file_name() != ".DS_Store")
    {
        return false;
    }
    let _ = std::fs::remove_file(folder.join(".DS_Store"));
    std::fs::remove_dir(folder).is_ok()
}

fn create(parent: &Path) -> std::io::Result<PathBuf> {
    for folder in crate::files::candidates(parent, "untitled folder", "") {
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

fn rename(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('.') || name.contains(['/', ':']) {
        return Err(format!("“{name}” can’t be used as a name"));
    }
    let target = folder.with_file_name(name);
    if target.symlink_metadata().is_ok() && !same_entry(folder, &target) {
        return Err(format!("“{name}” already exists"));
    }
    std::fs::rename(folder, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

#[cfg(unix)]
fn same_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.symlink_metadata(), b.symlink_metadata()) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_entry(_a: &Path, _b: &Path) -> bool {
    false
}

fn contents(dir: &Path) -> std::io::Result<(usize, Vec<PathBuf>)> {
    let mut count = 0;
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if crate::scan::is_hidden(&path) {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => folders.push(path),
            Ok(kind) if kind.is_file() && crate::scan::kind_of(&path).is_some() => count += 1,
            _ => {}
        }
    }
    Ok((count, folders))
}

fn list(dir: &Path) -> std::io::Result<Listing> {
    let external = crate::disk::is_external(dir);
    let read = |path: &Path| {
        let _io = external.then(|| crate::disk::take(crate::disk::Priority::Urgent));
        contents(path)
    };
    let describe = |path: PathBuf| {
        let (count, inside) = read(&path).unwrap_or_default();
        Folder {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: path.to_string_lossy().into_owned(),
            count,
            has_folders: !inside.is_empty(),
        }
    };
    let (count, paths) = read(dir)?;
    let folders = if external {
        paths.into_iter().map(describe).collect()
    } else {
        paths.into_par_iter().map(describe).collect()
    };
    Ok(Listing { count, folders })
}

fn watch(
    root: PathBuf,
    on_change: impl Fn(Option<BTreeSet<PathBuf>>) + Send + 'static,
) -> notify::Result<RecommendedWatcher> {
    let (events, received) = mpsc::channel();
    let names = EventKindMask::CREATE | EventKindMask::REMOVE | EventKindMask::MODIFY_NAME;
    let mut watcher = RecommendedWatcher::new(events, Config::default().with_event_kinds(names))?;
    watcher.watch(&root, RecursiveMode::Recursive)?;
    std::thread::spawn(move || {
        while let Ok(first) = received.recv() {
            let deadline = Instant::now() + SETTLE;
            let mut batch = vec![first];
            while let Ok(next) =
                received.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                batch.push(next);
            }
            let folders = changed(&root, batch);
            if !folders.as_ref().is_some_and(BTreeSet::is_empty) {
                on_change(folders);
            }
        }
    });
    Ok(watcher)
}

fn changed(root: &Path, batch: Vec<notify::Result<notify::Event>>) -> Option<BTreeSet<PathBuf>> {
    let mut folders = BTreeSet::new();
    for event in batch {
        let event = event.ok().filter(|event| !event.need_rescan())?;
        for path in event.paths {
            if hidden_below(root, &path) {
                continue;
            }
            if let Some(parent) = path.parent() {
                folders.insert(parent.to_path_buf());
            }
        }
    }
    Some(folders)
}

fn hidden_below(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|inside| {
        inside
            .components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, Event, EventKind, Flag};

    fn created(path: &str) -> notify::Result<Event> {
        Ok(Event::new(EventKind::Create(CreateKind::Any)).add_path(PathBuf::from(path)))
    }

    #[test]
    fn lists_folders_with_their_media_counts() {
        let root = std::env::temp_dir().join(format!("looky-folders-{}", std::process::id()));
        let keep = root.join("Keep");
        std::fs::create_dir_all(keep.join("Best")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::create_dir_all(root.join("Empty")).unwrap();
        for file in ["a.jpg", "b.MOV", "notes.txt", ".c.jpg"] {
            std::fs::write(keep.join(file), b"").unwrap();
        }
        std::fs::write(root.join("top.png"), b"").unwrap();

        let listing = list(&root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        let mut folders: Vec<_> = listing
            .folders
            .iter()
            .map(|f| (f.name.as_str(), f.count, f.has_folders))
            .collect();
        folders.sort();
        assert_eq!(listing.count, 1);
        assert_eq!(folders, [("Empty", 0, false), ("Keep", 2, true)]);
    }

    #[test]
    fn new_folders_take_the_first_free_name() {
        let root = std::env::temp_dir().join(format!("looky-create-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();

        let first = create(&root).unwrap();
        let second = create(&root).unwrap();
        let both = (first.is_dir(), second.is_dir());
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(first, root.join("untitled folder"));
        assert_eq!(second, root.join("untitled folder 2"));
        assert_eq!(both, (true, true));
    }

    #[test]
    fn only_folders_without_files_are_removed() {
        let root = std::env::temp_dir().join(format!("looky-empty-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Keep")).unwrap();
        std::fs::create_dir_all(root.join("Delete")).unwrap();
        std::fs::write(root.join("Keep").join(".DS_Store"), b"").unwrap();
        std::fs::write(root.join("Delete").join(".DS_Store"), b"").unwrap();
        std::fs::write(root.join("Delete").join("a.jpg"), b"a").unwrap();

        let removed = (
            remove_empty(&root.join("Keep")),
            remove_empty(&root.join("Delete")),
            remove_empty(&root.join("Missing")),
        );
        let left = (
            root.join("Keep").exists(),
            root.join("Delete").join("a.jpg").is_file(),
            root.join("Delete").join(".DS_Store").is_file(),
        );
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(removed, (true, false, false));
        assert_eq!(left, (false, true, true));
    }

    #[test]
    fn renaming_keeps_contents_and_refuses_taken_or_unusable_names() {
        let root = std::env::temp_dir().join(format!("looky-rename-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Keep")).unwrap();
        std::fs::create_dir_all(root.join("Reject")).unwrap();
        std::fs::write(root.join("Keep").join("a.jpg"), b"").unwrap();
        std::fs::write(root.join("notes.txt"), b"").unwrap();

        let best = rename(&root.join("Keep"), " Best ");
        let recased = rename(&root.join("Best"), "best");
        let kept = root.join("best").join("a.jpg").is_file();
        let names: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let refused: Vec<_> = ["Reject", "notes.txt", "", " ", ".hidden", "a/b", "a:b"]
            .into_iter()
            .filter(|name| rename(&root.join("best"), name).is_err())
            .collect();
        let untouched = root.join("Reject").is_dir() && root.join("notes.txt").is_file();
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(best, Ok(root.join("Best")));
        assert_eq!(recased, Ok(root.join("best")));
        assert!(kept && untouched);
        assert!(names.contains(&"best".to_string()) && !names.contains(&"Best".to_string()));
        assert_eq!(refused.len(), 7);
    }

    #[test]
    fn reports_the_folders_whose_contents_changed() {
        let batch = vec![
            created("/shoot/Keep/a.jpg"),
            created("/shoot/Keep/b.jpg"),
            created("/shoot/Reject"),
            created("/shoot/.DS_Store"),
            created("/shoot/Keep/.a.mov.42.part"),
        ];
        let folders = changed(Path::new("/shoot"), batch).unwrap();
        assert_eq!(
            folders.into_iter().collect::<Vec<_>>(),
            [PathBuf::from("/shoot"), PathBuf::from("/shoot/Keep")]
        );
    }

    #[test]
    fn watching_reports_changes_under_the_path_it_was_given() {
        let root = std::env::temp_dir().join(format!("looky-watch-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Day 1")).unwrap();
        let (reports, reported) = mpsc::channel();
        let _watcher = watch(root.clone(), move |folders| {
            let _ = reports.send(folders);
        })
        .unwrap();

        std::fs::create_dir(root.join("Keep")).unwrap();
        std::fs::write(root.join("Day 1").join("a.jpg"), b"").unwrap();
        std::fs::write(root.join("Day 1").join(".a.jpg.part"), b"").unwrap();

        let mut seen = BTreeSet::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !(seen.contains(&root) && seen.contains(&root.join("Day 1"))) {
            let wait = deadline.saturating_duration_since(Instant::now());
            let folders = reported.recv_timeout(wait).expect("no change reported");
            seen.extend(folders.expect("events were dropped"));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn asks_for_everything_when_events_were_dropped() {
        let dropped = Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan));
        assert!(changed(Path::new("/shoot"), vec![created("/shoot/a.jpg"), dropped]).is_none());
        let failed = Err(notify::Error::generic("lost"));
        assert!(changed(Path::new("/shoot"), vec![failed]).is_none());
    }
}

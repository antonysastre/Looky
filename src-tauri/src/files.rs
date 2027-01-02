use serde::Serialize;
use std::path::{Path, PathBuf};

pub const CLIP_PREFIX: &str = "clip_";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    path: String,
    created: Option<String>,
}

#[tauri::command]
pub fn move_to_trash(path: String) -> Result<Option<String>, String> {
    trash(Path::new(&path)).map(|p| p.map(|p| p.to_string_lossy().into_owned()))
}

#[cfg(target_os = "macos")]
fn trash(path: &Path) -> Result<Option<PathBuf>, String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let raw = path.to_str().ok_or("Unsupported file name")?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(raw));
    let mut trashed = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut trashed))
        .map_err(|e| e.localizedDescription().to_string())?;
    Ok(trashed
        .and_then(|u| u.path())
        .map(|p| PathBuf::from(p.to_string())))
}

#[cfg(not(target_os = "macos"))]
fn trash(path: &Path) -> Result<Option<PathBuf>, String> {
    trash::delete(path).map_err(|e| e.to_string())?;
    Ok(None)
}

#[tauri::command]
pub async fn move_to_folder(path: String, folder: String) -> Result<Moved, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let source = Path::new(&path);
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        relocate(source, Path::new(&folder), &stem)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn move_as_clip(path: String, folder: Option<String>) -> Result<Moved, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let source = Path::new(&path);
        let folder = output_folder(folder.as_deref(), source)?;
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        relocate(source, folder, &clip_stem(&stem)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn clip_stem(stem: &str) -> String {
    if stem.starts_with(CLIP_PREFIX) {
        stem.to_string()
    } else {
        format!("{CLIP_PREFIX}{stem}")
    }
}

#[tauri::command]
pub async fn move_back(from: String, to: String, created: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        restore(
            Path::new(&from),
            Path::new(&to),
            created.as_deref().map(Path::new),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

fn relocate(source: &Path, folder: &Path, stem: &str) -> std::io::Result<Moved> {
    if source.parent() == Some(folder) && source.file_stem().is_some_and(|s| s == stem) {
        return Ok(Moved {
            path: source.to_string_lossy().into_owned(),
            created: None,
        });
    }
    let created = folder
        .ancestors()
        .take_while(|dir| !dir.exists())
        .last()
        .map(|dir| dir.to_string_lossy().into_owned());
    std::fs::create_dir_all(folder)?;
    let ext = source
        .extension()
        .map(|e| e.to_string_lossy())
        .unwrap_or_default();
    let target = reserve_path(folder, stem, &ext)?;
    claim(source, &target)?;
    Ok(Moved {
        path: target.to_string_lossy().into_owned(),
        created,
    })
}

fn restore(from: &Path, to: &Path, created: Option<&Path>) -> Result<(), String> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    if !from.exists() {
        return Err(format!("“{name}” is no longer where it was moved to"));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let folder = from.is_dir();
    let reserved = if folder {
        std::fs::create_dir(to)
    } else {
        std::fs::File::create_new(to).map(drop)
    };
    match reserved {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!("Another “{name}” is already in its place"));
        }
        Err(e) => return Err(e.to_string()),
        Ok(()) => {}
    }
    if folder {
        std::fs::rename(from, to).map_err(|e| {
            let _ = std::fs::remove_dir(to);
            e.to_string()
        })?;
    } else {
        claim(from, to).map_err(|e| e.to_string())?;
    }
    if let Some(top) = created {
        for dir in from
            .ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(top))
        {
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
        }
    }
    Ok(())
}

fn claim(source: &Path, target: &Path) -> std::io::Result<()> {
    transfer(source, target).inspect_err(|_| {
        let _ = std::fs::remove_file(target);
    })
}

fn transfer(source: &Path, target: &Path) -> std::io::Result<()> {
    if std::fs::rename(source, target).is_ok() {
        return Ok(());
    }
    let modified = std::fs::metadata(source)?.modified()?;
    let staging = target.with_file_name(format!(
        ".{}.{}.part",
        target.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let copied = std::fs::copy(source, &staging)
        .and_then(|_| {
            std::fs::File::options()
                .write(true)
                .open(&staging)?
                .set_modified(modified)
        })
        .and_then(|_| std::fs::rename(&staging, target));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&staging);
        return Err(e);
    }
    if let Err(e) = std::fs::remove_file(source) {
        let _ = std::fs::remove_file(target);
        return Err(e);
    }
    Ok(())
}

pub fn output_folder<'a>(chosen: Option<&'a str>, source: &'a Path) -> Result<&'a Path, String> {
    chosen
        .map(Path::new)
        .filter(|folder| folder.is_dir())
        .or(source.parent())
        .ok_or_else(|| "Missing folder".into())
}

pub fn reserve_path(folder: &Path, stem: &str, ext: &str) -> std::io::Result<PathBuf> {
    for path in candidates(folder, stem, ext) {
        match std::fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

pub fn candidates<'a>(
    folder: &'a Path,
    stem: &'a str,
    ext: &'a str,
) -> impl Iterator<Item = PathBuf> + 'a {
    let ext = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    (1..).map(move |n| match n {
        1 => folder.join(format!("{stem}{ext}")),
        n => folder.join(format!("{stem} {n}{ext}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_videos_go_to_the_chosen_folder_only_while_it_exists() {
        let root = std::env::temp_dir().join(format!("looky-output-{}", std::process::id()));
        let edits = root.join("Edits");
        std::fs::create_dir_all(&edits).unwrap();
        std::fs::write(root.join("notes.txt"), b"").unwrap();
        let source = root.join("a.mp4");
        let pick = |folder: &Path| output_folder(folder.to_str(), &source).map(Path::to_path_buf);

        let chosen = pick(&edits);
        let gone = pick(&root.join("Gone"));
        let file = pick(&root.join("notes.txt"));
        let none = output_folder(None, &source).map(Path::to_path_buf);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(chosen, Ok(edits));
        assert_eq!(gone, Ok(root.clone()));
        assert_eq!(file, Ok(root.clone()));
        assert_eq!(none, Ok(root));
    }

    #[test]
    fn a_whole_clip_moves_under_the_clip_name_once() {
        let root = std::env::temp_dir().join(format!("looky-clip-{}", std::process::id()));
        let edits = root.join("Edits");
        std::fs::create_dir_all(&edits).unwrap();
        std::fs::write(root.join("a.mp4"), b"a").unwrap();
        std::fs::write(root.join("b.mp4"), b"b").unwrap();

        let renamed = relocate(&root.join("a.mp4"), &root, &clip_stem("a")).unwrap();
        let again = relocate(&root.join("clip_a.mp4"), &root, &clip_stem("clip_a")).unwrap();
        let moved = relocate(&root.join("b.mp4"), &edits, &clip_stem("b")).unwrap();
        let left = root.join("a.mp4").exists() || root.join("b.mp4").exists();
        let content = std::fs::read(edits.join("clip_b.mp4")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(Path::new(&renamed.path), root.join("clip_a.mp4"));
        assert_eq!(again.path, renamed.path);
        assert_eq!(Path::new(&moved.path), edits.join("clip_b.mp4"));
        assert!(!left);
        assert_eq!(content, b"b");
    }

    #[test]
    fn a_trashed_folder_goes_back_with_its_contents_unless_its_place_is_taken() {
        let root = std::env::temp_dir().join(format!("looky-restore-{}", std::process::id()));
        let trash = root.join("trash");
        let keep = root.join("shoot").join("Keep");
        std::fs::create_dir_all(keep.join("Best")).unwrap();
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::write(keep.join("Best").join("a.jpg"), b"a").unwrap();

        std::fs::rename(&keep, trash.join("Keep")).unwrap();
        let back = restore(&trash.join("Keep"), &keep, None);
        let whole = keep.join("Best").join("a.jpg").is_file() && !trash.join("Keep").exists();

        std::fs::rename(&keep, trash.join("Keep")).unwrap();
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::write(keep.join("new.jpg"), b"n").unwrap();
        let taken = restore(&trash.join("Keep"), &keep, None);
        let untouched = keep.join("new.jpg").is_file()
            && trash.join("Keep").join("Best").join("a.jpg").is_file();
        let gone = restore(
            &trash.join("Missing"),
            &root.join("shoot").join("Missing"),
            None,
        );
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(back, Ok(()));
        assert!(whole);
        assert_eq!(
            taken,
            Err("Another “Keep” is already in its place".to_string())
        );
        assert!(untouched);
        assert!(gone.is_err());
    }
}

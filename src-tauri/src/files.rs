use serde::Serialize;
use std::path::{Path, PathBuf};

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
    tauri::async_runtime::spawn_blocking(move || relocate(Path::new(&path), Path::new(&folder)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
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

fn relocate(source: &Path, folder: &Path) -> std::io::Result<Moved> {
    if source.parent() == Some(folder) {
        return Ok(Moved {
            path: source.to_string_lossy().into_owned(),
            created: None,
        });
    }
    let created = first_missing(folder).map(|dir| dir.to_string_lossy().into_owned());
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let ext = source
        .extension()
        .map(|e| e.to_string_lossy())
        .unwrap_or_default();
    let target = reserve_path(folder, &stem, &ext)?;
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
    if let (Some(top), Some(parent)) = (created, from.parent()) {
        remove_empty(parent, top);
    }
    Ok(())
}

fn first_missing(folder: &Path) -> Option<&Path> {
    folder.ancestors().take_while(|dir| !dir.exists()).last()
}

fn remove_empty(folder: &Path, top: &Path) {
    for dir in folder.ancestors().take_while(|dir| dir.starts_with(top)) {
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
    }
}

pub fn saving_in<T>(folder: &Path, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let created = first_missing(folder);
    let result = work();
    if let (Err(_), Some(top)) = (&result, created) {
        remove_empty(folder, top);
    }
    result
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

pub fn reserve_path(folder: &Path, stem: &str, ext: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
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
    fn a_failed_export_removes_only_the_empty_folders_it_created() {
        let root = std::env::temp_dir().join(format!("looky-output-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let folder = root.join("Video").join("Edit");
        let failing = || -> Result<(), String> {
            let target = reserve_path(&folder, "a", "mp4").unwrap();
            std::fs::remove_file(target).unwrap();
            Err("failed".into())
        };

        let failed = saving_in(&folder, failing);
        let cleaned = !root.join("Video").exists() && root.exists();
        let saved = saving_in(&folder, || {
            reserve_path(&folder, "a", "mp4").map_err(|e| e.to_string())
        });
        let kept = saving_in(&folder, failing).is_err() && folder.join("a.mp4").is_file();
        std::fs::remove_file(folder.join("a.mp4")).unwrap();
        let existing = saving_in(&folder, failing).is_err() && folder.is_dir();
        std::fs::remove_dir_all(&root).unwrap();

        assert!(failed.is_err());
        assert!(cleaned);
        assert_eq!(saved, Ok(folder.join("a.mp4")));
        assert!(kept);
        assert!(existing);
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

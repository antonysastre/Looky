use crate::sync::{lock, wait};
use std::cell::Cell;
use std::fs::File;
use std::io::{Read, Write};
use std::marker::PhantomData;
use std::path::Path;
use std::sync::{Condvar, Mutex, OnceLock};

const COPY_CHUNK: usize = 16 * 1024 * 1024;

struct State {
    busy: bool,
    urgent: usize,
}

static STATE: Mutex<State> = Mutex::new(State {
    busy: false,
    urgent: 0,
});
static FREE: Condvar = Condvar::new();

thread_local! {
    static HELD: Cell<usize> = const { Cell::new(0) };
}

pub struct Turn(PhantomData<*const ()>);

#[derive(Clone, Copy, PartialEq)]
pub enum Priority {
    Background,
    Urgent,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let held = HELD.get() - 1;
        HELD.set(held);
        if held == 0 {
            lock(&STATE).busy = false;
            FREE.notify_all();
        }
    }
}

pub fn take(priority: Priority) -> Turn {
    take_turn(priority == Priority::Urgent)
}

fn take_turn(urgent: bool) -> Turn {
    let held = HELD.get();
    HELD.set(held + 1);
    if held > 0 {
        return Turn(PhantomData);
    }
    let mut state = lock(&STATE);
    if urgent {
        state.urgent += 1;
    }
    while state.busy || (!urgent && state.urgent > 0) {
        state = wait(&FREE, state);
    }
    if urgent {
        state.urgent -= 1;
    }
    state.busy = true;
    Turn(PhantomData)
}

#[cfg(unix)]
fn device(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| m.dev())
}

#[cfg(not(unix))]
fn device(_path: &Path) -> Option<u64> {
    None
}

fn home_device() -> Option<u64> {
    static HOME: OnceLock<Option<u64>> = OnceLock::new();
    *HOME.get_or_init(|| device(Path::new(&std::env::var_os("HOME")?)))
}

pub fn is_external(path: &Path) -> bool {
    match (home_device(), device(path)) {
        (Some(home), Some(dev)) => dev != home,
        _ => false,
    }
}

pub fn turn(path: &Path, priority: Priority) -> Option<Turn> {
    is_external(path).then(|| take(priority))
}

pub fn copy_in_turns(
    from: &Path,
    to: &Path,
    priority: Priority,
    on_chunk: impl Fn(u64, u64) -> bool,
) -> std::io::Result<()> {
    let reads = is_external(from);
    let writes = to.parent().is_some_and(is_external);
    copy(from, to, reads, writes, priority, on_chunk)
}

fn copy(
    from: &Path,
    to: &Path,
    reads: bool,
    writes: bool,
    priority: Priority,
    on_chunk: impl Fn(u64, u64) -> bool,
) -> std::io::Result<()> {
    let mut source = File::open(from)?;
    let total = source.metadata()?.len();
    let mut target = {
        let _io = writes.then(|| take(priority));
        File::create(to)?
    };
    let mut buffer = vec![0u8; COPY_CHUNK];
    let mut copied = 0;
    loop {
        let read = {
            let _io = reads.then(|| take(priority));
            source.read(&mut buffer)?
        };
        if read == 0 {
            return Ok(());
        }
        {
            let _io = writes.then(|| take(priority));
            target.write_all(&buffer[..read])?;
            if writes {
                let _ = target.sync_data();
            }
        }
        copied += read as u64;
        if !on_chunk(copied, total) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
    }
}

pub fn exclusive(path: &Path) -> Option<Turn> {
    turn(path, Priority::Background)
}

pub fn urgent(path: &Path) -> Option<Turn> {
    turn(path, Priority::Urgent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    #[test]
    fn urgent_turns_go_before_waiting_background_turns() {
        let first = take_turn(false);
        let (tx, rx) = mpsc::channel();
        let order = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for i in 0..4 {
            let tx = tx.clone();
            let order = order.clone();
            handles.push(std::thread::spawn(move || {
                let _turn = take_turn(false);
                tx.send(("background", i, order.fetch_add(1, Ordering::SeqCst)))
                    .unwrap();
            }));
        }
        std::thread::sleep(Duration::from_millis(50));
        let urgent_tx = tx.clone();
        let urgent_order = order.clone();
        let urgent = std::thread::spawn(move || {
            let _turn = take_turn(true);
            urgent_tx
                .send(("urgent", 0, urgent_order.fetch_add(1, Ordering::SeqCst)))
                .unwrap();
        });
        std::thread::sleep(Duration::from_millis(50));
        drop(first);
        for handle in handles {
            handle.join().unwrap();
        }
        urgent.join().unwrap();
        drop(tx);
        let mut turns: Vec<_> = rx.iter().collect();
        turns.sort_by_key(|t| t.2);
        assert_eq!(turns[0].0, "urgent");
        assert_eq!(turns.len(), 5);
    }

    #[test]
    fn a_thread_can_take_its_turn_again_without_waiting() {
        let outer = take_turn(false);
        let inner = take_turn(true);
        drop(inner);
        let still_held = lock(&STATE).busy;
        drop(outer);

        assert!(still_held);
    }

    #[test]
    fn writes_to_an_external_drive_wait_for_their_turn() {
        let dir = std::env::temp_dir().join(format!("looky-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, queued, free) = (dir.join("from"), dir.join("queued"), dir.join("free"));
        std::fs::write(&from, b"frames").unwrap();

        let held = take_turn(false);
        copy(&from, &free, false, false, Priority::Background, |_, _| {
            true
        })
        .unwrap();
        let writer = std::thread::spawn({
            let (from, queued) = (from.clone(), queued.clone());
            move || {
                copy(&from, &queued, false, true, Priority::Background, |_, _| {
                    true
                })
            }
        });
        std::thread::sleep(Duration::from_millis(100));
        let waiting = !queued.exists();
        drop(held);
        writer.join().unwrap().unwrap();

        assert_eq!(std::fs::read(&free).unwrap(), b"frames");
        assert!(waiting);
        assert_eq!(std::fs::read(&queued).unwrap(), b"frames");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

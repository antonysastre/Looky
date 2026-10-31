use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

struct State {
    busy: bool,
    urgent: usize,
}

static STATE: Mutex<State> = Mutex::new(State {
    busy: false,
    urgent: 0,
});
static FREE: Condvar = Condvar::new();

pub struct Turn;

impl Drop for Turn {
    fn drop(&mut self) {
        state().busy = false;
        FREE.notify_all();
    }
}

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn take_turn(urgent: bool) -> Turn {
    let mut state = state();
    if urgent {
        state.urgent += 1;
    }
    while state.busy || (!urgent && state.urgent > 0) {
        state = FREE.wait(state).unwrap_or_else(PoisonError::into_inner);
    }
    if urgent {
        state.urgent -= 1;
    }
    state.busy = true;
    Turn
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

pub fn exclusive(path: &Path) -> Option<Turn> {
    is_external(path).then(|| take_turn(false))
}

pub fn urgent(path: &Path) -> Option<Turn> {
    is_external(path).then(|| take_turn(true))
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
}

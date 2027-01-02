use crate::sync::{lock, wait as wait_for};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::{Child, ExitStatus};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

pub const CANCELLED: &str = "Cancelled";

pub struct Running {
    state: Mutex<Queue>,
    freed: Condvar,
    encoders: usize,
}

#[derive(Default)]
struct Queue {
    slots: HashMap<u32, Slot>,
    waiting: VecDeque<u32>,
    encoding: usize,
}

#[derive(Default)]
struct Slot {
    cancelled: bool,
    children: Vec<Arc<Mutex<Child>>>,
    outputs: Vec<PathBuf>,
}

impl Default for Running {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
        Self {
            state: Mutex::default(),
            freed: Condvar::new(),
            encoders: (cores / 6).clamp(1, 4),
        }
    }
}

impl Running {
    pub(crate) fn start(&self, id: u32) {
        lock(&self.state).slots.entry(id).or_default();
    }

    pub(crate) fn finish(&self, id: u32) {
        lock(&self.state).slots.remove(&id);
    }

    pub(crate) fn cancel(&self, id: u32) {
        let children = {
            let mut state = lock(&self.state);
            let slot = state.slots.entry(id).or_default();
            slot.cancelled = true;
            slot.children.clone()
        };
        self.freed.notify_all();
        kill(&children);
    }

    pub fn shutdown(&self) {
        let (children, outputs) = {
            let mut state = lock(&self.state);
            let mut children = Vec::new();
            let mut outputs = Vec::new();
            for slot in state.slots.values_mut() {
                slot.cancelled = true;
                children.extend(slot.children.iter().cloned());
                outputs.extend(slot.outputs.iter().cloned());
            }
            (children, outputs)
        };
        self.freed.notify_all();
        kill(&children);
        for output in outputs {
            let _ = std::fs::remove_file(output);
        }
    }
}

fn kill(children: &[Arc<Mutex<Child>>]) {
    for child in children {
        let _ = lock(child).kill();
    }
}

pub(crate) struct Job<'a> {
    id: u32,
    running: &'a Running,
    queued: &'a (dyn Fn(bool) + Sync),
}

pub(crate) struct Encoding<'a>(&'a Running);

impl Drop for Encoding<'_> {
    fn drop(&mut self) {
        lock(&self.0.state).encoding -= 1;
        self.0.freed.notify_all();
    }
}

impl<'a> Job<'a> {
    pub(crate) fn is_cancelled(&self) -> bool {
        let state = lock(&self.running.state);
        state.slots.get(&self.id).is_none_or(|slot| slot.cancelled)
    }

    pub(crate) fn claim(&self, output: PathBuf) {
        if let Some(slot) = lock(&self.running.state).slots.get_mut(&self.id) {
            slot.outputs.push(output);
        }
    }

    pub(crate) fn attach(&self, child: Arc<Mutex<Child>>) -> bool {
        match lock(&self.running.state).slots.get_mut(&self.id) {
            Some(slot) if !slot.cancelled => {
                slot.children.push(child);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn encode(&self) -> Result<Encoding<'a>, String> {
        let running = self.running;
        let mut state = lock(&running.state);
        state.waiting.push_back(self.id);
        let mut waited = false;
        let turn = loop {
            if state.slots.get(&self.id).is_none_or(|slot| slot.cancelled) {
                break Err(CANCELLED.to_string());
            }
            if state.encoding < running.encoders && state.waiting.front() == Some(&self.id) {
                state.encoding += 1;
                break Ok(Encoding(running));
            }
            if !waited {
                waited = true;
                drop(state);
                (self.queued)(true);
                state = lock(&running.state);
                continue;
            }
            state = wait_for(&running.freed, state);
        };
        state.waiting.retain(|id| *id != self.id);
        drop(state);
        running.freed.notify_all();
        if waited {
            (self.queued)(false);
        }
        turn
    }
}

pub(crate) fn wait(job: Option<&Job>, child: Child) -> std::io::Result<ExitStatus> {
    let child = Arc::new(Mutex::new(child));
    if job.is_some_and(|job| !job.attach(child.clone())) {
        let _ = lock(&child).kill();
    }
    exit_of(&child)
}

pub(crate) fn exit_of(child: &Mutex<Child>) -> std::io::Result<ExitStatus> {
    loop {
        if let Some(status) = lock(child).try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[derive(Clone, Serialize)]
struct Progress {
    id: u32,
    progress: f64,
}

#[derive(Clone, Serialize)]
struct Queued {
    id: u32,
    queued: bool,
}

pub(crate) async fn run_job<T: Send + 'static>(
    app: AppHandle,
    running: &Arc<Running>,
    id: u32,
    work: impl FnOnce(&Job, &(dyn Fn(f64) + Sync)) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let running = running.clone();
    running.start(id);
    let result = tauri::async_runtime::spawn_blocking({
        let running = running.clone();
        move || {
            let job = Job {
                id,
                running: &running,
                queued: &|queued| {
                    let _ = app.emit("job-queued", Queued { id, queued });
                },
            };
            if job.is_cancelled() {
                return Err(CANCELLED.into());
            }
            work(&job, &|progress| {
                let _ = app.emit("job-progress", Progress { id, progress });
            })
        }
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    running.finish(id);
    result
}

#[tauri::command(async)]
pub fn cancel_job(running: State<'_, Arc<Running>>, id: u32) {
    running.cancel(id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn one_at_a_time() -> Arc<Running> {
        let running = Arc::new(Running {
            encoders: 1,
            ..Running::default()
        });
        for id in 1..=3 {
            running.start(id);
        }
        running
    }

    fn encode_later(
        running: &Arc<Running>,
        id: u32,
        done: &mpsc::Sender<(u32, bool)>,
    ) -> std::thread::JoinHandle<()> {
        let (running, done) = (running.clone(), done.clone());
        let handle = std::thread::spawn(move || {
            let job = Job {
                id,
                running: &running,
                queued: &|_| {},
            };
            let turn = job.encode();
            done.send((id, turn.is_ok())).unwrap();
        });
        std::thread::sleep(Duration::from_millis(50));
        handle
    }

    #[test]
    fn encodes_run_one_at_a_time_in_the_order_they_were_asked_for() {
        let running = one_at_a_time();
        let (done, order) = mpsc::channel();
        let states = Mutex::new(Vec::new());
        let first = Job {
            id: 1,
            running: &running,
            queued: &|queued| lock(&states).push(queued),
        };
        let turn = first.encode().unwrap();

        let waiting = [
            encode_later(&running, 2, &done),
            encode_later(&running, 3, &done),
        ];
        let started_early = order.try_recv().is_ok();
        drop(turn);
        for handle in waiting {
            handle.join().unwrap();
        }

        assert!(!started_early);
        assert_eq!(order.try_iter().collect::<Vec<_>>(), [(2, true), (3, true)]);
        assert!(lock(&states).is_empty());
    }

    #[test]
    fn the_queue_stays_usable_while_a_wait_is_announced() {
        let running = one_at_a_time();
        let first = Job {
            id: 1,
            running: &running,
            queued: &|_| {},
        };
        let turn = first.encode().unwrap();
        let (done, order) = mpsc::channel();
        let second = std::thread::spawn({
            let running = running.clone();
            move || {
                let job = Job {
                    id: 2,
                    running: &running,
                    queued: &|_| running.start(9),
                };
                done.send(job.encode().is_ok()).unwrap();
            }
        });
        std::thread::sleep(Duration::from_millis(50));
        drop(turn);

        assert_eq!(order.recv_timeout(Duration::from_secs(5)), Ok(true));
        second.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cancelling_stops_a_child_that_is_being_waited_for() {
        let running = one_at_a_time();
        let child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let waiter = std::thread::spawn({
            let running = running.clone();
            move || {
                let job = Job {
                    id: 1,
                    running: &running,
                    queued: &|_| {},
                };
                wait(Some(&job), child).unwrap()
            }
        });
        std::thread::sleep(Duration::from_millis(100));
        let asked = std::time::Instant::now();
        running.cancel(1);
        let status = waiter.join().unwrap();

        assert!(!status.success());
        assert!(asked.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_waiting_encode_can_be_cancelled_without_losing_the_order() {
        let running = one_at_a_time();
        let (done, order) = mpsc::channel();
        let first = Job {
            id: 1,
            running: &running,
            queued: &|_| {},
        };
        let turn = first.encode().unwrap();
        let second = encode_later(&running, 2, &done);
        let third = encode_later(&running, 3, &done);

        running.cancel(2);
        second.join().unwrap();
        let cancelled = order.try_recv();
        drop(turn);
        third.join().unwrap();

        assert_eq!(cancelled, Ok((2, false)));
        assert_eq!(order.try_recv(), Ok((3, true)));
    }
}

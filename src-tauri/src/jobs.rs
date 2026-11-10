use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, ExitStatus};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

pub const CANCELLED: &str = "Cancelled";

#[derive(Default)]
pub struct Running(Mutex<HashMap<u32, Slot>>);

#[derive(Default)]
struct Slot {
    cancelled: bool,
    children: Vec<Arc<Mutex<Child>>>,
    outputs: Vec<PathBuf>,
}

impl Running {
    pub(crate) fn start(&self, id: u32) {
        self.0.lock().unwrap().entry(id).or_default();
    }

    pub(crate) fn finish(&self, id: u32) {
        self.0.lock().unwrap().remove(&id);
    }

    pub(crate) fn cancel(&self, id: u32) {
        let mut slots = self.0.lock().unwrap();
        let slot = slots.entry(id).or_default();
        slot.cancelled = true;
        for child in &slot.children {
            let _ = child.lock().unwrap().kill();
        }
    }

    pub fn shutdown(&self) {
        let mut slots = self.0.lock().unwrap();
        for slot in slots.values_mut() {
            slot.cancelled = true;
            for child in &slot.children {
                let _ = child.lock().unwrap().kill();
            }
            for output in &slot.outputs {
                let _ = std::fs::remove_file(output);
            }
        }
    }
}

pub(crate) struct Job<'a> {
    pub(crate) id: u32,
    pub(crate) running: &'a Running,
}

impl Job<'_> {
    pub(crate) fn is_cancelled(&self) -> bool {
        self.running
            .0
            .lock()
            .unwrap()
            .get(&self.id)
            .is_none_or(|slot| slot.cancelled)
    }

    pub(crate) fn cancel(&self) {
        self.running.cancel(self.id);
    }

    pub(crate) fn claim(&self, output: PathBuf) {
        if let Some(slot) = self.running.0.lock().unwrap().get_mut(&self.id) {
            slot.outputs.push(output);
        }
    }

    pub(crate) fn attach(&self, child: Arc<Mutex<Child>>) -> bool {
        match self.running.0.lock().unwrap().get_mut(&self.id) {
            Some(slot) if !slot.cancelled => {
                slot.children.push(child);
                true
            }
            _ => false,
        }
    }
}

pub(crate) fn wait(job: Option<&Job>, child: Child) -> std::io::Result<ExitStatus> {
    let child = Arc::new(Mutex::new(child));
    if job.is_some_and(|job| !job.attach(child.clone())) {
        let _ = child.lock().unwrap().kill();
    }
    loop {
        if let Some(status) = child.lock().unwrap().try_wait()? {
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

#[tauri::command]
pub fn cancel_job(running: State<'_, Arc<Running>>, id: u32) {
    running.cancel(id);
}

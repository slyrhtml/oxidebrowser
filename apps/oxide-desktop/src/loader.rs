//! Page loads on a fixed set of worker threads, so the interface never waits
//! on the network.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    thread,
};

use oxide_engine::{Engine, Page, Request};

use crate::tabs::TabId;

const WORKERS: usize = 4;
/// Loads waiting for a worker.
const QUEUE: usize = 128;

/// Called from a worker when a result is ready.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

struct Job {
    tab: TabId,
    generation: u64,
    request: Request,
}

pub struct Loaded {
    pub tab: TabId,
    pub generation: u64,
    pub result: Result<Box<Page>, String>,
}

/// The newest generation asked for by each tab.
type Latest = Arc<Mutex<HashMap<TabId, u64>>>;

pub struct Loader {
    jobs: mpsc::SyncSender<Job>,
    results: mpsc::Receiver<Loaded>,
    latest: Latest,
}

impl Loader {
    pub fn new(wake: Waker) -> Self {
        let (jobs, queue) = mpsc::sync_channel::<Job>(QUEUE);
        let (done, results) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));
        let latest = Latest::default();
        let engine = Arc::new(Engine::new());
        for index in 0..WORKERS {
            let (queue, done, latest, engine, wake) = (
                queue.clone(),
                done.clone(),
                latest.clone(),
                engine.clone(),
                wake.clone(),
            );
            let worker = move || {
                loop {
                    // The lock is released as soon as a job is taken.
                    let job = match queue.lock() {
                        Ok(queue) => queue.recv(),
                        Err(_) => break,
                    };
                    let Ok(job) = job else {
                        break;
                    };
                    let current = latest.lock().ok().and_then(|l| l.get(&job.tab).copied());
                    // The tab has moved on or closed: do not fetch.
                    if current != Some(job.generation) {
                        continue;
                    }
                    // A panic in page handling must not kill the worker.
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        engine.load(&job.request)
                    }));
                    let result = match result {
                        Ok(Ok(page)) => Ok(Box::new(page)),
                        Ok(Err(error)) => Err(error.to_string()),
                        Err(_) => Err("Oxide failed while reading this page".to_owned()),
                    };
                    let sent = done.send(Loaded {
                        tab: job.tab,
                        generation: job.generation,
                        result,
                    });
                    if sent.is_err() {
                        break;
                    }
                    wake();
                }
            };
            if let Err(error) = thread::Builder::new()
                .name(format!("load-{index}"))
                .spawn(worker)
            {
                tracing::error!("cannot start a loader thread: {error}");
            }
        }
        Self {
            jobs,
            results,
            latest,
        }
    }

    /// Queues a load, replacing any earlier one for the tab.
    pub fn load(&self, tab: TabId, generation: u64, request: Request) -> Result<(), String> {
        if let Ok(mut latest) = self.latest.lock() {
            latest.insert(tab, generation);
        }
        self.jobs
            .try_send(Job {
                tab,
                generation,
                request,
            })
            .map_err(|_| "too many pages are loading".to_owned())
    }

    pub fn cancel(&self, tab: TabId) {
        if let Ok(mut latest) = self.latest.lock() {
            latest.remove(&tab);
        }
    }

    pub fn poll(&self) -> Option<Loaded> {
        self.results.try_recv().ok()
    }
}

//! Layout on its own thread, so a large page never freezes the window.

use std::{collections::HashMap, panic, sync::mpsc, thread};

use oxide_engine::{MediaContext, Rendered, Snapshot};
use oxide_gpu::TextEngine;

use crate::{loader::Waker, tabs::TabId};

/// Layout recurses with the depth of the document, so it gets more stack than a
/// thread has by default.
const STACK: usize = 16 * 1024 * 1024;

pub struct Job {
    pub tab: TabId,
    pub generation: u64,
    pub revision: u64,
    pub media: MediaContext,
    pub page: Snapshot,
}

pub struct Done {
    pub tab: TabId,
    pub generation: u64,
    pub revision: u64,
    pub media: MediaContext,
    /// `None` if layout failed.
    pub rendered: Option<Rendered>,
}

pub struct Layouter {
    jobs: mpsc::Sender<Job>,
    results: mpsc::Receiver<Done>,
}

impl Layouter {
    pub fn new(wake: Waker) -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        let (done, results) = mpsc::channel();
        let worker = move || {
            // Scanning fonts takes a while, so wait for a page to need them.
            let mut fonts = None;
            while let Ok(first) = queue.recv() {
                // Only the newest request of each tab is worth doing.
                let mut waiting = HashMap::from([(first.tab, first)]);
                while let Ok(job) = queue.try_recv() {
                    waiting.insert(job.tab, job);
                }
                for job in waiting.into_values() {
                    let started = std::time::Instant::now();
                    let measurer = fonts.get_or_insert_with(TextEngine::new);
                    let rendered = panic::catch_unwind(panic::AssertUnwindSafe(|| {
                        job.page.render(&job.media, measurer)
                    }))
                    .ok();
                    tracing::debug!(ms = started.elapsed().as_millis(), "layout");
                    if rendered.is_none() {
                        // Its caches may have been left half written.
                        fonts = None;
                    }
                    let sent = done.send(Done {
                        tab: job.tab,
                        generation: job.generation,
                        revision: job.revision,
                        media: job.media,
                        rendered,
                    });
                    wake();
                    if sent.is_err() {
                        return;
                    }
                }
            }
        };
        if let Err(error) = thread::Builder::new()
            .name("layout".to_owned())
            .stack_size(STACK)
            .spawn(worker)
        {
            tracing::error!("cannot start the layout thread: {error}");
        }
        Self { jobs, results }
    }

    /// Returns whether the job was taken.
    pub fn send(&self, job: Job) -> bool {
        self.jobs.send(job).is_ok()
    }

    pub fn poll(&self) -> Option<Done> {
        self.results.try_recv().ok()
    }
}

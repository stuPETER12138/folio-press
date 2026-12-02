use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use cpui::Waker;

use crate::images::ImageCache;
use crate::markdown::{BuildRequest, Meta, OutlineEntry, RenderedDoc, Stats, render_markdown};
use crate::settings::Settings;
use crate::typst_engine::{CompiledDoc, TypstRenderer};

pub struct CompileJob {
    pub revision: u64,
    pub markdown: String,
    pub base_dir: PathBuf,
    pub file_stem: Option<String>,
    pub settings: Settings,
    pub pixels_per_pt: f32,
    pub waker: Waker,
}

pub enum WorkerEvent {
    Done(Box<RenderOutput>),
    Failed {
        revision: u64,
        error: String,
        warnings: Vec<String>,
        compile_ms: u128,
    },
}

pub struct RenderOutput {
    pub revision: u64,
    pub meta: Meta,
    pub outline: Vec<OutlineEntry>,
    pub stats: Stats,
    pub warnings: Vec<String>,
    pub compiled: CompiledDoc,
}

pub fn start_worker() -> (Sender<CompileJob>, Receiver<WorkerEvent>) {
    let (job_tx, job_rx) = std::sync::mpsc::channel::<CompileJob>();
    let (event_tx, event_rx) = std::sync::mpsc::channel::<WorkerEvent>();
    std::thread::Builder::new()
        .name("folio-typesetter".into())
        .spawn(move || {
            let start = std::time::Instant::now();
            let renderer = match TypstRenderer::new() {
                Ok(renderer) => renderer,
                Err(err) => {
                    let _ = event_tx.send(WorkerEvent::Failed {
                        revision: 0,
                        error: format!("排版引擎启动失败：{err}"),
                        warnings: Vec::new(),
                        compile_ms: start.elapsed().as_millis(),
                    });
                    return;
                }
            };
            let cache = ImageCache::new();
            while let Ok(job) = job_rx.recv() {
                let build_start = std::time::Instant::now();
                let doc: RenderedDoc = render_markdown(BuildRequest {
                    markdown: &job.markdown,
                    base_dir: job.base_dir.clone(),
                    file_stem: job.file_stem.clone(),
                    settings: &job.settings,
                    images: &cache,
                });
                let build_ms = build_start.elapsed().as_millis();
                if build_ms > 250 {
                    eprintln!("markdown build: {build_ms} ms");
                }
                let result = renderer.compile(&doc, job.pixels_per_pt);
                job.waker.wake();
                match result {
                    Ok(compiled) => {
                        let _ = event_tx.send(WorkerEvent::Done(Box::new(RenderOutput {
                            revision: job.revision,
                            meta: doc.meta,
                            outline: doc.outline,
                            stats: doc.stats,
                            warnings: doc.warnings,
                            compiled,
                        })));
                    }
                    Err(error) => {
                        let _ = event_tx.send(WorkerEvent::Failed {
                            revision: job.revision,
                            error,
                            warnings: doc.warnings,
                            compile_ms: build_ms,
                        });
                    }
                }
            }
        })
        .expect("spawn typesetter thread");
    (job_tx, event_rx)
}

pub fn schedule_with_debounce(
    job: CompileJob,
    delay: Duration,
    current_revision: std::sync::Arc<std::sync::atomic::AtomicU64>,
    tx: Sender<CompileJob>,
) {
    std::thread::Builder::new()
        .name("folio-debounce".into())
        .spawn(move || {
            std::thread::sleep(delay);
            if current_revision.load(std::sync::atomic::Ordering::Relaxed) == job.revision {
                let waker = job.waker.clone();
                if tx.send(job).is_ok() {
                    waker.wake();
                }
            }
        })
        .ok();
}

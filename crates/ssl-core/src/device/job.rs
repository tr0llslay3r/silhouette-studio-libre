//! Running a cut job on a background thread, with progress and cancel.
//!
//! The job goes out a chunk at a time; after each, the thread waits until
//! the cutter is idle again (as inkscape-silhouette does), so the cutter
//! never has more than one chunk queued. Cancelling stops between chunks:
//! the cutter finishes the one it has, then lifts the tool and goes home.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::commands::{CutJob, INITIALIZE, VERSION};
use super::usb::{DeviceError, Link, Status};

const STATUS_INTERVAL: Duration = Duration::from_millis(50);
/// Without any answer to status queries for this long, give up.
const SILENCE_LIMIT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq)]
pub enum JobPhase {
    Starting,
    Cutting,
    /// Cancelled: the cutter finishes what it has, then goes home.
    Stopping,
    /// Lifting the tool and returning to the origin.
    Finishing,
    Done,
    Cancelled,
    /// The mat/media was unloaded during the job.
    Unloaded,
    Failed(String),
}

impl JobPhase {
    pub fn is_over(&self) -> bool {
        matches!(
            self,
            JobPhase::Done | JobPhase::Cancelled | JobPhase::Unloaded | JobPhase::Failed(_)
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct JobProgress {
    pub phase: JobPhase,
    /// Tool-down distance done (mm).
    pub done_mm: f64,
    pub total_mm: f64,
    pub started: Instant,
}

impl JobProgress {
    pub fn fraction(&self) -> f32 {
        if self.phase == JobPhase::Done {
            return 1.0;
        }
        if self.total_mm <= 0.0 {
            return 0.0;
        }
        (self.done_mm / self.total_mm).clamp(0.0, 1.0) as f32
    }
}

pub struct JobHandle {
    progress: Arc<Mutex<JobProgress>>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl JobHandle {
    /// Start sending `job` over `link`; `on_change` is called whenever the
    /// progress changes (e.g. to repaint the UI).
    pub fn start<L: Link + 'static>(
        link: L,
        job: CutJob,
        on_change: impl Fn() + Send + 'static,
    ) -> JobHandle {
        let progress = Arc::new(Mutex::new(JobProgress {
            phase: JobPhase::Starting,
            done_mm: 0.0,
            total_mm: job.total_mm,
            started: Instant::now(),
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let thread = {
            let progress = progress.clone();
            let cancel = cancel.clone();
            std::thread::Builder::new()
                .name("cut-job".into())
                .spawn(move || {
                    let mut runner = Runner {
                        link,
                        progress,
                        cancel,
                        on_change: Box::new(on_change),
                    };
                    let phase = match runner.run(&job) {
                        Ok(phase) => phase,
                        Err(Stop::Unloaded) => JobPhase::Unloaded,
                        Err(Stop::Device(e)) => JobPhase::Failed(e.to_string()),
                    };
                    runner.set_phase(phase);
                })
                .expect("starting the cut job thread")
        };
        JobHandle {
            progress,
            cancel,
            thread: Some(thread),
        }
    }

    pub fn progress(&self) -> JobProgress {
        self.progress.lock().unwrap().clone()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Wait for the thread (after the job is over, this is immediate).
    pub fn join(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

enum Stop {
    Unloaded,
    Device(DeviceError),
}

impl From<DeviceError> for Stop {
    fn from(e: DeviceError) -> Self {
        Stop::Device(e)
    }
}

struct Runner<L: Link> {
    link: L,
    progress: Arc<Mutex<JobProgress>>,
    cancel: Arc<AtomicBool>,
    on_change: Box<dyn Fn() + Send>,
}

impl<L: Link> Runner<L> {
    fn set_phase(&self, phase: JobPhase) {
        self.progress.lock().unwrap().phase = phase;
        (self.on_change)();
    }

    fn set_done(&self, done_mm: f64) {
        self.progress.lock().unwrap().done_mm = done_mm;
        (self.on_change)();
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Poll until the cutter is idle.
    fn wait_until_ready(&mut self) -> Result<(), Stop> {
        let mut last_answer = Instant::now();
        loop {
            match self.link.status() {
                Ok(Status::Ready) => return Ok(()),
                Ok(Status::Unloaded) => return Err(Stop::Unloaded),
                Ok(_) => last_answer = Instant::now(),
                Err(DeviceError::Timeout) => {
                    if last_answer.elapsed() > SILENCE_LIMIT {
                        return Err(Stop::Device(DeviceError::Timeout));
                    }
                }
                Err(e) => return Err(e.into()),
            }
            std::thread::sleep(STATUS_INTERVAL);
        }
    }

    fn run(&mut self, job: &CutJob) -> Result<JobPhase, Stop> {
        match self.link.status()? {
            Status::Unloaded => return Err(Stop::Unloaded),
            Status::Ready => {}
            _ => self.wait_until_ready()?,
        }
        self.link.send(INITIALIZE)?;
        // Silhouette Studio asks for the version first; the answer is
        // only read to keep the input clean.
        let _ = self.link.query(VERSION);
        self.link.send(&job.setup)?;
        self.set_phase(JobPhase::Cutting);
        for chunk in &job.chunks {
            if self.cancelled() {
                break;
            }
            self.link.send(&chunk.bytes)?;
            self.wait_until_ready()?;
            self.set_done(chunk.done_mm);
        }
        let cancelled = self.cancelled();
        self.set_phase(if cancelled {
            JobPhase::Stopping
        } else {
            JobPhase::Finishing
        });
        self.wait_until_ready()?;
        self.link.send(&job.trailer)?;
        self.wait_until_ready()?;
        Ok(if cancelled {
            JobPhase::Cancelled
        } else {
            JobPhase::Done
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::commands::{Chunk, STATUS};
    use std::sync::mpsc;

    type OnSend = Box<dyn Fn(&[u8]) + Send>;

    /// Answers like a Cameo; records what it was sent.
    struct FakeCutter {
        sent: Arc<Mutex<Vec<Vec<u8>>>>,
        answer: Option<String>,
        status: Arc<Mutex<&'static str>>,
        /// Called with each chunk-sized write (to cancel mid-job).
        on_send: OnSend,
    }

    impl Link for FakeCutter {
        fn send(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
            if bytes == STATUS {
                self.answer = Some(self.status.lock().unwrap().to_string());
            } else if bytes == VERSION {
                self.answer = Some("CAMEO 4 V5.05    ".into());
            } else {
                self.sent.lock().unwrap().push(bytes.to_vec());
                (self.on_send)(bytes);
            }
            Ok(())
        }

        fn receive(&mut self, _timeout: Duration) -> Result<String, DeviceError> {
            self.answer.take().ok_or(DeviceError::Timeout)
        }

        fn discard_input(&mut self) {
            self.answer = None;
        }
    }

    fn job() -> CutJob {
        CutJob {
            setup: b"SETUP\x03".to_vec(),
            chunks: (1..=3)
                .map(|i| Chunk {
                    bytes: format!("C{i}\x03").into_bytes(),
                    done_mm: i as f64 * 10.0,
                })
                .collect(),
            trailer: b"HOME\x03".to_vec(),
            total_mm: 30.0,
            clipped_strokes: 0,
        }
    }

    fn run(
        status: &'static str,
        cancel_after: Option<&'static [u8]>,
    ) -> (JobProgress, Vec<Vec<u8>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
        let (ack_tx, ack_rx) = mpsc::channel::<()>();
        let cancel_tx = Mutex::new(cancel_tx);
        let ack_rx = Mutex::new(ack_rx);
        let fake = FakeCutter {
            sent: sent.clone(),
            answer: None,
            status: Arc::new(Mutex::new(status)),
            on_send: Box::new(move |bytes| {
                if Some(bytes) == cancel_after {
                    cancel_tx.lock().unwrap().send(()).unwrap();
                    // Hold the job until the cancel is in.
                    ack_rx.lock().unwrap().recv().unwrap();
                }
            }),
        };
        let handle = JobHandle::start(fake, job(), || {});
        if cancel_after.is_some() {
            cancel_rx.recv().unwrap();
            handle.cancel();
            ack_tx.send(()).unwrap();
        }
        while !handle.progress().phase.is_over() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let progress = handle.progress();
        handle.join();
        let sent = sent.lock().unwrap().clone();
        (progress, sent)
    }

    #[test]
    fn sends_everything_in_order() {
        let (progress, sent) = run("0", None);
        assert_eq!(progress.phase, JobPhase::Done);
        assert_eq!(progress.done_mm, 30.0);
        assert_eq!(progress.fraction(), 1.0);
        let expected: Vec<&[u8]> = vec![
            INITIALIZE,
            b"SETUP\x03",
            b"C1\x03",
            b"C2\x03",
            b"C3\x03",
            b"HOME\x03",
        ];
        assert_eq!(sent, expected);
    }

    #[test]
    fn cancel_stops_between_chunks_and_still_goes_home() {
        let (progress, sent) = run("0", Some(b"C1\x03"));
        assert_eq!(progress.phase, JobPhase::Cancelled);
        assert_eq!(sent.last().unwrap(), b"HOME\x03");
        assert!(!sent.contains(&b"C2\x03".to_vec()));
        assert_eq!(progress.done_mm, 10.0);
    }

    #[test]
    fn nothing_is_sent_without_media() {
        let (progress, sent) = run("2", None);
        assert_eq!(progress.phase, JobPhase::Unloaded);
        assert!(sent.is_empty());
    }
}

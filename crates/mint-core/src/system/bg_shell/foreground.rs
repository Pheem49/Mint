//! Commands a turn is still waiting for, shown beside the background jobs.
//!
//! Mint's own `run_shell` and every provider CLI (Claude, Codex, Antigravity,
//! OpenCode) report here, so one list holds everything that is running. A
//! command only appears once it has run for [`SHOW_AFTER_MS`].

use super::*;

/// Quicker commands never reach the list; they are already in the chat.
pub(super) const SHOW_AFTER_MS: i64 = 5_000;

pub(crate) type StopForeground = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

/// One command in progress. Dropping it unfinished (turn stopped, CLI gone)
/// marks it stopped.
pub(crate) struct ForegroundJob(Option<Arc<JobRecord>>);

impl ForegroundJob {
    pub(crate) fn start(
        context: JobContext,
        command: &str,
        source: Option<&str>,
        stop: StopForeground,
    ) -> Self {
        Self::start_earlier(context, command, source, stop, Duration::ZERO)
    }

    /// For a command that is only reported some time after it began.
    pub(crate) fn start_earlier(
        context: JobContext,
        command: &str,
        source: Option<&str>,
        stop: StopForeground,
        ago: Duration,
    ) -> Self {
        let job = Arc::new(JobRecord {
            id: next_job_id(),
            command: command.to_owned(),
            source: source.map(str::to_owned),
            cwd: context.workspace.clone(),
            pid: None,
            status: Mutex::new(JobStatus::Running),
            stdout: Arc::new(Mutex::new(CappedBuf::new())),
            stderr: Arc::new(Mutex::new(CappedBuf::new())),
            started_at: Instant::now(),
            started_ms: chrono::Utc::now().timestamp_millis() - ago.as_millis() as i64,
            ended_ms: Mutex::new(None),
            context,
            server_url: Mutex::new(None),
            stop_complete: std::sync::atomic::AtomicBool::new(true),
            stop_error: Mutex::new(None),
            managed_stop: None,
            foreground_stop: Some(stop),
            owner_stdin: Mutex::new(None),
        });
        register(Arc::clone(&job));
        Self(Some(job))
    }

    /// The context that lets this command keep its row, output and start time
    /// if it outlives the foreground limit.
    pub(crate) fn promotable_context(&self) -> JobContext {
        let job = self.0.as_ref().expect("job is live");
        JobContext {
            foreground: Some(job.id.clone()),
            ..job.context.clone()
        }
    }

    /// The command now runs as a background job under the same id.
    pub(crate) fn promoted(mut self) {
        self.0 = None;
    }

    pub(crate) fn finish(mut self, output: &str, status: JobStatus) {
        if let Some(job) = self.0.take() {
            job.stdout.lock().unwrap().push(output);
            close(&job, status);
        }
    }
}

impl Drop for ForegroundJob {
    fn drop(&mut self) {
        if let Some(job) = self.0.take() {
            close(&job, JobStatus::Killed);
        }
    }
}

fn close(job: &Arc<JobRecord>, status: JobStatus) {
    {
        let mut current = job.status.lock().unwrap();
        *current = if matches!(*current, JobStatus::Stopping) {
            JobStatus::Killed
        } else {
            status
        };
        *job.ended_ms.lock().unwrap() = Some(chrono::Utc::now().timestamp_millis());
    }
    if is_listed(job) {
        // Applies the cap on finished jobs.
        register(Arc::clone(job));
    } else {
        BG_SHELL_JOBS.lock().unwrap().remove(&job.id);
    }
}

pub(super) fn is_listed(job: &JobRecord) -> bool {
    job.foreground_stop.is_none()
        || job
            .ended_ms
            .lock()
            .unwrap()
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis())
            - job.started_ms
            >= SHOW_AFTER_MS
}

/// The row the current command already has, when it started in the foreground.
pub(super) fn current() -> Option<Arc<JobRecord>> {
    let id = JOB_CONTEXT.with(|c| c.borrow().foreground.clone())?;
    BG_SHELL_JOBS.lock().unwrap().get(&id).cloned()
}

/// Output buffers for a foreground command: its row's, so output shows live.
pub(crate) fn output_buffers() -> (Arc<Mutex<CappedBuf>>, Arc<Mutex<CappedBuf>>) {
    current().map_or_else(
        || {
            (
                Arc::new(Mutex::new(CappedBuf::new())),
                Arc::new(Mutex::new(CappedBuf::new())),
            )
        },
        |job| (Arc::clone(&job.stdout), Arc::clone(&job.stderr)),
    )
}

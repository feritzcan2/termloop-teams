//! A container program that only answers, for tests.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{ContainerAnswer, RunContainer};

type Answer = dyn Fn(&[String]) -> Option<ContainerAnswer> + Send + Sync;

/// Answers like a container program and keeps every argument vector.
pub struct FakeCli {
    pub calls: Mutex<Vec<Vec<String>>>,
    pub(crate) timeouts: Mutex<Vec<Duration>>,
    answer: Box<Answer>,
}

impl FakeCli {
    pub fn new(
        answer: impl Fn(&[String]) -> Option<ContainerAnswer> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::default(),
            timeouts: Mutex::default(),
            answer: Box::new(answer),
        })
    }

    /// The calls whose first argument is `verb`.
    pub fn calls_of(&self, verb: &str) -> Vec<Vec<String>> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call[0] == verb)
            .cloned()
            .collect()
    }
}

impl FakeCli {
    pub(super) fn call(
        &self,
        arguments: &[String],
        timeout: Duration,
        _output_max_bytes: usize,
    ) -> Option<ContainerAnswer> {
        self.calls.lock().unwrap().push(arguments.to_vec());
        self.timeouts.lock().unwrap().push(timeout);
        (self.answer)(arguments)
    }
}

pub fn exited(code: i32, stdout: &str) -> Option<ContainerAnswer> {
    Some(ContainerAnswer {
        code: Some(code),
        stdout: stdout.into(),
        ..Default::default()
    })
}

impl RunContainer {
    /// Ends the run as its watchdog would.
    pub fn go_over_disk_budget(&self) {
        let mut state = super::lock(&self.state);
        state.closed = true;
        state.over_disk_budget = true;
    }
}

use super::{
    Bounds, ContainerRuntime, PreparedRun, RunCommandRefusal, RunContainerFailure,
    RunContainerRequest,
};
impl ContainerRuntime {
    pub fn start(
        self: &Arc<Self>,
        req: &RunContainerRequest,
    ) -> Result<PreparedRun, RunContainerFailure> {
        let call = |action: &str| {
            self.cli
                .as_ref()
                .ok_or(RunContainerFailure::RuntimeUnavailable)?
                .call(
                    &[action.into(), req.run_id.clone()],
                    Duration::from_secs(1),
                    1024,
                )
                .ok_or(RunContainerFailure::RuntimeUnavailable)
        };
        if !call("image")?.success() {
            return Err(RunContainerFailure::ImageMissing);
        }
        if !call("run")?.success() {
            return Err(RunContainerFailure::CreateFailed);
        }
        let total = Duration::from_secs(req.environment.total_seconds.into());
        let container = Arc::new(RunContainer {
            managed: None,
            runtime: self.clone(),
            run_id: req.run_id.clone(),
            name: req.run_id.clone(),
            environment: req.environment.clone(),
            commands_max: super::RUN_COMMANDS_MAX,
            ends_at_epoch_ms: termloop_platform::current_epoch_ms() + total.as_millis() as u64,
            ends_at: std::time::Instant::now() + total,
            state: Mutex::default(),
        });
        self.measures.begin(&req.run_id);
        let setup = container.set_up();
        Ok(PreparedRun {
            container,
            setup,
            platform: Default::default(),
        })
    }
}
impl RunContainer {
    pub(super) fn simulated_command(
        &self,
        command: &str,
        bounds: Bounds,
    ) -> Result<(Option<i32>, String, u64), RunCommandRefusal> {
        let now = std::time::Instant::now();
        let answer = self
            .runtime
            .cli
            .as_ref()
            .unwrap()
            .call(
                &["exec".into(), self.name.clone(), command.into()],
                bounds.timeout,
                bounds.output_max_bytes,
            )
            .ok_or(RunCommandRefusal::ContainerGone)?;
        let (out, left) =
            super::bounded_output(&answer.stdout, &answer.stdout_tail, bounds.output_max_bytes);
        self.note_command(
            (command, command),
            (termloop_platform::current_epoch_ms(), now),
            answer.code,
            &out,
            super::CommandMemory {
                waited: Duration::ZERO,
                expected_mb: self.environment.memory_mb,
                was_killed: false,
                peak_mb: None,
            },
        );
        Ok((answer.code, out, left))
    }
    pub(super) fn simulated_remove(&self) -> bool {
        self.runtime
            .cli
            .as_ref()
            .unwrap()
            .call(
                &["rm".into(), self.name.clone()],
                Duration::from_secs(1),
                1024,
            )
            .is_some_and(|a| a.success())
    }
}

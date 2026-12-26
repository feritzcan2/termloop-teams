//! Teams runs project commands inside dedicated Ubuntu VMs. The host owns
//! credentials and the Git checkout. The VM receives an isolated copy.
//! Legacy engine records remain readable for existing installations.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use termloop_domain::{ProjectRunEnvironment, RunNetwork, bounded_excerpt};
use termloop_platform::{Cancellation, CommandRequest, CommandTermination};
pub mod changed_files;
pub mod images;
pub mod journals;
mod managed;
pub use managed::control::{RunnerBuild, RunnerRequest};
pub mod measures;
pub mod memory_gate;
mod platform;
pub mod private_addresses;
pub mod registry_relay;
pub mod run_output;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use journals::{EndedCommand, RunJournals};
use measures::{COMMAND_TEXT_MAX_BYTES, CommandMemory, Measures};
use run_output::{bounded_output, split};
pub const RUN_WAITS_MAX: Duration = Duration::from_secs(60 * 60);
const INSPECT_TIMEOUT: Duration = Duration::from_secs(10);
const COPY_TIMEOUT: Duration = Duration::from_secs(180);
#[derive(Clone, Copy)]
struct Bounds {
    timeout: Duration,
    output_max_bytes: usize,
}
pub mod own_docker {
    /// Whether a run gets one.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub enum OwnDocker {
        #[default]
        Off,
        /// The Project's are on, but this run is about a change from outside.
        ForMembersOnly,
        Started,
    }
}
use own_docker::OwnDocker;
pub mod killed {
    const AT_LIMIT_PERCENT: u64 = 95;
    /// Whether this much is as good as the limit.
    pub fn is_near(used_mb: u32, limit_mb: u32) -> bool {
        u64::from(used_mb) * 100 >= u64::from(limit_mb) * AT_LIMIT_PERCENT
    }
}
/// What a command's output may add to the agent's context.
pub const RUN_OUTPUT_MAX_BYTES: usize = 32 * 1_024;
/// The output of all setup commands together, which is part of the prompt.
pub const RUN_SETUP_OUTPUT_MAX_BYTES: usize = 8 * 1_024;
pub const RUN_COMMAND_MAX_BYTES: usize = 8 * 1_024;
/// Commands one run may ask for. Setup commands do not count.
pub const RUN_COMMANDS_MAX: u32 = 60;
pub const RUN_REPORT_RESERVE: Duration = Duration::from_secs(60);
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ContainerProgram {
    #[default]
    Docker,
    Podman,
}

impl ContainerProgram {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "docker" => Some(Self::Docker),
            "podman" => Some(Self::Podman),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerRuntimeState {
    Available,
    ProgramMissing,
    EngineNotAnswering,
}

impl ContainerRuntimeState {
    pub fn code(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::ProgramMissing => "programMissing",
            Self::EngineNotAnswering => "engineNotAnswering",
        }
    }
}

/// Why a run got no container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunContainerFailure {
    RuntimeUnavailable,
    ImageMissing,
    CreateFailed,
    CopyFailed,
    /// The copy of the commit or the setup was over the disk budget.
    DiskLimit,
    /// The engine no longer has the Project's cache volume.
    CacheMissing,
    /// The engine cannot isolate a run that has an allow-list.
    NetworkUnavailable,
    ProxyImageMissing,
    ProxyFailed,
}

impl RunContainerFailure {
    /// The typed wait reason of the step.
    pub fn reason(self) -> &'static str {
        match self {
            Self::RuntimeUnavailable => CONTAINER_RUNTIME_UNAVAILABLE,
            Self::ImageMissing => RUN_IMAGE_MISSING,
            Self::CreateFailed | Self::CopyFailed => RUN_CONTAINER_FAILED,
            Self::DiskLimit => RUN_DISK_LIMIT,
            Self::CacheMissing => RUN_CACHE_MISSING,
            Self::NetworkUnavailable => RUN_NETWORK_UNAVAILABLE,
            Self::ProxyImageMissing => RUN_PROXY_IMAGE_MISSING,
            Self::ProxyFailed => RUN_PROXY_FAILED,
        }
    }
}

pub const CONTAINER_RUNTIME_UNAVAILABLE: &str = "containerRuntimeUnavailable";
pub const RUN_IMAGE_MISSING: &str = "runImageMissing";
pub const RUN_CONTAINER_FAILED: &str = "runContainerFailed";
/// The run used more disk than its Project allows, or could not be measured.
pub const RUN_DISK_LIMIT: &str = "runDiskLimit";
/// The Project's cache is gone from the engine; warming it again makes one.
pub const RUN_CACHE_MISSING: &str = "runCacheMissing";
/// The engine cannot keep a run off every network but its proxy's.
pub const RUN_NETWORK_UNAVAILABLE: &str = "runNetworkUnavailable";
pub const RUN_PROXY_IMAGE_MISSING: &str = "runProxyImageMissing";
pub const RUN_PROXY_FAILED: &str = "runProxyFailed";

/// Output from a command in the runner workspace.
#[derive(Debug, Clone, Default)]
pub struct ContainerAnswer {
    /// `None` when it did not end by itself in time.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stdout_tail: termloop_platform::CommandOutputTail,
    pub stderr: Vec<u8>,
}

impl ContainerAnswer {
    fn success(&self) -> bool {
        self.code == Some(0)
    }
}

pub struct ContainerRuntime {
    state_directory: PathBuf,
    managed: Vec<Arc<managed::Machine>>,
    runners: managed::control::Registry,
    program: ContainerProgram,
    #[cfg(any(test, feature = "test-support"))]
    cli: Option<Arc<test_support::FakeCli>>,
    warn: Arc<dyn Fn(&str) + Send + Sync>,
    measures: Measures,
    pub journals: RunJournals,
    gate: memory_gate::MemoryGate,
}
impl ContainerRuntime {
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_cli(
        program: ContainerProgram,
        state: &Path,
        cli: Arc<test_support::FakeCli>,
    ) -> Self {
        let mut runtime = Self::new(program, state);
        runtime.cli = Some(cli);
        runtime
    }
    pub fn new(program: ContainerProgram, state: &Path) -> Self {
        Self {
            state_directory: state.to_owned(),
            managed: vec![],
            runners: Default::default(),
            program,
            #[cfg(any(test, feature = "test-support"))]
            cli: None,
            warn: Arc::new(|_| ()),
            measures: Default::default(),
            journals: Default::default(),
            gate: Default::default(),
        }
    }
    #[must_use]
    pub fn with_warnings(mut self, warn: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.warn = Arc::new(warn);
        self
    }

    /// Says so when a run goes on without the small repository of its copy.
    pub fn noting_no_git(&self, git: Option<PathBuf>) -> Option<PathBuf> {
        if git.is_none() {
            (self.warn)("a run's copy of the repository has no Git data");
        }
        git
    }

    pub fn program(&self) -> ContainerProgram {
        self.program
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunContainerRequest {
    pub run_id: String,
    pub environment: ProjectRunEnvironment,
    /// The pooled checkout, mounted read-only.
    pub source: PathBuf,
    /// What `.git` of its copy is made from, when it gets one.
    pub git: Option<PathBuf>,
    /// Whether it gets a Docker of its own.
    pub docker: OwnDocker,
}
/// A container ready for its evaluator, with how its setup went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedRun {
    pub container: Arc<RunContainer>,
    pub setup: Vec<termloop_invocation::PlaybookEvaluatorSetupCommand>,
    pub platform: termloop_invocation::RunPlatform,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCommandOutput {
    /// `None` when it was stopped at its time limit.
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub output: String,
    pub output_bytes_left_out: u64,
    pub commands_left: u32,
    pub seconds_left: u64,
}

/// Who a command runs as in the container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandUser {
    /// The run's user, who owns its files and no program.
    Own,
    /// The same one, without the variables that name a proxy.
    OwnWithoutProxy,
    /// Root of the container, with what installing programs takes.
    Root,
}

/// Why a command did not run. Fixed text the agent reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RunCommandRefusal {
    #[error("Commands require Run Commands permission and an available project runner.")]
    NotAvailable,
    #[error("Root commands require a trusted project VM. Nothing ran, and it does not count.")]
    NoRoot,
    #[error("Another command of this run is still running. Run one command at a time.")]
    Busy,
    #[error(
        "The runner has no memory left for this command: commands of other runs use it. Nothing ran, and it does not count. Try it again, or do something lighter first."
    )]
    EngineBusy,
    #[error("This run has used all its commands. Report what you know.")]
    CommandLimit,
    #[error("This run has no time left for commands. Report what you know now.")]
    TimeLimit,
    #[error(
        "The run's workspace is gone, so nothing can run in it any more. Report what you know and say so."
    )]
    ContainerGone,
    #[error(
        "This run used more disk than its Project allows, so TermLoop stopped it and removed its workspace. Nothing can run in it any more. Say so if you still report; TermLoop records that the run ended for this reason."
    )]
    DiskLimit,
}

#[derive(Default)]
struct RunState {
    busy: bool,
    closed: bool,
    /// Why it is closed, when it was for its disk use.
    over_disk_budget: bool,
    changes_read: bool,
    commands: u32,
    /// How long its commands waited for memory, which costs it no time.
    worked: Duration,
}
impl RunState {
    fn refusal(&self) -> RunCommandRefusal {
        if self.over_disk_budget {
            RunCommandRefusal::DiskLimit
        } else {
            RunCommandRefusal::ContainerGone
        }
    }
}

/// One run's container. Only that run's evaluation holds it.
pub struct RunContainer {
    managed: Option<managed::Lease>,
    runtime: Arc<ContainerRuntime>,
    run_id: String,
    name: String,

    environment: ProjectRunEnvironment,
    commands_max: u32,
    ends_at_epoch_ms: u64,
    ends_at: Instant,
    state: Mutex<RunState>,
}
impl PartialEq for RunContainer {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Eq for RunContainer {}

impl std::fmt::Debug for RunContainer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RunContainer")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl RunContainer {
    pub fn environment(&self) -> &ProjectRunEnvironment {
        &self.environment
    }

    /// What the evaluator is told about it.
    pub fn evaluator_context(
        &self,
        setup: &[termloop_invocation::PlaybookEvaluatorSetupCommand],
    ) -> termloop_invocation::PlaybookEvaluatorRunEnvironment {
        termloop_invocation::PlaybookEvaluatorRunEnvironment {
            memory_mb: self.environment.memory_mb,
            command_timeout_seconds: self.environment.command_timeout_seconds,
            commands_max: RUN_COMMANDS_MAX,
            setup: setup.to_vec(),
            unbuilt: self.unbuilt(),
            known_failures: None,
            platform: Default::default(),
            proved: None,

            docker: if self.managed.is_some() {
                termloop_invocation::OwnDockerContext::Managed
            } else {
                termloop_invocation::OwnDockerContext::Off
            },
        }
    }
    pub fn worked(&self) -> Option<Duration> {
        Some(lock(&self.state).worked)
    }
    pub fn unbuilt_source(&self) -> Option<termloop_domain::RunEnvironmentSource> {
        self.environment.source.filter(|source| !source.is_tried())
    }

    /// Why nothing it holds was built or tested there, if so.
    pub fn unbuilt(&self) -> Option<termloop_invocation::UnbuiltReason> {
        use termloop_domain::RunEnvironmentSource as Source;
        use termloop_invocation::UnbuiltReason;
        match self.environment.source? {
            Source::Recipe | Source::Agent => None,
            Source::General => Some(UnbuiltReason::NotPrepared),
            Source::NothingToBuild => Some(UnbuiltReason::NothingToBuild),
        }
    }

    /// When the run's total time is over.
    pub fn ends_at_epoch_ms(&self) -> u64 {
        self.ends_at_epoch_ms
    }
    fn set_up(&self) -> Vec<termloop_invocation::PlaybookEvaluatorSetupCommand> {
        // Setup may use half of the run; the rest is for the agent.
        let time = Duration::from_secs(self.environment.total_seconds.into()) / 2;
        self.run_configured(time, RUN_SETUP_OUTPUT_MAX_BYTES, false)
    }

    /// Runs the commands an admin configured, in order, within `time` and
    /// with `output_max_bytes` of output between them. The caller has the
    /// container to itself.
    fn run_configured(
        &self,
        time: Duration,
        output_max_bytes: usize,
        stop_at_failure: bool,
    ) -> Vec<termloop_invocation::PlaybookEvaluatorSetupCommand> {
        use termloop_invocation::PlaybookEvaluatorSetupOutcome as Outcome;
        let commands = &self.environment.setup_commands;
        let output_max_bytes = output_max_bytes / commands.len().max(1);
        let ends_at = Instant::now() + time;

        let mut stopped = false;
        commands
            .iter()
            .map(|command| {
                let left = ends_at.saturating_duration_since(Instant::now());
                let ran = (!stopped && left >= Duration::from_secs(1) && !self.is_closed())
                    .then(|| {
                        if let Some(lease) = &self.managed {
                            lease.setting_up(&self.run_id, command);
                        }
                        let timeout = left.min(self.command_timeout());
                        self.execute(command, timeout, output_max_bytes).ok()
                    })
                    .flatten();
                let (outcome, output) = match ran {
                    None => (Outcome::NotRun, String::new()),
                    Some((None, output, _)) => (Outcome::TimedOut, output),
                    Some((Some(code), output, _)) => (Outcome::Exited(code), output),
                };
                stopped |= stop_at_failure && outcome != Outcome::Exited(0);
                termloop_invocation::PlaybookEvaluatorSetupCommand {
                    command: command.clone(),
                    outcome,
                    output,
                }
            })
            .collect()
    }

    fn command_timeout(&self) -> Duration {
        Duration::from_secs(self.environment.command_timeout_seconds.into())
    }

    /// Runs one command of the agent, and lets people see it. Blocking, for
    /// at most the Project's time per command.
    pub fn run_command(
        &self,
        command: &str,
        timeout_seconds: Option<u32>,
        user: CommandUser,
    ) -> Result<RunCommandOutput, RunCommandRefusal> {
        let journals = &self.runtime.journals;
        let number = journals.command_begins(&self.run_id, command);
        let ran = self.run_unseen(command, timeout_seconds, user);
        let ended = ran.as_ref().ok().map(|output| EndedCommand {
            exit_code: output.exit_code,
            output: &output.output,
        });
        journals.command_ends(&self.run_id, number, ended);
        ran
    }

    /// The same for a command of the server's own.
    pub fn run_unseen(
        &self,
        command: &str,
        timeout_seconds: Option<u32>,
        user: CommandUser,
    ) -> Result<RunCommandOutput, RunCommandRefusal> {
        if user == CommandUser::Root && self.managed.is_none() {
            return Err(RunCommandRefusal::NoRoot);
        }
        let timeout = {
            let mut state = lock(&self.state);
            if state.closed {
                return Err(state.refusal());
            }
            if state.busy {
                return Err(RunCommandRefusal::Busy);
            }
            if state.commands >= self.commands_max {
                return Err(RunCommandRefusal::CommandLimit);
            }
            let left = self.time_left();
            if left < Duration::from_secs(1) {
                return Err(RunCommandRefusal::TimeLimit);
            }
            state.busy = true;
            state.commands += 1;
            timeout_seconds
                .map_or(self.command_timeout(), |seconds| {
                    Duration::from_secs(seconds.max(1).into())
                })
                .min(self.command_timeout())
                .min(left)
        };
        let bounds = Bounds {
            timeout,
            output_max_bytes: RUN_OUTPUT_MAX_BYTES,
        };
        let ran = self.execute_as(user, command, bounds);
        let mut state = lock(&self.state);
        state.busy = false;
        if matches!(ran, Err(RunCommandRefusal::EngineBusy)) {
            state.commands -= 1;
        }
        let (exit_code, output, output_bytes_left_out) = ran?;
        let output = RunCommandOutput {
            exit_code,
            timed_out: exit_code.is_none(),
            output,
            output_bytes_left_out,
            commands_left: self.commands_max.saturating_sub(state.commands),
            seconds_left: self.time_left().as_secs(),
        };

        Ok(output)
    }

    fn time_left(&self) -> Duration {
        self.ends_at
            .saturating_duration_since(Instant::now())
            .saturating_sub(RUN_REPORT_RESERVE)
    }

    fn execute(
        &self,
        command: &str,
        timeout: Duration,
        output_max_bytes: usize,
    ) -> Result<(Option<i32>, String, u64), RunCommandRefusal> {
        self.execute_as(
            CommandUser::Own,
            command,
            Bounds {
                timeout,
                output_max_bytes,
            },
        )
    }
    fn execute_as(
        &self,
        user: CommandUser,
        command: &str,
        bounds: Bounds,
    ) -> Result<(Option<i32>, String, u64), RunCommandRefusal> {
        if let Some(lease) = &self.managed {
            return lease.execute(self, user, command, bounds);
        }
        #[cfg(any(test, feature = "test-support"))]
        return self.simulated_command(command, bounds);
        #[cfg(not(any(test, feature = "test-support")))]
        Err(RunCommandRefusal::ContainerGone)
    }
    fn kill_commands(&self) {
        if let Some(lease) = &self.managed
            && !lease.quiesce()
        {
            self.close();
        }
    }
    fn is_closed(&self) -> bool {
        lock(&self.state).closed
    }

    /// Why a closed run takes no command.
    fn refusal(&self) -> RunCommandRefusal {
        lock(&self.state).refusal()
    }

    /// Refuses every further command. Does not block on a running one.
    pub fn is_over_disk_budget(&self) -> bool {
        lock(&self.state).over_disk_budget
    }
    pub fn close(&self) {
        lock(&self.state).closed = true;
    }

    pub fn remove(&self) -> bool {
        self.close();
        if let Some(lease) = &self.managed {
            return lease.finish();
        }
        #[cfg(any(test, feature = "test-support"))]
        return self.simulated_remove();
        #[cfg(not(any(test, feature = "test-support")))]
        false
    }
}
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
pub(crate) mod tests;

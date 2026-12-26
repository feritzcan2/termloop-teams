//! Resource estimates based on recorded runner peaks. Scheduling belongs to VM slots.
use super::{images::EngineMachine, lock};
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::{Mutex, MutexGuard};
use termloop_domain::ProjectRunEnvironment;
use termloop_observability::{ContainerRunKind, ContainerRunRecord};
pub mod light;
pub const ENGINE_RESERVE_MB: u32 = 512;
const MEASURED_RUNS_MIN: usize = 3;
const MEASURED_RUNS_RECENT: usize = 10;
const EXPECTED_MIN_MB: u32 = 128;
const UNKNOWN_MB: u32 = 2_048;
/// The highest memory something was seen to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Peak {
    mb: u32,
    /// It was killed for memory: it wanted more than this, and nobody knows
    /// how much.
    is_lower_bound: bool,
}

type Peaks<K> = HashMap<K, VecDeque<Peak>>;

#[derive(Default)]
struct State {
    machine: Option<EngineMachine>,
    runs: Peaks<(String, String)>,
}
#[derive(Default)]
pub(super) struct MemoryGate(Mutex<State>);
fn note<K: Eq + Hash>(peaks: &mut Peaks<K>, key: K, peak: Peak, recent: usize) {
    let peaks = peaks.entry(key).or_default();
    if peaks.len() == recent {
        peaks.pop_front();
    }
    peaks.push_back(peak);
}

/// The most that one which ended by itself used.
fn highest_known(peaks: &VecDeque<Peak>) -> Option<u32> {
    let ended = peaks.iter().filter(|peak| !peak.is_lower_bound);
    ended.map(|peak| peak.mb).max()
}

/// Whether one was killed and none since used more than it had by then, which
/// leaves open how much it takes.
fn is_open(peaks: &VecDeque<Peak>) -> bool {
    let known = highest_known(peaks);
    peaks
        .iter()
        .any(|peak| peak.is_lower_bound && known.is_none_or(|known| known <= peak.mb))
}

/// The highest of the recent ones with a margin, or all of the limit when
/// that is open.
fn with_margin(peaks: &VecDeque<Peak>, limit_mb: u32) -> u32 {
    if is_open(peaks) {
        return limit_mb;
    }
    let highest = highest_known(peaks).unwrap_or_default();
    let expected = (u64::from(highest) * 13).div_ceil(10);
    u32::try_from(expected)
        .unwrap_or(limit_mb)
        .max(EXPECTED_MIN_MB)
        .min(limit_mb)
}

impl State {
    fn runs_of(&self, environment: &ProjectRunEnvironment) -> Option<&VecDeque<Peak>> {
        let key = (environment.project_id.clone(), environment.image.clone());
        self.runs.get(&key)
    }

    fn unknown(&self, environment: &ProjectRunEnvironment) -> u32 {
        UNKNOWN_MB
            .min(self.machine.map_or(u32::MAX, |m| m.memory_mb / 4))
            .max(EXPECTED_MIN_MB)
            .min(environment.memory_mb)
    }
    fn estimate_from_runs(&self, environment: &ProjectRunEnvironment) -> Option<u32> {
        self.runs_of(environment)
            .filter(|peaks| peaks.len() >= MEASURED_RUNS_MIN || is_open(peaks))
            .map(|peaks| with_margin(peaks, environment.memory_mb))
    }

    /// What a heavy command of this Project needs.
    fn expected_of_project(&self, environment: &ProjectRunEnvironment) -> u32 {
        self.estimate_from_runs(environment)
            .unwrap_or_else(|| self.unknown(environment))
    }
}
impl MemoryGate {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.0)
    }
    pub(super) fn note_machine(&self, machine: Option<EngineMachine>) {
        let mut state = self.state();
        state.machine = machine.or(state.machine);
    }
    pub(super) fn machine(&self) -> Option<EngineMachine> {
        self.state().machine
    }
    pub(super) fn learn_run(&self, run: &ContainerRunRecord) {
        // One that ran nothing says nothing about those that do, and a setup
        // or warm-up does something else.
        let Some(mb) = run.memory_peak_mb.filter(|_| run.command_count > 0) else {
            return;
        };
        if run.kind != ContainerRunKind::Run {
            return;
        }
        let key = (run.project_id.clone(), run.image.clone());
        let peak = Peak {
            mb,
            is_lower_bound: run.killed_for_memory == Some(true),
        };
        note(&mut self.state().runs, key, peak, MEASURED_RUNS_RECENT);
    }

    pub(super) fn expected_of_project(&self, environment: &ProjectRunEnvironment) -> u32 {
        self.state().expected_of_project(environment)
    }

    /// The highest recent peak of the Project's runs and how many were
    /// measured, once there are enough of them to go by.
    pub(super) fn measured(&self, environment: &ProjectRunEnvironment) -> Option<(u32, usize)> {
        let state = self.state();
        let peaks = state.runs_of(environment)?;
        let is_known = peaks.len() >= MEASURED_RUNS_MIN && !is_open(peaks);
        is_known.then_some((highest_known(peaks)?, peaks.len()))
    }
}

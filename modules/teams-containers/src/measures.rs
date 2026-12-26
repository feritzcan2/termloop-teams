use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use termloop_domain::may_not_be_public;
use termloop_observability::ContainerCommandRecord;

use super::{ContainerRuntime, RunContainer, lock};
/// Of what one command printed, its end.
pub(super) const COMMAND_OUTPUT_END_MAX_BYTES: usize = 4 * 1_024;
pub(super) const COMMAND_TEXT_MAX_BYTES: usize = 1_024;
/// More than one run can have: its own and those an admin configured.
const COMMANDS_MAX: usize = 120;

/// What is known of one command's memory.
pub(super) struct CommandMemory {
    pub(super) waited: Duration,
    pub(super) expected_mb: u32,
    pub(super) was_killed: bool,
    pub(super) peak_mb: Option<u32>,
}

/// What one run used so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunMeasure {
    pub samples: u32,
    /// Of the run's own container, without file cache that can be taken back.
    pub memory_peak_mb: u32,
    /// Of all containers of the engine together, also those of others.
    pub engine_used_peak_mb: u64,
    pub cpu_peak_percent: u32,
    pub cpu_percent_sum: u64,
    /// `None` while the engine was not asked, or did not say.
    pub killed_for_memory: Option<bool>,
    pub disk_peak_mb: Option<u64>,
    /// One of its commands was killed and would get the memory to itself now.
    pub to_try_alone: bool,
    pub commands: Vec<ContainerCommandRecord>,
    /// How long commands waited for memory, together.
    pub waited_ms: u64,
    /// Since when one does right now.
    pub waiting_since_epoch_ms: Option<u64>,
}

impl RunMeasure {
    /// The most any of its commands was expected to need.
    pub fn expected_mb(&self) -> u32 {
        let expected = self.commands.iter().map(|command| command.expected_mb);
        expected.max().unwrap_or_default()
    }

    pub fn cpu_average_percent(&self) -> Option<u32> {
        let average = self.cpu_percent_sum.checked_div(self.samples.into())?;
        u32::try_from(average).ok()
    }
}

#[derive(Default)]
pub(super) struct Measures(Mutex<HashMap<String, RunMeasure>>);
impl Measures {
    pub(super) fn begin(&self, run_id: &str) {
        lock(&self.0).entry(run_id.to_owned()).or_default();
    }
    fn note(&self, run_id: &str, note: impl FnOnce(&mut RunMeasure)) {
        if let Some(row) = lock(&self.0).get_mut(run_id) {
            note(row);
        }
    }
}
impl ContainerRuntime {
    pub fn measured(&self, id: &str) -> Option<RunMeasure> {
        lock(&self.measures.0).get(id).cloned()
    }
    pub fn take_measured(&self, id: &str) -> Option<RunMeasure> {
        lock(&self.measures.0).remove(id)
    }
}

impl RunContainer {
    /// Notes one command and the end of what it printed, unless that looks
    /// like it holds a secret.
    pub(super) fn note_command(
        &self,
        (command, text): (&str, &str),
        began: (u64, Instant),
        exit_code: Option<i32>,
        output: &str,
        memory: CommandMemory,
    ) {
        let withheld = may_not_be_public(command) || may_not_be_public(output);
        let mut start = output.len().saturating_sub(COMMAND_OUTPUT_END_MAX_BYTES);
        while !output.is_char_boundary(start) {
            start += 1;
        }
        let record = ContainerCommandRecord {
            run_id: self.run_id.clone(),
            project_id: self.environment.project_id.clone(),
            started_at_epoch_ms: began.0,
            duration_ms: began.1.elapsed().as_millis() as u64,
            command: if withheld {
                String::new()
            } else {
                text.to_owned()
            },
            exit_code,
            timed_out: exit_code.is_none(),
            output_end: if withheld {
                String::new()
            } else {
                output[start..].to_owned()
            },
            withheld,
            waited_ms: memory.waited.as_millis() as u64,
            expected_mb: memory.expected_mb,
            memory_peak_mb: memory.peak_mb,
            killed_for_memory: memory.was_killed,
        };
        self.runtime.measures.note(&self.run_id, |measure| {
            measure.waited_ms += record.waited_ms;
            if measure.commands.len() < COMMANDS_MAX {
                measure.commands.push(record);
            }
        });
    }
}

//! Machine and usage data retained for the run history API.
use super::{ContainerRuntime, ProjectRunEnvironment};
use serde::Serialize;
use termloop_observability::ContainerRunRecord;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EngineKind {
    DockerDesktop,
    /// Another virtual machine, on this computer or elsewhere.
    VirtualMachine,
    NativeLinux,
    Unknown,
}

/// What the engine's machine has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineMachine {
    pub kind: EngineKind,
    pub cpus: u32,
    pub memory_mb: u32,
    /// Where it keeps its images and volumes. `None` when that is not visible
    /// from here, as with an engine in a virtual machine.
    pub free_disk_mb: Option<u64>,
}
impl ContainerRuntime {
    pub fn known_machine(&self) -> Option<EngineMachine> {
        self.gate.machine()
    }

    /// Takes what [`Self::machine`] said. Without an answer the last counts.
    pub fn note_machine(&self, machine: Option<EngineMachine>) {
        self.gate.note_machine(machine);
    }

    pub fn learn(&self, runs: &[ContainerRunRecord]) {
        for run in runs {
            self.gate.learn_run(run);
        }
    }
    pub fn command_memory(
        &self,
        environment: &ProjectRunEnvironment,
    ) -> (u32, Option<(u32, usize)>) {
        let expected_mb = self.gate.expected_of_project(environment);
        (expected_mb, self.gate.measured(environment))
    }
}

//! Admission respects project runner capacity and the server's job limit.

use termloop_domain::ProjectRunEnvironment;
use termloop_observability::{ContainerCommandRecord, ContainerRunRecord};

use super::NO_FREE_WORKSPACE;
use crate::CoreRuntime;
use termloop_teams_containers::images::EngineMachine;

impl CoreRuntime {
    /// A workspace for one more run with a container, or the reason it waits
    /// for.
    pub(in crate::runtime::playbook_evaluation) fn place_for_container(
        &self,
        project_id: &str,
    ) -> Result<usize, &'static str> {
        let pool = &self.playbook_evaluation.workspaces;
        if pool
            .containers
            .as_ref()
            .is_some_and(|runtime| runtime.runner_preparing(project_id))
        {
            return Err(NO_FREE_WORKSPACE);
        }
        if let Some(runtime) = &pool.containers
            && runtime.manages(project_id)
            && pool
                .leases
                .values()
                .filter(|lease| lease.project_id == project_id && lease.run.is_some())
                .count()
                >= runtime.runner_capacity(project_id)
        {
            return Err(NO_FREE_WORKSPACE);
        }
        pool.free_slot(project_id)
            .filter(|_| !pool.containers_are_full(self.run_limits().jobs_at_once))
            .ok_or(NO_FREE_WORKSPACE)
    }

    /// What the engine last said it has.
    pub(crate) fn engine_machine(&self) -> Option<EngineMachine> {
        let containers = self.playbook_evaluation.workspaces.containers.as_ref()?;
        containers.known_machine()
    }

    /// What earlier runs and their commands used, the oldest first, as the
    /// server kept it.
    pub fn learn_container_runs(
        &self,
        runs: &[ContainerRunRecord],
        _commands: &[ContainerCommandRecord],
    ) {
        if let Some(containers) = &self.playbook_evaluation.workspaces.containers {
            containers.learn(runs);
        }
    }

    /// What a heavy command of the Project needs, and the highest its runs
    /// were seen to use with how many were measured.
    pub(crate) fn command_memory(
        &self,
        environment: &ProjectRunEnvironment,
    ) -> (u32, Option<(u32, usize)>) {
        let containers = self.playbook_evaluation.workspaces.containers.as_ref();
        containers.map_or((environment.memory_mb, None), |containers| {
            containers.command_memory(environment)
        })
    }
}

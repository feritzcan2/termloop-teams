//! Project settings shared by runner provisioning and workflow execution.
use crate::CoreRuntime;
use termloop_domain::{ProjectRunEnvironment,RunCacheCommand,RunCacheCommandOutcome};
use termloop_invocation::{PlaybookEvaluatorSetupCommand, PlaybookEvaluatorSetupOutcome};
pub(super) fn recorded(command: PlaybookEvaluatorSetupCommand) -> RunCacheCommand {
    let (outcome, exit_code) = match command.outcome {
        PlaybookEvaluatorSetupOutcome::Exited(code) => (RunCacheCommandOutcome::Exited, Some(code)),
        PlaybookEvaluatorSetupOutcome::TimedOut => (RunCacheCommandOutcome::TimedOut, None),
        PlaybookEvaluatorSetupOutcome::NotRun => (RunCacheCommandOutcome::NotRun, None),
    };
    RunCacheCommand {
        command: command.command,
        outcome,
        exit_code,
        output: command.output,
    }
}

impl CoreRuntime {
    pub(crate) fn saved_run_environment(&self, project_id: &str) -> Option<&ProjectRunEnvironment> {
        self.store
            .project_run_environments()
            .iter()
            .find(|environment| environment.project_id == project_id)
    }


    /// The branches the Project's sources track, each once.
    pub(crate) fn tracked_branches(
        &self,
        project_id: &str,
    ) -> Vec<String> {
        let mut branches = Vec::new();
        for branch in self
            .store
            .task_source_configurations()
            .iter()
            .filter(|source| source.project_id == project_id)
            .flat_map(|source| &source.tracked_branches)
        {
            if !branches.contains(branch) {
                branches.push(branch.clone());
            }
        }
        branches
    }
}


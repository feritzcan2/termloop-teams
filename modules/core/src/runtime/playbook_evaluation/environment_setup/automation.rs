use crate::{CoreError, CoreRuntime, store_error};
use termloop_domain::EnvironmentAutomation;
use termloop_teams_containers::PreparedRun;
impl CoreRuntime {
    pub(super) fn automation_of(&self, project_id: &str) -> EnvironmentAutomation {
        self.store
            .environment_automation(project_id)
            .cloned()
            .unwrap_or_else(|| EnvironmentAutomation::new(project_id))
    }

    /// What an agent is told of its run's container, with the tests that the
    /// setup's agent saw fail there.
    pub(crate) fn told_run_environment(
        &self,
        _project_id: &str,
        run: &PreparedRun,
    ) -> termloop_invocation::PlaybookEvaluatorRunEnvironment {
        let mut told = run.container.evaluator_context(&run.setup);
        told.platform = run.platform.clone();
        told
    }
    pub(super) fn keep_automation(
        &mut self,
        automation: EnvironmentAutomation,
    ) -> Result<(), CoreError> {
        self.store
            .keep_environment_automation(&self.write_authority, automation)
            .map_err(store_error)
    }

    /// A person changed it, whoever had it before.
    pub(crate) fn leave_environment_to_people(
        &mut self,
        project_id: &str,
    ) -> Result<(), CoreError> {
        let mut automation = self.automation_of(project_id);
        if !automation.taken_over {
            return Ok(());
        }
        automation.taken_over = false;
        self.keep_automation(automation)
    }
}

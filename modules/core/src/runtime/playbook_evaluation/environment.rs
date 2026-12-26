//! Project settings shared by runner provisioning and workflow execution.
use crate::CoreRuntime;
use termloop_domain::ProjectRunEnvironment;
impl CoreRuntime {
    pub(crate) fn saved_run_environment(&self, project_id: &str) -> Option<&ProjectRunEnvironment> {
        self.store
            .project_run_environments()
            .iter()
            .find(|environment| environment.project_id == project_id)
    }

    /// The branches the Project's sources track, each once.
    pub(crate) fn tracked_branches(&self, project_id: &str) -> Vec<String> {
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

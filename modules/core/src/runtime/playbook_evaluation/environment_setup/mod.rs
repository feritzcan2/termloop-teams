//! Read a trusted branch to choose from the runner's fixed SDK allowlist.
//! No commands from the repository are used during provisioning.
use super::workspace::EvaluationWorkspaceProvider;
use crate::{CoreError, CoreRuntime};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use termloop_domain::{ProjectRunEnvironment, RunNetwork};
use termloop_teams_containers::ContainerRuntime;
mod automation;
pub(crate) mod docker;
pub(crate) mod files;
pub mod runner;
pub struct EnvironmentDetection {
    provider: Option<Arc<dyn EvaluationWorkspaceProvider>>,
    containers: Option<Arc<ContainerRuntime>>,
    project_id: String,
    project_folder: PathBuf,
    branch: Option<String>,
    saved: Option<ProjectRunEnvironment>,
}
impl CoreRuntime {
    fn environment_detection(&self, project_id: String) -> Result<EnvironmentDetection, CoreError> {
        let project_folder = self.project_folder(&project_id)?;
        let pool = &self.playbook_evaluation.workspaces;
        Ok(EnvironmentDetection {
            provider: pool.provider.clone(),
            containers: pool.containers.clone(),
            branch: self.tracked_branches(&project_id).into_iter().next(),
            saved: self.saved_run_environment(&project_id).cloned(),
            project_folder,
            project_id,
        })
    }
}

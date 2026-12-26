//! The setup agent's launch and its two tools. Both tools block for as long
//! as a build takes, so they run on blocking workers.

use serde_json::{Value, json};
use termloop_contract::current::EnvironmentCommandParams;
use termloop_core::{CoreError, RUN_COMMAND_MAX_BYTES, RunCommandRefusal};

use crate::app::AppState;

pub(in crate::app) const COMMAND_TOOL: &str = "environment_command";
pub(in crate::app) const SUBMIT_TOOL: &str = "environment_submit";

pub(in crate::app) async fn command(
    token: &str,
    params: EnvironmentCommandParams,
    state: &AppState,
) -> Result<Value, CoreError> {
    let command = params.command;
    if command.trim().is_empty() || command.len() > RUN_COMMAND_MAX_BYTES || command.contains('\0')
    {
        return Err(CoreError::InvalidParams("command".into()));
    }
    let bench = state.core.lock().await.environment_workbench_of(token)?;
    let as_test = params.as_test == Some(true);
    let output = tokio::task::spawn_blocking(move || {
        bench.run_command(&command, params.timeout_seconds, as_test)
    })
    .await
    .unwrap_or(Err(RunCommandRefusal::ContainerGone))
    .map_err(CoreError::RunCommandRefused)?;
    Ok(crate::app::playbook_run_command::answered(&output))
}

pub(in crate::app) async fn submit(
    token: &str,
    submission: Value,
    state: &AppState,
) -> Result<Value, CoreError> {
    let bench = state.core.lock().await.environment_workbench_of(token)?;
    Ok(
        tokio::task::spawn_blocking(move || bench.submit(submission))
            .await
            .unwrap_or_else(|_| json!({ "status": "refused", "submissionsLeft": 0 })),
    )
}

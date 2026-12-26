//! Project runner provisioning runs outside the Core lock.
use super::AppState;
use super::playbook_run_command::invalidate;
use serde_json::{Value, json};
use termloop_contract::current::ProjectionTopic;
use termloop_core::CoreError;
pub(super) const COMMAND_TOOL: &str = "environment_command";
pub(super) const SUBMIT_TOOL: &str = "environment_submit";

pub(super) async fn check_packages(params: Value, state: &AppState) -> Result<Value, CoreError> {
    let id = params["projectId"]
        .as_str()
        .ok_or_else(|| CoreError::InvalidParams("projectId".into()))?;
    let plan = state
        .core
        .lock()
        .await
        .plan_runner_package_check(id.to_owned())?;
    tokio::task::spawn_blocking(move || plan.run())
        .await
        .map_err(|_| CoreError::Terminal("Package check stopped.".into()))?
}

pub(super) async fn prepare_runner(params: Value, state: &AppState) -> Result<Value, CoreError> {
    let plan = state.core.lock().await.plan_runner(params)?;
    let state = state.clone();
    tokio::spawn(async move {
        if let Ok(Some(prepared)) = tokio::task::spawn_blocking(move || plan.run()).await {
            state.core.lock().await.finish_runner(prepared);
        }
        invalidate(&state, vec![ProjectionTopic::Project]).await;
    });
    Ok(json!({"accepted":true}))
}

pub(super) async fn set_docker(params: Value, state: &AppState) -> Result<Value, CoreError> {
    let answer = state.core.lock().await.set_agent_docker(&params)?;
    invalidate(state, vec![ProjectionTopic::Project]).await;
    Ok(answer)
}

/// What a Project's own commands printed is for admins only.
pub(super) fn without_output(environment: &mut Value) {
    if let Some(logs) = environment.pointer_mut("/runnerControl/logs") {
        *logs = json!([]);
    }
    if let Some(set_up) = environment.get_mut("setUp").and_then(Value::as_object_mut) {
        set_up.remove("output");
        if let Some(build) = set_up.get_mut("build").and_then(Value::as_object_mut) {
            build.remove("output");
        }
    }
    let attempts = environment
        .pointer_mut("/automation/attempts")
        .and_then(Value::as_array_mut);
    for attempt in attempts.into_iter().flatten() {
        if let Some(attempt) = attempt.as_object_mut() {
            attempt.remove("output");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_viewer_sees_how_a_setup_went_but_not_what_was_printed() {
        let mut environment = json!({"setUp": {
            "state": "succeeded",
            "output": "secret",
            "build": {"command": "npm run build", "outcome": "failed", "output": "secret"},
        }, "automation": {"attempts": [{"failure": "cacheFailed", "output": "secret"}]}});
        without_output(&mut environment);
        assert_eq!(
            environment["setUp"],
            json!({"state": "succeeded", "build": {"command": "npm run build", "outcome": "failed"}})
        );
        assert_eq!(
            environment["automation"]["attempts"],
            json!([{"failure": "cacheFailed"}])
        );
        let mut never = json!({"cache": {"output": "kept"}});
        without_output(&mut never);
        assert_eq!(never, json!({"cache": {"output": "kept"}}));
    }
}

//! Commands of an unattended evaluator, run in its own container. Every call
//! of the container program blocks, so all of them run on blocking workers
//! and never under the core lock.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use termloop_contract::current::{PlaybookRunCommandParams, ProjectionTopic};
use termloop_core::{
    AllowListState, CommandUser, ContainerEngineWatch, ContainerProgram, ContainerRuntime,
    ContainerRuntimeState, CoreError, RUN_COMMAND_MAX_BYTES, RunCommandOutput, RunCommandRefusal,
};

use super::AppState;

pub(super) const TOOL: &str = "playbook_run_command";
/// How often a waiting agent hears that its command still runs.
const KEEP_ALIVE: Duration = Duration::from_secs(15);
/// The pause before a container that could not be removed is tried again.
const REMOVAL_RETRY: Duration = Duration::from_secs(30);

pub(super) fn container_runtime(
    engine: &Arc<ContainerEngineWatch>,
    state_directory: &std::path::Path,
) -> Arc<ContainerRuntime> {
    let engine = engine.clone();
    Arc::new(
        ContainerRuntime::new(ContainerProgram::default(), state_directory)
            .with_warnings(move |reason| {
                tracing::warn!(reason, "Runner failed");
                engine.keep_warning(reason, termloop_platform::current_epoch_ms());
            })
            .with_managed_runners(state_directory),
    )
}

pub(super) async fn run(
    token: &str,
    params: PlaybookRunCommandParams,
    state: &AppState,
) -> Result<Value, CoreError> {
    let command = params.command;
    if command.trim().is_empty() || command.len() > RUN_COMMAND_MAX_BYTES || command.contains('\0')
    {
        return Err(CoreError::InvalidParams("command".into()));
    }
    let container = state.core.lock().await.run_container_of(token)?;
    let timeout_seconds = params.timeout_seconds;
    let user = if params.as_root == Some(true) {
        // Installing is all it is for.
        CommandUser::Root
    } else if params.downloads == Some(true) {
        CommandUser::Own
    } else {
        CommandUser::OwnWithoutProxy
    };
    let running = container.clone();
    let output =
        tokio::task::spawn_blocking(move || running.run_command(&command, timeout_seconds, user))
            .await
            .unwrap_or(Err(RunCommandRefusal::ContainerGone));
    if output == Err(RunCommandRefusal::DiskLimit) {
        end_over_disk_limit(token, state).await;
    }
    let output = output.map_err(CoreError::RunCommandRefused)?;
    state
        .core
        .lock()
        .await
        .note_run_command(&container, &output);
    Ok(answered(&output))
}

/// As the contract has the answer to a command.
pub(super) fn answered(output: &RunCommandOutput) -> Value {
    json!({
        "exitCode": output.exit_code,
        "timedOut": output.timed_out,
        "output": output.output,
        "outputBytesLeftOut": output.output_bytes_left_out,
        "commandsLeft": output.commands_left,
        "secondsLeft": output.seconds_left,
    })
}

/// Records that the caller's run ended for its disk use, then stops its agent
/// and lets clients see why the step waits.
async fn end_over_disk_limit(token: &str, state: &AppState) {
    state.core.lock().await.end_run_over_disk_limit(token);
    tracing::warn!("a run used more disk than its Project allows and was stopped");
    invalidate(
        state,
        vec![ProjectionTopic::Routine, ProjectionTopic::Playbook],
    )
    .await;
    let state = state.clone();
    tokio::spawn(async move {
        super::playbook_evaluation::reap_obsolete_evaluators(&state).await;
        state.tracker_runtime_wake.notify_one();
    });
}

pub(super) async fn invalidate(state: &AppState, topics: Vec<ProjectionTopic>) {
    let state_revision = state.core.lock().await.state_revision();
    super::invalidation::queue_invalidation(
        &state.invalidation_requests,
        super::invalidation::InvalidationRequest {
            topics,
            state_revision,
            observation_sequence: state.observation_sequence.load(Ordering::Relaxed),
        },
    )
    .await;
}

/// Answers as an event stream that starts at once. An agent's HTTP client
/// gives up on an answer without headers long before a build ends. The work
/// goes on when the client leaves, so its container is never left busy with
/// a command nobody accounts for.
pub(super) fn streamed(work: impl Future<Output = Response> + Send + 'static) -> Response {
    let work = tokio::spawn(async move {
        axum::body::to_bytes(work.await.into_body(), usize::MAX)
            .await
            .ok()
            .and_then(|body| String::from_utf8(body.to_vec()).ok())
    });
    let events = futures_util::stream::once(async move {
        let message = work.await.ok().flatten().unwrap_or_default();
        Ok::<_, std::convert::Infallible>(Event::default().event("message").data(message))
    });
    Sse::new(events)
        .keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
        .into_response()
}

/// Stops each completed job before releasing its workspace.
pub(super) async fn remove_ended_containers(state: &AppState) {
    let ended = state.core.lock().await.take_ended_run_containers();
    for ended in ended {
        let state = state.clone();
        tokio::spawn(async move {
            let Ok((ended, removed)) = tokio::task::spawn_blocking(move || {
                let removed = ended.remove();
                (ended, removed)
            })
            .await
            else {
                return;
            };
            state
                .core
                .lock()
                .await
                .settle_ended_run_container(ended, removed);
            if !removed {
                tracing::warn!("a run container could not be removed; trying again");
                tokio::time::sleep(REMOVAL_RETRY).await;
            }
            state.tracker_runtime_wake.notify_one();
        });
    }
}

/// `project.runEnvironmentGet`: the saved configuration, and whether this
/// server could run commands now.
pub(super) async fn get_environment(
    params: Value,
    is_admin: bool,
    state: &AppState,
) -> Result<Value, CoreError> {
    let (mut result, runtime) = {
        let mut core = state.core.lock().await;
        let result = core.handle("project.runEnvironmentGet", params)?;
        (result, core.run_containers())
    };
    let (program, availability, allow_list) = match runtime {
        None => (
            ContainerProgram::default(),
            ContainerRuntimeState::ProgramMissing,
            None,
        ),
        Some(_) if result["managedRunner"].is_object() => (
            ContainerProgram::default(),
            if result["runnerControl"]["state"] == "failed" {
                ContainerRuntimeState::EngineNotAnswering
            } else {
                ContainerRuntimeState::Available
            },
            None,
        ),
        Some(runtime) => {
            let program = runtime.program();
            let proxy_image = runtime.proxy_image().to_owned();
            let (availability, allow_list) =
                tokio::task::spawn_blocking(move || runtime.shown_engine())
                    .await
                    .unwrap_or((ContainerRuntimeState::EngineNotAnswering, None));
            let allow_list = allow_list.map(|state| {
                json!({
                    "proxyImage": proxy_image,
                    "state": match state {
                        AllowListState::Available => "available",
                        AllowListState::ProxyImageMissing => "proxyImageMissing",
                        AllowListState::Unsupported => "unsupported",
                    },
                })
            });
            (program, availability, allow_list)
        }
    };
    result["runtime"] = json!({
        "program": program.name(),
        "state": availability.code(),
    });
    if !is_admin {
        super::environment_setup::without_output(&mut result);
    }
    if let Some(allow_list) = allow_list {
        result["runtime"]["allowList"] = allow_list;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_streamed_answer_starts_at_once_and_carries_the_whole_response() {
        let (finish, finished) = tokio::sync::oneshot::channel::<()>();
        let response = streamed(async move {
            finished.await.unwrap();
            axum::Json(json!({ "id": 1, "result": { "text": "a\nb" } })).into_response()
        });
        assert_eq!(
            response.headers()[axum::http::header::CONTENT_TYPE],
            "text/event-stream"
        );
        finish.send(()).unwrap();
        let body = axum::body::to_bytes(response.into_body(), 4_096)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        let data = body
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(data).unwrap()["result"]["text"],
            "a\nb"
        );
    }

    #[tokio::test]
    async fn a_command_goes_on_when_its_client_leaves() {
        let (started, starting) = tokio::sync::oneshot::channel::<()>();
        let (done, finished) = tokio::sync::oneshot::channel::<()>();
        drop(streamed(async move {
            starting.await.unwrap();
            done.send(()).unwrap();
            "".into_response()
        }));
        started.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), finished)
            .await
            .unwrap()
            .unwrap();
    }
}

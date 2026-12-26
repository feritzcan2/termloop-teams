use std::sync::{Arc, Weak, atomic::Ordering};

use serde_json::{Value, json};
use termloop_contract::current as protocol;
use termloop_core::{
    CoreError, TaskSourceFailure, TaskSourceProvider, TaskSourceRefreshOutcome, TaskSourceView,
    task_source_candidate_json, task_source_pull_request_candidate_json,
    task_source_pull_request_view_json, task_source_view_json,
};
use termloop_platform::{
    SecureCredentialError, SecureCredentialKey, SecureCredentialStore, SecureSecret,
};
use tokio::sync::Mutex;

use super::super::AppState;
use super::super::invalidation::{CommitImpact, queue_commit_invalidation};

const JIRA_CREDENTIAL_SERVICE: &str = "dev.termloop.task-source.jira";
const TASK_SOURCE_SCHEDULER_TICK: tokio::time::Duration = tokio::time::Duration::from_secs(30);
const TASK_SOURCE_CREDENTIAL_READ_TIMEOUT: tokio::time::Duration =
    tokio::time::Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum TaskSourceCredentialPresence {
    None,
    Present,
    Invalid,
    Unavailable,
}

pub(in crate::app::control) struct CredentialEscrow {
    values: Vec<(SecureCredentialKey, SecureSecret)>,
    previous_states: Vec<(String, Option<TaskSourceCredentialPresence>)>,
}

pub(in crate::app::control) async fn lock_sources(
    state: &AppState,
    source_ids: &[String],
) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
    let mut source_ids = source_ids.to_vec();
    source_ids.sort_unstable();
    source_ids.dedup();
    let mut guards = Vec::with_capacity(source_ids.len());
    for source_id in source_ids {
        guards.push(refresh_lock(state, &source_id).lock_owned().await);
    }
    guards
}

pub(in crate::app::control) async fn take_credentials(
    state: &AppState,
    source_ids: &[String],
) -> Result<CredentialEscrow, CoreError> {
    // Pull-request sources never store a credential: deleting them must not
    // depend on a secure store a headless host may not have.
    let credential_source_ids = state
        .core
        .lock()
        .await
        .task_sources_with_possible_credentials(source_ids);
    let keys = credential_source_ids
        .iter()
        .map(|source_id| credential_key(source_id))
        .collect::<Result<Vec<_>, _>>()?;
    let store = state.secure_credentials.clone();
    let values = tokio::task::spawn_blocking(move || escrow_credentials(store.as_ref(), keys))
        .await
        .map_err(|_| CoreError::Store("secure credential worker failed".into()))??;
    let previous_states =
        replace_credential_states(state, source_ids, TaskSourceCredentialPresence::None);
    Ok(CredentialEscrow {
        values,
        previous_states,
    })
}

/// Reads then deletes every stored credential for `keys`, rolling deletions
/// back on failure. A key without a credential is skipped; any other store
/// failure, including an unavailable store, refuses so no secret is orphaned.
/// With no keys the store is never touched.
fn escrow_credentials(
    store: &dyn SecureCredentialStore,
    keys: Vec<SecureCredentialKey>,
) -> Result<Vec<(SecureCredentialKey, SecureSecret)>, CoreError> {
    let mut values = Vec::new();
    for key in keys {
        match store.get(&key) {
            Ok(secret) => values.push((key, secret)),
            Err(SecureCredentialError::NotFound) => {}
            Err(error) => return Err(credential_error(error)),
        }
    }
    let mut deleted = 0;
    for (key, _) in &values {
        match store.delete(key) {
            Ok(()) | Err(SecureCredentialError::NotFound) => deleted += 1,
            Err(error) => {
                let mut rollback_error = None;
                for (key, secret) in values.iter().take(deleted) {
                    if let Err(error) = store.set(key, secret) {
                        rollback_error.get_or_insert(error);
                    }
                }
                if let Some(error) = rollback_error {
                    return Err(credential_error(error));
                }
                return Err(credential_error(error));
            }
        }
    }
    Ok(values)
}

pub(in crate::app::control) async fn restore_credentials(
    state: &AppState,
    escrow: CredentialEscrow,
) -> Result<(), CoreError> {
    let CredentialEscrow {
        values,
        previous_states,
    } = escrow;
    let source_ids = previous_states
        .iter()
        .map(|(source_id, _)| source_id.clone())
        .collect::<Vec<_>>();
    let store = state.secure_credentials.clone();
    let restoration = tokio::task::spawn_blocking(move || {
        let mut failure = None;
        for (key, secret) in values {
            if let Err(error) = store.set(&key, &secret) {
                failure.get_or_insert(error);
            }
        }
        if let Some(error) = failure {
            return Err(credential_error(error));
        }
        Ok(())
    })
    .await
    .map_err(|_| CoreError::Store("secure credential worker failed".into()))?;
    match restoration {
        Ok(()) => restore_credential_states(state, previous_states),
        Err(error) => {
            replace_credential_states(
                state,
                &source_ids,
                TaskSourceCredentialPresence::Unavailable,
            );
            return Err(error);
        }
    }
    Ok(())
}

pub(in crate::app) async fn run_deadlines(state: AppState) {
    let mut interval = tokio::time::interval(TASK_SOURCE_SCHEDULER_TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        let due = state
            .core
            .lock()
            .await
            .due_task_source_refreshes(super::super::current_epoch_ms());
        for (source_id, generation) in due {
            let state = state.clone();
            tokio::spawn(async move {
                let _ = refresh(
                    json!({"sourceId": source_id, "expectedGeneration": generation}),
                    &state,
                )
                .await;
            });
        }
    }
}

pub(super) async fn list(params: Value, state: &AppState) -> Result<Value, CoreError> {
    let params = serde_json::from_value::<protocol::TaskSourceListParams>(params)
        .expect("validated Task Source list params");
    let (views, state_revision, observation_sequence) = {
        let core = state.core.lock().await;
        (
            core.task_source_views(&params.project_id)?,
            core.state_revision(),
            core.observation_sequence(),
        )
    };
    let credential_states = state
        .task_source_credential_states
        .lock()
        .ok()
        .map(|states| states.clone());
    // Jira sources keep the released `sources` shape; pull-request sources
    // appear only in the optional field newer clients read.
    let (pull_request_views, views): (Vec<_>, Vec<_>) = views
        .into_iter()
        .partition(|view| view.configuration.provider == TaskSourceProvider::GithubPullRequests);
    let pull_request_sources = pull_request_views
        .iter()
        .map(task_source_pull_request_view_json)
        .collect::<Vec<_>>();
    let sources = views
        .iter()
        .map(|view| {
            let presence = credential_states
                .as_ref()
                .and_then(|states| states.get(&view.configuration.id).copied())
                .unwrap_or(TaskSourceCredentialPresence::Unavailable);
            task_source_view_json(view, credential_state_wire(presence))
        })
        .collect::<Vec<_>>();
    let mut result = json!({
        "sources": sources,
        "stateRevision": state_revision,
        "observationSequence": observation_sequence,
    });
    if !pull_request_sources.is_empty() {
        result["pullRequestSources"] = Value::Array(pull_request_sources);
    }
    Ok(result)
}

pub(super) async fn delete(params: Value, state: &AppState) -> Result<Value, CoreError> {
    let params = serde_json::from_value::<protocol::TaskSourceDeleteParams>(params)
        .expect("validated Task Source delete params");
    let lock = refresh_lock(state, &params.source_id);
    let _guard = lock.lock().await;
    {
        let core = state.core.lock().await;
        let view = core.task_source_view_by_id(&params.source_id)?;
        if view.configuration.generation != params.expected_generation
            || core.state_revision() != params.expected_revision
        {
            return Err(CoreError::RevisionConflict);
        }
    }
    let source_ids = [params.source_id.clone()];
    let escrow = take_credentials(state, &source_ids).await?;
    let deleted = match state.core.lock().await.delete_task_source(
        &params.source_id,
        params.expected_generation,
        params.expected_revision,
    ) {
        Ok(deleted) => deleted,
        Err(error) => {
            restore_credentials(state, escrow).await?;
            return Err(error);
        }
    };
    drop(escrow);
    forget_credential_state(state, &params.source_id);
    publish(state, deleted.state_revision, 0).await;
    if deleted.only_enabled_developers {
        super::task_source_pull_request::publish_developers(state, deleted.state_revision, 0).await;
    }
    Ok(json!({
        "sourceId": deleted.source_id,
        "deleted": true,
        "stateRevision": deleted.state_revision,
    }))
}

pub(super) async fn refresh(params: Value, state: &AppState) -> Result<Value, CoreError> {
    let params = serde_json::from_value::<protocol::TaskSourceRefreshParams>(params)
        .expect("validated Task Source refresh params");
    let now_epoch_ms = super::super::current_epoch_ms();
    let before = {
        let core = state.core.lock().await;
        let view = core.task_source_view_by_id(&params.source_id)?;
        if view.configuration.generation != params.expected_generation {
            return Err(CoreError::RevisionConflict);
        }
        view
    };
    let lock = refresh_lock(state, &params.source_id);
    let _guard = lock.lock().await;
    let current = state
        .core
        .lock()
        .await
        .task_source_view_by_id(&params.source_id)?;
    if current.configuration.generation != params.expected_generation {
        return Err(CoreError::RevisionConflict);
    }
    if current
        .retry_after_epoch_ms
        .is_some_and(|retry_after| retry_after > now_epoch_ms)
    {
        return Ok(refresh_result(&current));
    }
    let coalesced = (before.status == termloop_core::TaskSourceRuntimeStatus::Refreshing
        && current.status != termloop_core::TaskSourceRuntimeStatus::Refreshing)
        || current.last_attempt_at_epoch_ms != before.last_attempt_at_epoch_ms
        || current.last_successful_at_epoch_ms != before.last_successful_at_epoch_ms;
    if coalesced {
        return Ok(refresh_result(&current));
    }
    let plan = state.core.lock().await.prepare_task_source_refresh(
        &params.source_id,
        params.expected_generation,
        now_epoch_ms,
    )?;
    let outcome = match super::task_source_pull_request::observe(&plan).await {
        Some(outcome) => outcome,
        None => observe_refresh(state, &plan).await,
    };
    let failure = match &outcome {
        TaskSourceRefreshOutcome::Success(_) | TaskSourceRefreshOutcome::Observed(_) => None,
        TaskSourceRefreshOutcome::Failure { reason, .. } => Some(*reason),
    };
    let applied = state.core.lock().await.apply_task_source_refresh(
        plan,
        outcome,
        super::super::current_epoch_ms(),
    )?;
    state
        .observation_sequence
        .fetch_max(applied.observation_sequence, Ordering::Relaxed);
    let state_revision = state.core.lock().await.state_revision();
    publish(state, state_revision, applied.observation_sequence).await;
    if applied.developers_changed {
        super::task_source_pull_request::publish_developers(
            state,
            state_revision,
            applied.observation_sequence,
        )
        .await;
    }
    let imported = if failure.is_none() {
        let mut core = state.core.lock().await;
        Some(super::super::task_automation::auto_import_after_refresh(
            &mut core,
            &applied.source_id,
            applied.observation_sequence,
        ))
    } else {
        None
    };
    drop(_guard);
    if let Some(imported) = imported {
        imported.finish(state, applied.observation_sequence).await?;
    }
    Ok(json!({
        "sourceId": applied.source_id,
        "refreshed": failure.is_none(),
        "failureReason": failure.map(termloop_core::task_source_failure_wire),
        "candidateCount": applied.candidate_count,
        "truncated": applied.truncated,
        "observationSequence": applied.observation_sequence,
    }))
}

fn refresh_result(view: &TaskSourceView) -> Value {
    json!({
        "sourceId": view.configuration.id,
        "refreshed": view.failure.is_none(),
        "failureReason": view.failure.map(termloop_core::task_source_failure_wire),
        "candidateCount": view.candidate_count,
        "truncated": view.truncated,
        "observationSequence": view.observation_sequence,
    })
}

pub(super) async fn candidate_list(params: Value, state: &AppState) -> Result<Value, CoreError> {
    let params = serde_json::from_value::<protocol::TaskSourceCandidateListParams>(params)
        .expect("validated Task Source candidate list params");
    let core = state.core.lock().await;
    let view = core.task_source_view_by_id(&params.source_id)?;
    let candidates = core.task_source_candidates(&params.source_id)?;
    let pull_requests = view.configuration.provider == TaskSourceProvider::GithubPullRequests;
    let mut result = json!({
        "sourceId": params.source_id,
        "candidates": if pull_requests {
            Vec::new()
        } else {
            candidates.iter().map(task_source_candidate_json).collect::<Vec<_>>()
        },
        "lastSuccessfulAtEpochMs": view.last_successful_at_epoch_ms,
        "stateRevision": core.state_revision(),
        "observationSequence": view.observation_sequence,
    });
    if pull_requests {
        result["pullRequestCandidates"] = candidates
            .iter()
            .filter_map(task_source_pull_request_candidate_json)
            .collect();
    }
    Ok(result)
}

async fn observe_refresh(
    state: &AppState,
    plan: &termloop_core::TaskSourceRefreshPlan,
) -> TaskSourceRefreshOutcome {
    let secret = match read_stored_credential(state, &plan.source_id).await {
        Ok(secret) => secret,
        Err(reason) => {
            return TaskSourceRefreshOutcome::Failure {
                reason,
                retry_after_seconds: None,
            };
        }
    };
    let plan = plan.clone();
    let source_id = plan.source_id.clone();
    let observer = state.task_source_refresh_observer.clone();
    let outcome = match tokio::task::spawn_blocking(move || match expose_credential(&secret) {
        Ok((email, token)) => observer.observe(&plan, email, token),
        Err(reason) => TaskSourceRefreshOutcome::Failure {
            reason,
            retry_after_seconds: None,
        },
    })
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => TaskSourceRefreshOutcome::Failure {
            reason: TaskSourceFailure::ProviderUnavailable,
            retry_after_seconds: None,
        },
    };
    let failure = match &outcome {
        TaskSourceRefreshOutcome::Failure { reason, .. } => Some(*reason),
        TaskSourceRefreshOutcome::Success(_) | TaskSourceRefreshOutcome::Observed(_) => None,
    };
    set_credential_state(state, &source_id, credential_presence_for_failure(failure));
    outcome
}

pub(super) async fn read_stored_credential(
    state: &AppState,
    source_id: &str,
) -> Result<SecureSecret, TaskSourceFailure> {
    let key = credential_key(source_id).map_err(|_| TaskSourceFailure::CredentialsUnavailable)?;
    let store = state.secure_credentials.clone();
    match tokio::time::timeout(
        TASK_SOURCE_CREDENTIAL_READ_TIMEOUT,
        tokio::task::spawn_blocking(move || store.get(&key)),
    )
    .await
    {
        Ok(Ok(Ok(secret))) => Ok(secret),
        Ok(Ok(Err(SecureCredentialError::NotFound))) => {
            set_credential_state(state, source_id, TaskSourceCredentialPresence::None);
            Err(TaskSourceFailure::CredentialsMissing)
        }
        Ok(Ok(Err(SecureCredentialError::Unavailable))) | Ok(Err(_)) | Err(_) => {
            set_credential_state(state, source_id, TaskSourceCredentialPresence::Unavailable);
            Err(TaskSourceFailure::CredentialsUnavailable)
        }
    }
}

/// Cached credential presence for a source, reading the secure store once
/// (secret discarded) when no state is cached yet, e.g. after daemon start.
pub(in crate::app::control) async fn credential_presence(
    state: &AppState,
    source_id: &str,
) -> TaskSourceCredentialPresence {
    let cached = state
        .task_source_credential_states
        .lock()
        .ok()
        .and_then(|states| states.get(source_id).copied());
    if let Some(presence) = cached {
        return presence;
    }
    match read_stored_credential(state, source_id).await {
        Ok(_) => {
            set_credential_state(state, source_id, TaskSourceCredentialPresence::Present);
            TaskSourceCredentialPresence::Present
        }
        Err(TaskSourceFailure::CredentialsMissing) => TaskSourceCredentialPresence::None,
        Err(_) => TaskSourceCredentialPresence::Unavailable,
    }
}

pub(super) fn expose_credential(secret: &SecureSecret) -> Result<(&str, &str), TaskSourceFailure> {
    let separator = secret
        .expose()
        .iter()
        .position(|byte| *byte == 0)
        .ok_or(TaskSourceFailure::CredentialsUnavailable)?;
    let email = std::str::from_utf8(&secret.expose()[..separator])
        .map_err(|_| TaskSourceFailure::CredentialsUnavailable)?;
    let token = std::str::from_utf8(&secret.expose()[separator + 1..])
        .map_err(|_| TaskSourceFailure::CredentialsUnavailable)?;
    Ok((email, token))
}

fn credential_presence_for_failure(
    failure: Option<TaskSourceFailure>,
) -> TaskSourceCredentialPresence {
    match failure {
        Some(TaskSourceFailure::CredentialsInvalid) => TaskSourceCredentialPresence::Invalid,
        Some(TaskSourceFailure::CredentialsMissing) => TaskSourceCredentialPresence::None,
        Some(TaskSourceFailure::CredentialsUnavailable) => {
            TaskSourceCredentialPresence::Unavailable
        }
        _ => TaskSourceCredentialPresence::Present,
    }
}

fn credential_key(source_id: &str) -> Result<SecureCredentialKey, CoreError> {
    SecureCredentialKey::new(JIRA_CREDENTIAL_SERVICE, source_id)
        .ok_or_else(|| CoreError::InvalidParams("sourceId".into()))
}

fn credential_state_wire(presence: TaskSourceCredentialPresence) -> &'static str {
    match presence {
        TaskSourceCredentialPresence::None => "none",
        TaskSourceCredentialPresence::Present => "present",
        TaskSourceCredentialPresence::Invalid => "invalid",
        TaskSourceCredentialPresence::Unavailable => "unavailable",
    }
}

fn set_credential_state(state: &AppState, source_id: &str, presence: TaskSourceCredentialPresence) {
    if let Ok(mut states) = state.task_source_credential_states.lock() {
        states.insert(source_id.to_owned(), presence);
    }
}

fn replace_credential_states(
    state: &AppState,
    source_ids: &[String],
    replacement: TaskSourceCredentialPresence,
) -> Vec<(String, Option<TaskSourceCredentialPresence>)> {
    let Ok(mut states) = state.task_source_credential_states.lock() else {
        return source_ids
            .iter()
            .cloned()
            .map(|source_id| (source_id, None))
            .collect();
    };
    source_ids
        .iter()
        .map(|source_id| {
            let previous = states.insert(source_id.clone(), replacement);
            (source_id.clone(), previous)
        })
        .collect()
}

fn restore_credential_states(
    state: &AppState,
    previous_states: Vec<(String, Option<TaskSourceCredentialPresence>)>,
) {
    let Ok(mut states) = state.task_source_credential_states.lock() else {
        return;
    };
    for (source_id, previous) in previous_states {
        if let Some(previous) = previous {
            states.insert(source_id, previous);
        } else {
            states.remove(&source_id);
        }
    }
}

pub(in crate::app::control) fn forget_credential_state(state: &AppState, source_id: &str) {
    if let Ok(mut states) = state.task_source_credential_states.lock() {
        states.remove(source_id);
    }
}

pub(in crate::app::control) fn credential_error(error: SecureCredentialError) -> CoreError {
    CoreError::Store(error.to_string())
}

pub(super) fn import_policy(value: protocol::TaskSourceImportPolicy) -> &'static str {
    match value {
        protocol::TaskSourceImportPolicy::Review => "review",
        protocol::TaskSourceImportPolicy::AutoAdd => "autoAdd",
    }
}

pub(super) fn refresh_lock(state: &AppState, source_id: &str) -> Arc<Mutex<()>> {
    let mut locks = state
        .task_source_refresh_locks
        .lock()
        .expect("Task Source refresh lock registry");
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(source_id).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(source_id.to_owned(), Arc::downgrade(&lock));
    lock
}

pub(super) async fn publish(state: &AppState, state_revision: u64, observation_sequence: u64) {
    queue_commit_invalidation(
        state,
        CommitImpact::TaskSource,
        state_revision,
        observation_sequence,
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_projection_exposes_only_cached_state() {
        assert_eq!(
            credential_state_wire(TaskSourceCredentialPresence::None),
            "none"
        );
        assert_eq!(
            credential_state_wire(TaskSourceCredentialPresence::Present),
            "present"
        );
        assert_eq!(
            credential_state_wire(TaskSourceCredentialPresence::Invalid),
            "invalid"
        );
        assert_eq!(
            credential_state_wire(TaskSourceCredentialPresence::Unavailable),
            "unavailable"
        );
    }

    /// A store with no usable backend that counts every access.
    #[derive(Default)]
    struct UnavailableStore {
        accesses: std::sync::atomic::AtomicUsize,
    }

    impl SecureCredentialStore for UnavailableStore {
        fn set(
            &self,
            _: &SecureCredentialKey,
            _: &SecureSecret,
        ) -> Result<(), SecureCredentialError> {
            self.accesses.fetch_add(1, Ordering::Relaxed);
            Err(SecureCredentialError::Unavailable)
        }
        fn get(&self, _: &SecureCredentialKey) -> Result<SecureSecret, SecureCredentialError> {
            self.accesses.fetch_add(1, Ordering::Relaxed);
            Err(SecureCredentialError::Unavailable)
        }
        fn delete(&self, _: &SecureCredentialKey) -> Result<(), SecureCredentialError> {
            self.accesses.fetch_add(1, Ordering::Relaxed);
            Err(SecureCredentialError::Unavailable)
        }
    }

    #[test]
    fn escrow_without_credential_keys_never_needs_the_secure_store() {
        let store = UnavailableStore::default();
        let values = escrow_credentials(&store, Vec::new()).unwrap();
        assert!(values.is_empty());
        assert_eq!(store.accesses.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn escrow_of_a_possible_jira_credential_refuses_when_the_store_is_unavailable() {
        let store = UnavailableStore::default();
        let error =
            escrow_credentials(&store, vec![credential_key("jira-source").unwrap()]).unwrap_err();
        assert!(
            matches!(&error, CoreError::Store(message) if message.contains("unavailable")),
            "{error:?}"
        );
    }

    /// A store holding one credential whose delete fails: the escrow must
    /// refuse and leave the credential in place.
    struct UndeletableStore {
        secret: std::sync::Mutex<Option<Vec<u8>>>,
    }

    impl SecureCredentialStore for UndeletableStore {
        fn set(
            &self,
            _: &SecureCredentialKey,
            secret: &SecureSecret,
        ) -> Result<(), SecureCredentialError> {
            *self.secret.lock().unwrap() = Some(secret.expose().to_vec());
            Ok(())
        }
        fn get(&self, _: &SecureCredentialKey) -> Result<SecureSecret, SecureCredentialError> {
            self.secret
                .lock()
                .unwrap()
                .clone()
                .and_then(SecureSecret::new)
                .ok_or(SecureCredentialError::NotFound)
        }
        fn delete(&self, _: &SecureCredentialKey) -> Result<(), SecureCredentialError> {
            Err(SecureCredentialError::Unavailable)
        }
    }

    #[test]
    fn escrow_of_a_stored_jira_credential_refuses_and_keeps_it_when_delete_fails() {
        let store = UndeletableStore {
            secret: std::sync::Mutex::new(Some(b"secret".to_vec())),
        };
        assert!(escrow_credentials(&store, vec![credential_key("jira-source").unwrap()]).is_err());
        assert_eq!(
            store.secret.lock().unwrap().as_deref(),
            Some(b"secret".as_slice())
        );
    }
}

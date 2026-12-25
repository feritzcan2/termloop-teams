use super::{CURRENT_SCHEMA_VERSION, CurrentState, StoreError, validation::validate_current_state};
use termloop_domain::{ResumeFailureReason, SessionKind, SessionRelocationTarget, TaskStatus};

pub(super) fn decode_state(bytes: &[u8]) -> Result<(CurrentState, bool), StoreError> {
    // Refuse unknown layouts before interpreting any records, including recovery files.
    #[derive(serde::Deserialize)]
    struct Header {
        schema_version: u32,
    }
    let invalid = |error: serde_json::Error| StoreError::Io(error.to_string());
    let Header { schema_version } = serde_json::from_slice(bytes).map_err(invalid)?;
    if schema_version != CURRENT_SCHEMA_VERSION {
        return Err(StoreError::UnsupportedSchema(schema_version));
    }
    let mut state: CurrentState = serde_json::from_slice(bytes).map_err(invalid)?;
    let mut repaired = release_deleted_task_archive_targets(&mut state);
    repaired |= release_stale_relocation_receipts(&mut state);
    repaired |= close_archived_open_tasks(&mut state);
    repaired |= sanitize_resume_metadata(&mut state);
    let active: std::collections::HashSet<_> = state
        .configuration_version_selections
        .iter()
        .map(|selection| selection.version_id.as_str())
        .collect();
    let before = state.configuration_versions.len();
    state
        .configuration_versions
        .retain(|version| version.in_history || active.contains(version.id.as_str()));
    repaired |= before != state.configuration_versions.len();
    validate_current_state(&state)?;
    Ok((state, repaired))
}

/// An Agent deleted while a Task archive journal still named it left that
/// journal pointing at a missing Session, and the whole state stopped loading.
/// The deleted Agent has nothing left to suspend or restore, so drop only that
/// target; every other archive invariant still fails validation.
fn release_deleted_task_archive_targets(state: &mut CurrentState) -> bool {
    let mut changed = false;
    for operation in &mut state.task_archive_operations {
        let before = operation.targets.len();
        operation.targets.retain(|target| {
            state
                .sessions
                .iter()
                .any(|session| session.id == target.session_id)
        });
        changed |= operation.targets.len() != before;
    }
    changed
}

/// Archiving used to leave a Task open, so Steward and Playbook reads kept
/// treating put-away work as in flight. Archive now closes the Task and
/// restore reopens it; a Task archived before that is closed the same way.
fn close_archived_open_tasks(state: &mut CurrentState) -> bool {
    let mut changed = false;
    for task in &mut state.tasks {
        if task.archived_at_epoch_ms.is_some() && task.status == TaskStatus::Open {
            task.status = TaskStatus::Closed;
            changed = true;
        }
    }
    changed
}

/// A relocation receipt only proves that its Session still sits at the
/// relocation target. Closing a Task whose checkout was removed used to move
/// the Session to the Project root without dropping the receipt, which left
/// every later write failing whole-state validation. A receipt whose Session
/// has left that target proves nothing, so it is released; a receipt that
/// still matches its Session is kept and validated as before.
fn release_stale_relocation_receipts(state: &mut CurrentState) -> bool {
    let before = state.session_relocation_receipts.len();
    let sessions = &state.sessions;
    state.session_relocation_receipts.retain(|receipt| {
        sessions.iter().any(|session| {
            session.id == receipt.session_id
                && session.process.cwd == receipt.target_cwd
                && (receipt.target != SessionRelocationTarget::TaskWorktree
                    || session.resume_launch_guard.is_some())
        })
    });
    state.session_relocation_receipts.len() != before
}

fn sanitize_resume_metadata(state: &mut CurrentState) -> bool {
    let mut changed = false;
    for session in &mut state.sessions {
        let Some(value) = session.resume_ref.as_ref() else {
            continue;
        };
        if !value.validate() {
            session.resume_ref = None;
            session.lifecycle_state = "resumeFailed".into();
            session.resume_failure = Some(ResumeFailureReason::InvalidResumeRef);
            changed = true;
        } else if session.kind != SessionKind::Agent
            || !value
                .provider
                .matches_agent(session.process.agent_id.as_deref())
        {
            session.lifecycle_state = "resumeFailed".into();
            session.resume_failure = Some(ResumeFailureReason::ProviderMismatch);
            changed = true;
        }
    }
    changed
}

use crate::{CoreError, CoreRuntime};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use termloop_agents::{
    AgentHistoryPreviewRole, AgentHistoryScan, AgentHistoryScanIssue, DiscoveredAgentConversation,
};

mod steward_transcript;

const FULL_CANDIDATES_PER_PROVIDER: usize = 200;
const MAX_CACHED_HISTORY: usize = 100;
const MAX_CACHED_PROJECTS: usize = 32;
const MAX_TASK_AGENT_TAIL_SESSIONS: usize = 8;

#[derive(Clone)]
pub struct SessionHistoryScanPlan {
    project_id: String,
    scope_paths: Vec<String>,
    accounts: Vec<termloop_agents::AgentAccountContext>,
}

pub struct ObservedSessionHistoryScan {
    plan: SessionHistoryScanPlan,
    scan: AgentHistoryScan,
}

impl SessionHistoryScanPlan {
    pub fn observe(self, cancellation: &AtomicBool) -> ObservedSessionHistoryScan {
        ObservedSessionHistoryScan {
            scan: termloop_agents::scan_account_agent_history_cancellable_with_limit(
                &self.accounts,
                cancellation,
                FULL_CANDIDATES_PER_PROVIDER,
            ),
            plan: self,
        }
    }
}

#[derive(Clone)]
struct CachedManagedHistoryEntry {
    session_id: String,
    conversation: DiscoveredAgentConversation,
}

struct CachedProjectHistory {
    managed_entries: Vec<CachedManagedHistoryEntry>,
    issues: HistoryIssueCounts,
    scanned_at_epoch_ms: u64,
    truncated: bool,
}

#[derive(Clone, Copy, Default)]
struct HistoryIssueCounts {
    discovery_unavailable: u64,
    source_unreadable: u64,
    source_unrecognized: u64,
}

#[derive(Default)]
pub(crate) struct SessionHistoryRuntime {
    projects: HashMap<String, CachedProjectHistory>,
}

impl SessionHistoryRuntime {
    pub(crate) fn clear_accounts(&mut self) {
        self.projects.clear();
    }
}
fn same_account_conversation(
    session: &termloop_domain::SessionRecord,
    conversation: &DiscoveredAgentConversation,
) -> bool {
    session.resume_ref.as_ref() == Some(&conversation.resume_ref)
        && session
            .launch_selection
            .account_id
            .as_deref()
            .unwrap_or("default")
            == conversation.account_id
}

impl CoreRuntime {
    pub fn plan_managed_history_scan(
        &self,
        project_id: &str,
    ) -> Result<SessionHistoryScanPlan, CoreError> {
        Ok(SessionHistoryScanPlan {
            project_id: project_id.to_owned(),
            scope_paths: self.session_history_scope_paths(project_id)?,
            accounts: self
                .store
                .agent_accounts()
                .iter()
                .map(|account| {
                    self.resolve_agent_account(
                        account.agent_id.command(),
                        Some(&account.account_id),
                    )
                    .and_then(|context| context.ok_or(CoreError::NotFound))
                })
                .collect::<Result<Vec<_>, _>>()?,
        })
    }

    pub fn complete_managed_history_scan(
        &mut self,
        observed: ObservedSessionHistoryScan,
    ) -> Result<(), CoreError> {
        let current_scope_paths = self.session_history_scope_paths(&observed.plan.project_id)?;
        if current_scope_paths != observed.plan.scope_paths
            || observed.plan.accounts.len() != self.store.agent_accounts().len()
        {
            return Err(CoreError::InvalidParams("projectId".into()));
        }
        let mut managed_entries = Vec::new();
        for conversation in observed.scan.conversations {
            if let Some(session) = self.store.sessions().iter().find(|session| {
                session
                    .resume_ref
                    .as_ref()
                    .is_some_and(|reference| reference.validate())
                    && same_account_conversation(session, &conversation)
            }) && session.project_id == observed.plan.project_id
            {
                managed_entries.push(CachedManagedHistoryEntry {
                    session_id: session.id.clone(),
                    conversation,
                });
            }
        }
        managed_entries.sort_by(|left, right| {
            right
                .conversation
                .updated_at_epoch_ms
                .cmp(&left.conversation.updated_at_epoch_ms)
        });
        let truncated =
            observed.scan.candidate_limit_reached || managed_entries.len() > MAX_CACHED_HISTORY;
        managed_entries.truncate(MAX_CACHED_HISTORY);
        let issues = issue_counts(&observed.scan.issues);
        if !self
            .session_history
            .projects
            .contains_key(&observed.plan.project_id)
            && self.session_history.projects.len() >= MAX_CACHED_PROJECTS
            && let Some(oldest) = self
                .session_history
                .projects
                .iter()
                .min_by_key(|(_, cached)| cached.scanned_at_epoch_ms)
                .map(|(project_id, _)| project_id.clone())
        {
            self.session_history.projects.remove(&oldest);
        }
        self.session_history.projects.insert(
            observed.plan.project_id.clone(),
            CachedProjectHistory {
                managed_entries,
                issues,
                scanned_at_epoch_ms: termloop_platform::current_epoch_ms(),
                truncated,
            },
        );
        Ok(())
    }

    /// Returns only bounded provider-authored message tails for ordinary Agent
    /// Sessions whose current Project-scoped cwd projects into this Task's
    /// worktree. Session identity remains Project-scoped; this is a derived
    /// evidence view, not Task parentage or a durable transcript.
    pub fn task_agent_transcript_tail_projection_for_executor(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Value, CoreError> {
        let task = self
            .store
            .tasks()
            .iter()
            .find(|task| task.id == task_id && task.project_id == project_id)
            .ok_or(CoreError::NotFound)?;
        let Some(worktree) = task.worktree.as_ref() else {
            return Ok(task_agent_tail_unavailable(
                task_id,
                "taskWorktreeUnavailable",
            ));
        };
        let Ok(worktree_key) = crate::task_worktree::comparison_key(Path::new(&worktree.path))
        else {
            return Ok(task_agent_tail_unavailable(
                task_id,
                "taskWorktreeUnreadable",
            ));
        };
        let assistant_session_ids = self
            .store
            .steward_configurations()
            .iter()
            .filter(|configuration| configuration.project_id == project_id)
            .filter_map(|configuration| configuration.executor_session_id.as_deref())
            .collect::<std::collections::HashSet<_>>();
        let cached = self.session_history.projects.get(project_id);
        let mut sessions = self
            .store
            .sessions()
            .iter()
            .filter(|session| {
                session.project_id == project_id
                    && session.kind == termloop_domain::SessionKind::Agent
                    && session.ask_to_source_session_id.is_none()
                    && session.improver_target.is_none()
                    && !assistant_session_ids.contains(session.id.as_str())
                    && crate::task_worktree::comparison_key(Path::new(&session.process.cwd))
                        .is_ok_and(|session_key| worktree_key.contains_or_equals(&session_key))
            })
            .map(|session| {
                let conversation = session.resume_ref.as_ref().and_then(|resume_ref| {
                    cached.and_then(|cached| {
                        cached.managed_entries.iter().find(|entry| {
                            entry.session_id == session.id
                                && &entry.conversation.resume_ref == resume_ref
                        })
                    })
                });
                let updated_at_epoch_ms = conversation
                    .map(|entry| entry.conversation.updated_at_epoch_ms)
                    .unwrap_or(0);
                let value = if let Some(entry) = conversation {
                    json!({
                        "sessionId": session.id,
                        "status": "available",
                        "provider": entry.conversation.agent_id,
                        "updatedAtEpochMs": entry.conversation.updated_at_epoch_ms,
                        "messages": history_messages_json(&entry.conversation.tail_messages),
                    })
                } else {
                    json!({
                        "sessionId": session.id,
                        "status": "unavailable",
                        "provider": session.process.agent_id,
                        "updatedAtEpochMs": null,
                        "messages": [],
                    })
                };
                (updated_at_epoch_ms, session.id.as_str(), value)
            })
            .collect::<Vec<_>>();
        sessions.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(right.1)));
        let session_limit_reached = sessions.len() > MAX_TASK_AGENT_TAIL_SESSIONS;
        sessions.truncate(MAX_TASK_AGENT_TAIL_SESSIONS);
        let sessions = sessions
            .into_iter()
            .map(|(_, _, value)| value)
            .collect::<Vec<_>>();
        let available = sessions
            .iter()
            .any(|session| session["status"] == "available");
        let Some(cached) = cached else {
            return Ok(json!({
                "taskId": task_id,
                "status": "unavailable",
                "reason": "historyNotScanned",
                "sessions": sessions,
                "sessionLimitReached": session_limit_reached,
                "candidateLimitReached": false,
            }));
        };
        Ok(json!({
            "taskId": task_id,
            "status": if available { "available" } else { "unavailable" },
            "reason": if sessions.is_empty() {
                Some("noTaskAgentSessions")
            } else if available {
                None
            } else {
                Some("transcriptUnavailable")
            },
            "sessions": sessions,
            "sessionLimitReached": session_limit_reached,
            "candidateLimitReached": cached.truncated,
            "scanIssues": {
                "discoveryUnavailable": cached.issues.discovery_unavailable,
                "sourceUnreadable": cached.issues.source_unreadable,
                "sourceUnrecognized": cached.issues.source_unrecognized,
            },
        }))
    }

    fn session_history_scope_paths(&self, project_id: &str) -> Result<Vec<String>, CoreError> {
        let project = self
            .store
            .projects()
            .iter()
            .find(|project| project.id == project_id)
            .ok_or(CoreError::NotFound)?;
        let mut paths = vec![project.folder_path.clone()];
        paths.extend(
            self.store
                .tasks()
                .iter()
                .filter(|task| task.project_id == project_id)
                .filter_map(|task| task.worktree.as_ref().map(|worktree| worktree.path.clone())),
        );
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
fn history_messages_json(messages: &[termloop_agents::AgentHistoryPreviewMessage]) -> Vec<Value> {
    messages
        .iter()
        .map(|message| {
            json!({
                "role": match message.role {
                    AgentHistoryPreviewRole::User => "user",
                    AgentHistoryPreviewRole::Assistant => "assistant",
                },
                "text": message.text,
            })
        })
        .collect()
}

fn task_agent_tail_unavailable(task_id: &str, reason: &str) -> Value {
    json!({
        "taskId": task_id,
        "status": "unavailable",
        "reason": reason,
        "sessions": [],
        "sessionLimitReached": false,
        "candidateLimitReached": false,
    })
}

fn issue_counts(issues: &[AgentHistoryScanIssue]) -> HistoryIssueCounts {
    let mut counts = HistoryIssueCounts::default();
    for issue in issues {
        match issue {
            AgentHistoryScanIssue::HomeUnavailable
            | AgentHistoryScanIssue::ClaudeDiscoveryUnavailable
            | AgentHistoryScanIssue::CodexDiscoveryUnavailable => counts.discovery_unavailable += 1,
            AgentHistoryScanIssue::SourceUnreadable => counts.source_unreadable += 1,
            AgentHistoryScanIssue::SourceUnrecognized => counts.source_unrecognized += 1,
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use termloop_agents::{AgentHistoryPreviewMessage, AgentHistoryPreviewRole};
    use termloop_domain::{
        ManagedWorktreeProof, NormalizedWorktreeSpec, ProcessDescriptor, ProvisioningBranchMode,
        ProvisioningStage, ResumeProvider, ResumeRef, SessionKind, SessionRecord,
        TaskBranchBinding, TaskRecord, TaskStatus, TaskWorktreeBinding,
        WorktreeProvisioningOperation,
    };
    use termloop_store::{BeginProvisioningOutcome, ProvisioningCommit, Store};
    use termloop_terminal::TerminalService;
    use uuid::Uuid;

    fn fixture() -> (
        CoreRuntime,
        String,
        String,
        std::path::PathBuf,
        DiscoveredAgentConversation,
    ) {
        let root = std::env::temp_dir().join(format!(
            "termloop-session-history-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        let provider_root = root.join("provider-history");
        std::fs::create_dir_all(&provider_root).unwrap();
        let source_path = provider_root.join("conversation.jsonl");
        std::fs::write(&source_path, b"{\"type\":\"fixture\"}\n").unwrap();
        let source =
            termloop_platform::discover_bounded_history_files(&provider_root, "jsonl", 0, 1)
                .unwrap()
                .pop()
                .unwrap();
        let slices = termloop_platform::read_bounded_history_file_slices(&source, 32, 32).unwrap();
        let checkout = root.join("checkout");
        std::fs::create_dir_all(&checkout).unwrap();
        let authority = termloop_store::issue_core_write_authority_for_composition();
        let store = Store::open(root.join("state.json")).unwrap();
        let mut runtime =
            CoreRuntime::new(store, authority, TerminalService::default(), 1).unwrap();
        let project = runtime
            .handle(
                "project.create",
                json!({"name":"History","folderPath":checkout}),
            )
            .unwrap();
        let project_id = project["id"].as_str().unwrap().to_owned();
        let native_id = Uuid::new_v4().to_string();
        let conversation = DiscoveredAgentConversation {
            account_id: "default".into(),
            resume_ref: ResumeRef::for_provider(ResumeProvider::Claude, native_id.clone()).unwrap(),
            agent_id: "claude".into(),
            title: "A deliberately long external conversation title that must be bounded before it becomes a TermLoop Session name".into(),
            cwd: checkout.display().to_string(),
            branch: Some("task/history".into()),
            model: Some("sonnet".into()),
            updated_at_epoch_ms: slices.modified_at_epoch_ms,
            preview_messages: vec![AgentHistoryPreviewMessage {
                role: AgentHistoryPreviewRole::User,
                text: "Inspect the release pipeline".into(),
            }],
            tail_messages: vec![
                AgentHistoryPreviewMessage {
                    role: AgentHistoryPreviewRole::User,
                    text: "Please finish the release pipeline".into(),
                },
                AgentHistoryPreviewMessage {
                    role: AgentHistoryPreviewRole::Assistant,
                    text: "Implemented it; focused tests passed.".into(),
                },
            ],
            source,
            source_modified_at_epoch_ms: slices.modified_at_epoch_ms,
            source_size_bytes: slices.size_bytes,
            source_window_sha256: slices.window_sha256,
        };
        (runtime, project_id, native_id, root, conversation)
    }

    fn provision_task_worktree(
        runtime: &mut CoreRuntime,
        project_id: &str,
        root: &Path,
        task_id: &str,
    ) -> String {
        let project_id = project_id.to_owned();
        let worktree = root.join(format!("{task_id}-worktree"));
        std::fs::create_dir_all(&worktree).unwrap();
        let worktree = worktree.to_string_lossy().into_owned();
        runtime
            .store
            .insert_task(
                &runtime.write_authority,
                TaskRecord {
                    id: task_id.into(),
                    project_id: project_id.clone(),
                    title: "Finish release pipeline".into(),
                    brief: None,
                    developer_notes: vec![],
                    status: TaskStatus::Open,
                    archived_at_epoch_ms: None,
                    branch: None,
                    worktree: None,
                    worktree_generation: 0,
                    steward_brief_markdown: String::new(),
                    steward_brief_revision: 1,
                    rank: 1,
                    created_at_epoch_ms: 1,
                    updated_at_epoch_ms: 1,
                },
            )
            .unwrap();
        let repository_root = root.to_string_lossy().into_owned();
        let operation_id = "provision-task-agent-tail";
        let spec = NormalizedWorktreeSpec {
            version: 1,
            repository_root: repository_root.clone(),
            repository_common_dir: format!("{repository_root}/.git"),
            destination_path: worktree.clone(),
            branch_name: "task/release".into(),
            branch_mode: ProvisioningBranchMode::Create,
            base_ref: Some("refs/heads/main".into()),
            base_oid: Some("a".repeat(40)),
        };
        assert!(matches!(
            runtime
                .store
                .begin_task_worktree_provisioning(
                    &runtime.write_authority,
                    WorktreeProvisioningOperation {
                        operation_id: operation_id.into(),
                        task_id: task_id.into(),
                        project_id: project_id.clone(),
                        spec: spec.clone(),
                        stage: ProvisioningStage::Reserved,
                        created_branch_ref: false,
                        failure: None,
                        started_at_epoch_ms: 2,
                        updated_at_epoch_ms: 2,
                    },
                )
                .unwrap(),
            BeginProvisioningOutcome::Started(_)
        ));
        runtime
            .store
            .advance_task_worktree_provisioning(
                &runtime.write_authority,
                task_id,
                operation_id,
                ProvisioningStage::WorktreeAdded,
                true,
                3,
            )
            .unwrap();
        runtime
            .store
            .commit_task_worktree_provisioning(
                &runtime.write_authority,
                task_id,
                operation_id,
                ProvisioningCommit {
                    branch: TaskBranchBinding {
                        repository_root: repository_root.clone(),
                        name: "task/release".into(),
                    },
                    worktree: TaskWorktreeBinding {
                        path: worktree.clone(),
                    },
                    proof: ManagedWorktreeProof {
                        task_id: task_id.into(),
                        operation_id: operation_id.into(),
                        worktree_generation: 0,
                        normalized_spec_version: 1,
                        normalized_spec: spec,
                        repository_common_dir: format!("{repository_root}/.git"),
                        registered_worktree_path: worktree.clone(),
                        branch_ref: "refs/heads/task/release".into(),
                    },
                    updated_at_epoch_ms: 4,
                },
            )
            .unwrap();
        runtime
            .store
            .clear_task_worktree_provisioning(&runtime.write_authority, task_id, operation_id)
            .unwrap();
        worktree
    }

    #[test]
    fn task_agent_tail_is_scoped_to_ordinary_sessions_in_the_task_worktree() {
        let (mut runtime, project_id, native_id, root, mut conversation) = fixture();
        let task_id = "task-with-agent";
        let worktree = provision_task_worktree(&mut runtime, &project_id, &root, task_id);
        conversation.cwd = worktree.clone();
        let session_id = "task-agent-session";
        runtime
            .store
            .insert_session(
                &runtime.write_authority,
                SessionRecord {
                    id: session_id.into(),
                    project_id: project_id.clone(),
                    name: Some("Developer".into()),
                    kind: SessionKind::Agent,
                    process: ProcessDescriptor {
                        program: "claude".into(),
                        args: Vec::new(),
                        cwd: worktree.clone(),
                        agent_id: Some("claude".into()),
                        template_ref: Some("builtin.agent.task-kickoff".into()),
                        template_version: Some(7),
                    },
                    launch_selection: Default::default(),
                    lifecycle_state: "running".into(),
                    runtime_epoch: 1,
                    archived_at_epoch_ms: None,
                    ask_to_source_session_id: None,
                    fork_source_session_id: None,
                    run_configuration_id: None,
                    improver_target: None,
                    ask_to_continuation: None,
                    resume_ref: Some(conversation.resume_ref.clone()),
                    resume_launch_guard: None,
                    resume_failure: None,
                    hidden_in_archive: false,
                },
            )
            .unwrap();
        let legacy_steward_session_id = "legacy-steward-task-agent";
        runtime
            .store
            .insert_session(
                &runtime.write_authority,
                SessionRecord {
                    id: legacy_steward_session_id.into(),
                    project_id: project_id.clone(),
                    name: Some("Legacy Steward Agent".into()),
                    kind: SessionKind::Agent,
                    process: ProcessDescriptor {
                        program: "claude".into(),
                        args: Vec::new(),
                        cwd: worktree.clone(),
                        agent_id: Some("claude".into()),
                        template_ref: Some("builtin.steward.task-assignment".into()),
                        template_version: Some(1),
                    },
                    launch_selection: Default::default(),
                    lifecycle_state: "running".into(),
                    runtime_epoch: 1,
                    archived_at_epoch_ms: None,
                    ask_to_source_session_id: None,
                    fork_source_session_id: None,
                    run_configuration_id: None,
                    improver_target: None,
                    ask_to_continuation: None,
                    resume_ref: None,
                    resume_launch_guard: None,
                    resume_failure: None,
                    hidden_in_archive: false,
                },
            )
            .unwrap();
        runtime
            .store
            .insert_session(
                &runtime.write_authority,
                SessionRecord {
                    id: "helper-in-task-worktree".into(),
                    project_id: project_id.clone(),
                    name: Some("Helper".into()),
                    kind: SessionKind::Agent,
                    process: ProcessDescriptor {
                        program: "claude".into(),
                        args: Vec::new(),
                        cwd: worktree,
                        agent_id: Some("claude".into()),
                        template_ref: Some("builtin.agent.ask-to-helper".into()),
                        template_version: Some(1),
                    },
                    launch_selection: Default::default(),
                    lifecycle_state: "running".into(),
                    runtime_epoch: 1,
                    archived_at_epoch_ms: None,
                    ask_to_source_session_id: Some(session_id.into()),
                    fork_source_session_id: None,
                    run_configuration_id: None,
                    improver_target: None,
                    ask_to_continuation: None,
                    resume_ref: None,
                    resume_launch_guard: None,
                    resume_failure: None,
                    hidden_in_archive: false,
                },
            )
            .unwrap();
        let mut unrelated = conversation.clone();
        unrelated.account_id = "unrelated-account".into();
        let plan = runtime.plan_managed_history_scan(&project_id).unwrap();
        runtime
            .complete_managed_history_scan(ObservedSessionHistoryScan {
                plan,
                scan: AgentHistoryScan {
                    conversations: vec![unrelated, conversation],
                    issues: Vec::new(),
                    candidate_limit_reached: false,
                },
            })
            .unwrap();

        assert_eq!(
            runtime.session_history.projects[&project_id]
                .managed_entries
                .len(),
            1
        );
        let tail = runtime
            .task_agent_transcript_tail_projection_for_executor(&project_id, task_id)
            .unwrap();
        assert_eq!(tail["status"], "available");
        let tail_sessions = tail["sessions"].as_array().unwrap();
        assert_eq!(tail_sessions.len(), 2);
        let developer_tail = tail_sessions
            .iter()
            .find(|session| session["sessionId"] == session_id)
            .unwrap();
        assert_eq!(
            developer_tail["messages"][1]["text"],
            "Implemented it; focused tests passed."
        );
        let coordination = runtime
            .task_coordination_agent_projection_for_executor(&project_id, task_id)
            .unwrap();
        assert_eq!(coordination["state"], "selected");
        assert_eq!(coordination["sessionId"], session_id);
        assert_eq!(coordination["reason"], "preferredNonStewardTaskAgent");
        assert!(
            runtime
                .ensure_task_agent_request_target_for_executor(&project_id, task_id, session_id)
                .is_ok()
        );
        assert!(matches!(
            runtime.ensure_task_agent_request_target_for_executor(
                &project_id,
                task_id,
                legacy_steward_session_id,
            ),
            Err(CoreError::CapabilityDenied)
        ));
        assert!(matches!(
            runtime.ensure_task_agent_request_target_for_executor(
                &project_id,
                task_id,
                "helper-in-task-worktree",
            ),
            Err(CoreError::CapabilityDenied)
        ));
        assert!(matches!(
            runtime
                .ensure_task_agent_request_target_for_executor(&project_id, task_id, &native_id,),
            Err(CoreError::CapabilityDenied)
        ));
        assert!(!tail.to_string().contains("helper-in-task-worktree"));
        assert!(!tail.to_string().contains("provider-history"));
        let _ = std::fs::remove_dir_all(root);
    }

    fn agent_session(
        id: &str,
        project_id: &str,
        cwd: &str,
        resume_ref: Option<ResumeRef>,
        improver_target: Option<termloop_domain::ImproverSessionTarget>,
    ) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            project_id: project_id.into(),
            name: None,
            kind: SessionKind::Agent,
            process: ProcessDescriptor {
                program: "claude".into(),
                args: Vec::new(),
                cwd: cwd.into(),
                agent_id: Some("claude".into()),
                template_ref: Some("builtin.agent.interactive".into()),
                template_version: Some(1),
            },
            launch_selection: Default::default(),
            lifecycle_state: "running".into(),
            runtime_epoch: 1,
            archived_at_epoch_ms: None,
            ask_to_source_session_id: None,
            fork_source_session_id: None,
            run_configuration_id: None,
            improver_target,
            ask_to_continuation: None,
            resume_ref,
            resume_launch_guard: None,
            resume_failure: None,
            hidden_in_archive: false,
        }
    }

    #[test]
    fn improver_reads_only_its_own_projects_steward_transcript_tail() {
        use termloop_domain::{ImproverSessionTarget, ImproverSessionTargetKind};
        let (mut runtime, project_id, native_id, root, conversation) = fixture();
        let cwd = conversation.cwd.clone();
        let target = ImproverSessionTarget {
            target_kind: ImproverSessionTargetKind::RoutineInstructions,
            target_id: Some("routine-1".into()),
        };
        let other_target = ImproverSessionTarget {
            target_kind: ImproverSessionTargetKind::StewardInstructions,
            target_id: None,
        };
        runtime
            .store
            .insert_session(
                &runtime.write_authority,
                SessionRecord {
                    process: ProcessDescriptor {
                        template_ref: Some("builtin.improver.routine-instructions".into()),
                        ..agent_session("improver", &project_id, &cwd, None, None).process
                    },
                    ..agent_session("improver", &project_id, &cwd, None, Some(target.clone()))
                },
            )
            .unwrap();
        assert_eq!(
            runtime
                .improver_diagnostics_project("improver", &target)
                .unwrap(),
            project_id
        );
        assert!(matches!(
            runtime.improver_diagnostics_project("improver", &other_target),
            Err(CoreError::CapabilityDenied)
        ));
        assert!(matches!(
            runtime.improver_diagnostics_project("missing", &target),
            Err(CoreError::CapabilityDenied)
        ));

        let unconfigured = runtime
            .steward_transcript_tail_projection_for_improver(&project_id)
            .unwrap();
        assert_eq!(unconfigured["status"], "unavailable");
        assert_eq!(unconfigured["reason"], "stewardNotConfigured");

        runtime
            .store
            .insert_session(
                &runtime.write_authority,
                agent_session(
                    "steward",
                    &project_id,
                    &cwd,
                    Some(conversation.resume_ref.clone()),
                    None,
                ),
            )
            .unwrap();
        let revision = runtime.store.revision();
        runtime
            .store
            .set_steward_configuration(
                &runtime.write_authority,
                termloop_domain::StewardConfiguration {
                    project_id: project_id.clone(),
                    agent_id: termloop_domain::StewardAgentId::Claude,
                    model: "default".into(),
                    permission: "default".into(),
                    reasoning: "default".into(),
                    playbook_evaluator: Default::default(),
                    auto_compaction: Default::default(),
                    enabled: true,
                    system_prompt: String::new(),
                    executor_session_id: Some("steward".into()),
                    generation: 1,
                    updated_at_epoch_ms: 1,
                    always_approved_actions: Vec::new(),
                },
                revision,
            )
            .unwrap();
        let not_scanned = runtime
            .steward_transcript_tail_projection_for_improver(&project_id)
            .unwrap();
        assert_eq!(not_scanned["reason"], "historyNotScanned");
        assert_eq!(not_scanned["sessionId"], "steward");

        let plan = runtime.plan_managed_history_scan(&project_id).unwrap();
        let source_path = conversation.source.path().display().to_string();
        runtime
            .complete_managed_history_scan(ObservedSessionHistoryScan {
                plan,
                scan: AgentHistoryScan {
                    conversations: vec![conversation],
                    issues: Vec::new(),
                    candidate_limit_reached: false,
                },
            })
            .unwrap();
        let tail = runtime
            .steward_transcript_tail_projection_for_improver(&project_id)
            .unwrap();
        assert_eq!(tail["status"], "available");
        assert_eq!(tail["sessionId"], "steward");
        assert_eq!(
            tail["messages"][1]["text"],
            "Implemented it; focused tests passed."
        );
        assert!(!tail.to_string().contains(&source_path));
        assert!(!tail.to_string().contains(&native_id));
        let _ = std::fs::remove_dir_all(root);
    }
}

mod agent_library;
mod current_cleanup;
mod current_companion_supervisor;
mod current_git_host;
mod current_integration;
mod current_launch;
mod current_mcp;
mod current_playbook;
mod current_playbook_evaluation;
mod current_steward;
mod current_steward_authority;
mod current_task_source;
mod current_tracker;
mod current_worktree;

use termloop_contract::current::{
    COMPANION_METHODS, CONTRACT_IDENTITY, ControlRequest, METHODS, READ_ONLY_METHODS,
    validate_method_params, validate_method_result,
};

#[test]
fn generated_envelope_rejects_unknown_fields() {
    let message = serde_json::json!({
        "id": "1",
        "protocolVersion": CONTRACT_IDENTITY,
        "token": "x".repeat(64),
        "method": "system.ping",
        "params": {},
        "unexpected": true
    });
    assert!(serde_json::from_value::<ControlRequest>(message).is_err());
}

#[test]
fn task_automation_workflows_require_a_worktree_and_exclude_single_agent_settings() {
    let common = serde_json::json!({
        "workflowId":"workflow-1", "worktreePrefix":"feature",
        "baseRef":"refs/remotes/origin/develop", "agentId":null,
        "model":null, "permission":null, "reasoning":null, "kickoffMessage":null
    });
    for (method, extra, mode_key, disabled_mode) in [
        (
            "project.taskAutomationSet",
            serde_json::json!({"projectId":"project-1", "createWorktree":true, "expectedRevision":1}),
            "createWorktree",
            serde_json::json!(false),
        ),
        (
            "task.create",
            serde_json::json!({"projectId":"project-1", "title":"Build", "worktreeIntent":"provision"}),
            "worktreeIntent",
            serde_json::json!("inherit"),
        ),
    ] {
        let mut params = common.clone();
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(
            validate_method_params(method, &params),
            "valid workflow for {method}"
        );
        for (field, value) in [
            (mode_key, disabled_mode),
            ("agentId", serde_json::json!("codex")),
            ("model", serde_json::json!("default")),
            ("permission", serde_json::json!("plan")),
            ("reasoning", serde_json::json!("high")),
            ("kickoffMessage", serde_json::json!("Start")),
            ("workflowId", serde_json::json!("x".repeat(65))),
        ] {
            let mut invalid = params.clone();
            invalid[field] = value;
            assert!(
                !validate_method_params(method, &invalid),
                "{method} must reject {field}"
            );
        }
        params.as_object_mut().unwrap().remove("workflowId");
        assert!(
            validate_method_params(method, &params),
            "older worktree-only clients remain compatible"
        );
    }
}

#[test]
fn project_task_automation_is_strict_and_revision_checked() {
    assert!(METHODS.contains(&"project.taskAutomationGet"));
    assert!(METHODS.contains(&"project.taskAutomationSet"));
    assert!(READ_ONLY_METHODS.contains(&"project.taskAutomationGet"));
    assert!(!READ_ONLY_METHODS.contains(&"project.taskAutomationSet"));
    assert!(validate_method_params(
        "project.taskAutomationSet",
        &serde_json::json!({
            "projectId":"project-1", "createWorktree":true,
            "worktreePrefix":"termloop",
            "baseRef":"refs/remotes/origin/development",
            "agentId":"codex", "model":"gpt-5.6-sol",
            "permission":"bypassPermissions",
            "reasoning":"high", "kickoffMessage":"Implement and verify.",
            "expectedRevision":1
        })
    ));
    assert!(!validate_method_params(
        "project.taskAutomationSet",
        &serde_json::json!({
            "projectId":"project-1", "createWorktree":true,
            "worktreePrefix":"termloop", "baseRef":null,
            "agentId":null, "model":null, "permission":null,
            "reasoning":null, "kickoffMessage":null,
            "expectedRevision":1
        })
    ));
    assert!(!validate_method_params(
        "project.taskAutomationSet",
        &serde_json::json!({
            "projectId":"project-1", "createWorktree":false,
            "worktreePrefix":"termloop",
            "baseRef":null,
            "agentId":"codex", "model":"gpt-5.6-sol",
            "permission":"bypassPermissions",
            "reasoning":"high", "kickoffMessage":null,
            "expectedRevision":1
        })
    ));
}

#[test]
fn desktop_actions_are_absent_from_teams_control() {
    use termloop_contract::current::{METHODS, validate_method_params};
    for method in [
        "mcp.toolSettingsGet",
        "mcp.toolDescriptionUpdate",
        "mcp.toolDescriptionReset",
        "skill.catalogGet",
        "skill.deploymentSet",
        "skill.definitionGet",
        "skill.definitionSave",
        "skill.definitionCreate",
        "skill.packageGet",
        "skill.packageCreate",
        "task.inspectWorktreeRepair",
        "task.repairWorktree",
        "task.forgetStaleWorktree",
        "task.discardStaleWorktree",
        "task.dismissWorktreeRepair",
        "task.dismissWorktreeProvisioning",
        "task.updateDeveloperNotes",
        "task.finalizeClosedWorktreeRemoval",
        "task.deleteArchived",
        "task.previewAgent",
        "task.launchAgent",
        "project.previewWorkflow",
        "project.launchWorkflow",
        "task.previewWorkflow",
        "task.launchWorkflow",
        "session.jiraTaskProposalApprove",
        "session.jiraTaskProposalRespond",
        "agent.profileList",
        "workflow.configurationList",
        "workflow.configurationCreate",
        "workflow.configurationUpdate",
        "workflow.configurationDelete",
        "workflow.executionCancel",
        "routine.configurationList",
        "routine.configurationCreate",
        "routine.configurationUpdate",
        "routine.contextUpdate",
        "routine.configurationDelete",
        "routine.runtimeList",
        "routine.runNow",
        "taskSource.boardList",
        "taskSource.boardListStored",
        "taskSource.statusList",
        "taskSource.statusListStored",
        "taskSource.create",
        "taskSource.update",
        "taskSource.credentialsSet",
        "taskSource.candidateImport",
        "taskSource.candidateIgnore",
        "taskSource.candidateUnignore",
        "companion.transcriptAppend",
        "companion.proposalRespond",
        "companion.suggestionAccept",
        "companion.transcriptList",
        "companion.transcriptClear",
        "gitHost.pullRequestChangeList",
        "integration.azureDevOpsTokenSet",
        "gitHost.pullRequestDiff",
        "gitHost.repositoryPullRequestList",
        "agent.libraryGet",
        "agent.forkSettingsGet",
        "agent.forkSettingsSet",
        "agent.profileCreate",
        "agent.profileUpdate",
        "agent.profileDelete",
        "agent.profileFavorite",
        "workflow.creatorPreview",
        "workflow.creatorLaunch",
        "workflow.creatorDraftGet",
        "agent.creatorPreview",
        "agent.creatorLaunch",
        "system.keepAwake.get",
        "system.keepAwake.set",
        "attachment.beginUpload",
        "session.requestAskTo",
        "session.requestHandoverTo",
        "session.pasteImage",
        "project.worktreeSummary",
        "project.worktreeChangeList",
        "project.worktreeDiff",
        "project.worktreePreImage",
        "task.worktreeChangeList",
        "task.worktreeDiff",
        "task.worktreePreImage",
        "task.branchCommitSummaryList",
        "task.branchCommitList",
        "task.branchCommitChangeList",
        "task.branchCommitDiff",
        "task.branchCommitPreImage",
        "task.startRun",
        "task.restartRun",
        "project.startRun",
        "project.restartRun",
        "session.previewAgent",
        "session.launchAgent",
        "session.repairProviderHistory",
        "session.conversationRead",
        "session.previewResumeAgent",
        "session.resumeAgent",
        "session.switchAgentAccount",
        "session.restartAgent",
        "runConfiguration.list",
        "runConfiguration.create",
        "runConfiguration.update",
        "runConfiguration.delete",
        "run.runtimeList",
        "quickAction.preview",
        "quickAction.launch",
        "session.historyList",
        "session.historyPreview",
        "session.previewHistoryResumeAgent",
        "session.resumeHistoryAgent",
    ] {
        assert!(!METHODS.contains(&method), "{method}");
        assert!(!READ_ONLY_METHODS.contains(&method), "{method}");
        assert!(!COMPANION_METHODS.contains(&method), "{method}");
        assert!(
            !validate_method_params(method, &serde_json::json!({})),
            "{method}"
        );
    }
    for method in ["companion.stewardWake", "task.provisionWorktree"] {
        assert!(METHODS.contains(&method), "{method}");
    }
}

#[test]
fn agent_plan_projection_is_bounded_and_hook_input_is_strict() {
    let steps = serde_json::json!([
        { "text": "Inspect the flow", "status": "completed" },
        { "text": "Implement the projection", "status": "inProgress" },
        { "text": "Run focused tests", "status": "pending" }
    ]);
    assert!(validate_method_params(
        "agent.observe",
        &serde_json::json!({
            "sessionId": "session-1",
            "observationProtocolVersion": 1,
            "transport": "launchScopedHook",
            "eventName": "PreToolUse",
            "plan": { "kind": "replace", "explanation": null, "steps": steps }
        })
    ));
    assert!(validate_method_result(
        "agent.statusList",
        &serde_json::json!([{
            "sessionId": "session-1",
            "status": "working",
            "source": "hook",
            "observedAtEpochMs": 10,
            "plan": {
                "source": "claudeHook",
                "explanation": null,
                "steps": steps,
                "updatedAtEpochMs": 10
            }
        }])
    ));
    assert!(!validate_method_params(
        "agent.observe",
        &serde_json::json!({
            "sessionId": "session-1",
            "observationProtocolVersion": 1,
            "transport": "launchScopedHook",
            "eventName": "PreToolUse",
            "plan": {
                "source": "claudeHook",
                "explanation": null,
                "steps": []
            }
        })
    ));
    assert!(!validate_method_params(
        "agent.observe",
        &serde_json::json!({
            "sessionId": "session-1",
            "observationProtocolVersion": 1,
            "transport": "launchScopedHook",
            "eventName": "PreToolUse",
            "plan": {
                "kind": "replace",
                "explanation": null,
                "steps": [{ "text": "x".repeat(513), "status": "pending" }]
            }
        })
    ));
}

#[test]
fn contract_identity_and_capability_registry_are_generated() {
    assert_eq!(CONTRACT_IDENTITY.len(), 71);
    assert!(CONTRACT_IDENTITY.starts_with("sha256:"));
    assert!(METHODS.contains(&"project.create"));
    assert!(METHODS.contains(&"project.listLocalBranches"));
    assert!(METHODS.contains(&"project.updateDetails"));
    assert!(METHODS.contains(&"project.delete"));
    assert!(READ_ONLY_METHODS.contains(&"project.list"));
    assert!(READ_ONLY_METHODS.contains(&"task.list"));
    assert!(!READ_ONLY_METHODS.contains(&"project.create"));
    assert!(!READ_ONLY_METHODS.contains(&"project.listLocalBranches"));
    assert!(!READ_ONLY_METHODS.contains(&"project.updateDetails"));
    assert!(!READ_ONLY_METHODS.contains(&"project.delete"));
    assert!(!READ_ONLY_METHODS.contains(&"task.create"));
    assert!(!COMPANION_METHODS.contains(&"companion.transcriptAppend"));
    assert!(!COMPANION_METHODS.contains(&"companion.transcriptList"));
    assert!(!COMPANION_METHODS.contains(&"companion.transcriptClear"));
    assert!(READ_ONLY_METHODS.contains(&"steward.configurationGet"));
    assert!(!COMPANION_METHODS.contains(&"steward.configurationGet"));
    assert!(!COMPANION_METHODS.contains(&"steward.configurationSet"));
    assert!(METHODS.contains(&"task.bindBranch"));
    assert!(!READ_ONLY_METHODS.contains(&"task.bindBranch"));
    assert!(METHODS.contains(&"task.provisionWorktree"));
    assert!(!READ_ONLY_METHODS.contains(&"task.provisionWorktree"));
    // Graceful daemon shutdown stays a Full-scope command.
    assert!(METHODS.contains(&"system.shutdown"));
    assert!(!READ_ONLY_METHODS.contains(&"system.shutdown"));
    assert!(!COMPANION_METHODS.contains(&"system.shutdown"));
    assert!(validate_method_params(
        "system.shutdown",
        &serde_json::json!({})
    ));
    assert!(!validate_method_params(
        "system.shutdown",
        &serde_json::json!({ "force": true })
    ));
    assert!(validate_method_result(
        "system.shutdown",
        &serde_json::json!({ "accepted": true })
    ));
    assert!(!validate_method_result(
        "system.shutdown",
        &serde_json::json!({ "accepted": false })
    ));
}

#[test]
fn generated_method_params_reject_missing_extra_and_wrong_types() {
    assert!(validate_method_params(
        "project.create",
        &serde_json::json!({ "name": "Demo", "folderPath": "/tmp/demo" })
    ));
    assert!(!validate_method_params(
        "project.create",
        &serde_json::json!({ "name": "Demo" })
    ));
    assert!(!validate_method_params(
        "project.create",
        &serde_json::json!({ "name": "Demo", "folderPath": "/tmp/demo", "extra": true })
    ));
    assert!(validate_method_params(
        "project.updateDetails",
        &serde_json::json!({
            "projectId": "p1",
            "name": "Demo",
            "folderPath": "/tmp/demo"
        })
    ));
    assert!(!validate_method_params(
        "project.updateDetails",
        &serde_json::json!({ "projectId": "p1", "name": "Demo" })
    ));
    assert!(!validate_method_params(
        "project.delete",
        &serde_json::json!({ "projectId": "p1", "extra": true })
    ));
    assert!(!validate_method_params(
        "session.terminate",
        &serde_json::json!({ "sessionId": 42 })
    ));
    assert!(!validate_method_params(
        "system.ping",
        &serde_json::json!({ "unexpected": true })
    ));
    assert!(validate_method_params(
        "task.create",
        &serde_json::json!({
            "projectId": "p1",
            "title": "Build API",
            "brief": null,
            "worktreeIntent": "inherit",
            "worktreePrefix": null,
            "baseRef": null,
            "agentId": null,
            "model": null,
            "permission": null,
            "reasoning": null,
            "kickoffMessage": null
        })
    ));
    assert!(validate_method_params(
        "task.create",
        &serde_json::json!({
            "projectId": "p1",
            "title": "Build API",
            "worktreeIntent": "provision",
            "worktreePrefix": "termloop",
            "baseRef": "refs/remotes/origin/development",
            "agentId": null,
            "model": null,
            "permission": null,
            "reasoning": null,
            "kickoffMessage": null
        })
    ));
    assert!(!validate_method_params(
        "task.create",
        &serde_json::json!({
            "projectId": "p1",
            "title": "Build API",
            "worktreeIntent": "none",
            "worktreePrefix": null,
            "baseRef": null,
            "agentId": null,
            "model": "gpt-5.6-sol",
            "permission": null,
            "reasoning": null,
            "kickoffMessage": null
        })
    ));
    assert!(!validate_method_params(
        "task.rename",
        &serde_json::json!({ "taskId": "t1", "title": "Task", "extra": true })
    ));
    assert!(validate_method_params(
        "task.bindBranch",
        &serde_json::json!({
            "taskId": "t1",
            "repositoryPath": "/tmp/repo",
            "branchName": "feature/api"
        })
    ));
    assert!(!validate_method_params(
        "task.bindBranch",
        &serde_json::json!({ "taskId": "t1", "repositoryPath": "/tmp/repo" })
    ));
    assert!(validate_method_params(
        "task.provisionWorktree",
        &serde_json::json!({
            "operationId": "11111111-1111-4111-8111-111111111111",
            "taskId": "t1",
            "repositoryPath": "/tmp/repo",
            "destinationPath": "/tmp/worktree",
            "branchName": "feature/api",
            "branchMode": "create",
            "baseRef": "refs/heads/main"
        })
    ));
    assert!(!validate_method_params(
        "task.provisionWorktree",
        &serde_json::json!({
            "operationId": "11111111-1111-4111-8111-111111111111",
            "taskId": "t1",
            "repositoryPath": "/tmp/repo",
            "branchName": "feature/api",
            "branchMode": "create"
        })
    ));
}

#[test]
fn branch_conflict_details_are_typed_and_reject_unknown_fields() {
    let valid = serde_json::json!({
        "code": "conflict",
        "message": "branch held",
        "details": { "kind": "branchHeldByTask", "taskId": "holder" }
    });
    assert!(serde_json::from_value::<termloop_contract::current::ProtocolError>(valid).is_ok());
    let invalid = serde_json::json!({
        "code": "conflict",
        "message": "branch held",
        "details": { "kind": "branchHeldByTask", "taskId": "holder", "extra": true }
    });
    assert!(serde_json::from_value::<termloop_contract::current::ProtocolError>(invalid).is_err());
    let recovery = serde_json::json!({
        "code": "conflict",
        "message": "attention",
        "details": { "kind": "worktreeRecoveryAttention", "operationId": "operation-1" }
    });
    assert!(serde_json::from_value::<termloop_contract::current::ProtocolError>(recovery).is_ok());
}

#[test]
fn generated_method_results_cover_project_task_and_session_wire_shapes() {
    assert!(validate_method_result(
        "project.listLocalBranches",
        &serde_json::json!({
            "repository_root": "/tmp/demo",
            "branches": [
                { "name": "feature/api", "exact_ref": "refs/heads/feature/api" },
                { "name": "main", "exact_ref": "refs/heads/main" }
            ],
            "truncated": false,
            "base_branches": [
                { "name": "origin/development", "exact_ref": "refs/remotes/origin/development" },
                { "name": "origin/main", "exact_ref": "refs/remotes/origin/main" }
            ],
            "base_branches_truncated": false
        })
    ));
    assert!(!validate_method_result(
        "project.listLocalBranches",
        &serde_json::json!({
            "repository_root": "/tmp/demo",
            "branches": [{ "name": "main", "exact_ref": "main" }],
            "truncated": false,
            "base_branches": [],
            "base_branches_truncated": false
        })
    ));
    assert!(validate_method_result(
        "project.list",
        &serde_json::json!([{ "id": "p1", "name": "Demo", "folder_path": "/tmp/demo" }])
    ));
    assert!(validate_method_result(
        "project.delete",
        &serde_json::json!({ "projectId": "p1", "deleted": true })
    ));
    assert!(validate_method_result(
        "task.list",
        &serde_json::json!({"items": [{
            "id": "t1",
            "project_id": "p1",
            "title": "Build API",
            "brief": null,
            "jira_url": null,
            "status": "open",
            "archived_at_epoch_ms": null,
            "branch": null,
            "worktree": null,
            "rank": 0,
            "created_at_epoch_ms": 1,
            "updated_at_epoch_ms": 1
        }], "next_cursor": null})
    ));
    assert!(!validate_method_result(
        "task.list",
        &serde_json::json!({"items": [{
            "id": "t1",
            "project_id": "p1",
            "title": "Build API",
            "brief": null,
            "jira_url": null,
            "status": "open",
            "archived_at_epoch_ms": null,
            "branch": { "repository_root": "/tmp/repo", "name": "feat/api", "extra": true },
            "worktree": null,
            "rank": 0,
            "created_at_epoch_ms": 1,
            "updated_at_epoch_ms": 1
        }], "next_cursor": null})
    ));
    assert!(validate_method_result(
        "session.list",
        &serde_json::json!([{
            "id": "s1",
            "project_id": "p1",
            "name": null,
            "kind": "Terminal",
            "process": {
                "program": "/bin/sh",
                "args": [],
                "cwd": "/tmp/demo",
                "agent_id": null,
                "template_ref": null,
                "template_version": null
            },
            "lifecycle_state": "running",
            "runtime_epoch": 1,
            "archived_at_epoch_ms": null,
            "resume_failure_reason": null,
            "retryable": false,
            "closable": false,
            "forkable": false,
            "ask_to_source_session_id": null,
            "run_configuration_id": null
        }])
    ));
    assert!(!validate_method_result(
        "session.list",
        &serde_json::json!([{
            "id": "s1",
            "project_id": "p1",
            "kind": "Terminal",
            "process": {
                "program": "/bin/sh",
                "args": [],
                "cwd": "/tmp/demo",
                "agent_id": null,
                "template_ref": null,
                "template_version": null
            },
            "lifecycle_state": "running",
            "runtime_epoch": 1,
            "archived_at_epoch_ms": null,
            "resume_failure_reason": null,
            "retryable": false,
            "closable": false,
            "forkable": false,
            "ask_to_source_session_id": null,
            "run_configuration_id": null
        }])
    ));
}

#[test]
fn desktop_file_and_git_requests_are_rejected_even_with_formerly_valid_params() {
    use termloop_contract::current::{validate_method_params, validate_method_result};
    let root = serde_json::json!({"projectId":"p", "taskId":null});
    let file = serde_json::json!({"projectId":"p", "taskId":null, "path":"src/a.rs"});
    for (method, params) in [
        ("workspace.fileRead", &file),
        ("workspace.directoryList", &file),
        ("sourceControl.status", &root),
        ("sourceControl.push", &root),
    ] {
        assert!(!validate_method_params(method, params));
        assert!(!validate_method_result(method, &serde_json::json!({})));
    }
}

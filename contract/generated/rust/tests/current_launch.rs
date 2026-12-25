use termloop_contract::current::{
    AgentCapabilityListResult, CONTRACT_IDENTITY, ProtocolError, TaskLaunchAgentParams,
    TaskLaunchTerminalParams, validate_method_params,
};

#[test]
fn agent_profile_catalog_is_strict_and_read_only() {
    use termloop_contract::current::{
        AgentProfileListResult, COMPANION_METHODS, METHODS, READ_ONLY_METHODS,
        validate_method_result,
    };

    assert!(validate_method_params(
        "agent.profileList",
        &serde_json::json!({})
    ));
    let result = serde_json::json!([{
        "id":"builtin.agent-profile.scattered-orchestration-finder",
        "name":"Scattered Orchestration Finder",
        "description":"Find write-side orchestration drift across owners.",
        "category":"Architecture",
        "version":1,
        "permission":"plan",
        "read_only":true,
        "user_invocable":true,
        "agent_ids":["claude","codex"]
    }]);
    assert!(validate_method_result("agent.profileList", &result));
    let profiles: AgentProfileListResult = serde_json::from_value(result.clone()).unwrap();
    assert_eq!(profiles[0].permission, "plan");
    assert!(profiles[0].read_only);

    let oversized = serde_json::Value::Array(vec![result[0].clone(); 65]);
    assert!(!validate_method_result("agent.profileList", &oversized));

    let mut extra = result;
    extra[0]["instructions"] = serde_json::json!("private prompt");
    assert!(!validate_method_result("agent.profileList", &extra));
    assert!(METHODS.contains(&"agent.profileList"));
    assert!(READ_ONLY_METHODS.contains(&"agent.profileList"));
    assert!(!COMPANION_METHODS.contains(&"agent.profileList"));
}

#[test]
fn assistant_prompt_preview_accepts_large_routine_builder_content_and_remains_bounded() {
    use termloop_contract::current::validate_method_result;

    let digest = format!("sha256:{}", "0".repeat(64));
    let delivered = "x".repeat(256 * 1024);
    let preview = serde_json::json!({
        "agent_id":"codex", "model":"gpt-5.6-sol", "permission":"plan", "reasoning":"high",
        "template_ref":"builtin.builder.routine",
        "template_version":1, "delivery":"terminalInput", "delivered_preview":delivered,
        "launch_ticket":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "manifest": {
            "digest":digest,
            "target":{"agent_id":"codex","executable":"codex","model":"gpt-5.6-sol","permission":"plan","reasoning":"high","cwd":"/tmp/project","conversation":"fresh"},
            "provenance":{"template_ref":"builtin.builder.routine","template_version":1,"authored_digest":digest,"delivered_digest":digest},
            "content_parts":[{"id":"first-message","kind":"firstMessage","source":"resources/prompts/builtin.builder.routine","scope":"launch","delivery":"terminalInput","content":delivered,"byte_length":delivered.len(),"digest":digest}],
            "transport":{"kind":"terminalInput","delivered_content":delivered,"byte_length":delivered.len(),"digest":digest},
            "arguments":[],"environment":[],"generated_files":[],"limitations":[]
        }
    });
    assert!(validate_method_result(
        "assistantPrompt.improvePreview",
        &preview
    ));

    let oversized = "x".repeat(256 * 1024 + 1);
    let mut oversized_part = preview.clone();
    oversized_part["manifest"]["content_parts"][0]["content"] = oversized.clone().into();
    assert!(!validate_method_result(
        "assistantPrompt.improvePreview",
        &oversized_part
    ));

    let mut oversized_transport = preview;
    oversized_transport["manifest"]["transport"]["delivered_content"] = oversized.into();
    assert!(!validate_method_result(
        "assistantPrompt.improvePreview",
        &oversized_transport
    ));
}

#[test]
fn task_launch_and_capability_surface_is_generated() {
    assert!(CONTRACT_IDENTITY.starts_with("sha256:"));
    assert_eq!(CONTRACT_IDENTITY.len(), 71);
    assert!(validate_method_params(
        "task.launchTerminal",
        &serde_json::json!({"taskId":"task-1"})
    ));
    assert!(!validate_method_params(
        "task.launchTerminal",
        &serde_json::json!({"taskId":"task-1","cwd":"/unsafe"})
    ));
    let _: TaskLaunchTerminalParams =
        serde_json::from_value(serde_json::json!({"taskId":"task-1"})).unwrap();
    let _: TaskLaunchAgentParams = serde_json::from_value(serde_json::json!({
        "taskId":"task-1","agentId":"codex",
        "launchTicket":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    }))
    .unwrap();
    assert!(validate_method_params(
        "task.previewAgent",
        &serde_json::json!({"taskId":"task-1","agentId":"codex"})
    ));
    assert!(validate_method_params(
        "task.previewAgent",
        &serde_json::json!({
            "taskId":"task-1", "agentId":"codex", "model":"gpt-5.6-sol",
            "permission":"plan", "reasoning":"high"
        })
    ));
    assert!(!validate_method_params(
        "task.previewAgent",
        &serde_json::json!({
            "taskId":"task-1", "agentId":"codex", "model":"gpt-5.6-sol",
            "permission":"unknown", "reasoning":"high"
        })
    ));
    assert!(!validate_method_params(
        "task.launchAgent",
        &serde_json::json!({"taskId":"task-1","agentId":"codex"})
    ));
    let workflow_preview = serde_json::json!({
        "taskId":"task-1",
        "workflowId":"workflow-1",
        "goal":"Ship the reusable workflow builder"
    });
    assert!(validate_method_params(
        "task.previewWorkflow",
        &workflow_preview
    ));
    let mut missing_goal = workflow_preview.clone();
    missing_goal.as_object_mut().unwrap().remove("goal");
    assert!(!validate_method_params(
        "task.previewWorkflow",
        &missing_goal
    ));
    let mut workflow_launch = workflow_preview;
    workflow_launch["launchTicket"] = serde_json::json!("a".repeat(64));
    assert!(validate_method_params(
        "task.launchWorkflow",
        &workflow_launch
    ));
    let capabilities: AgentCapabilityListResult = serde_json::from_value(serde_json::json!([
        {
            "agent_id":"claude", "label":"Claude", "available":true, "version":"1.2.3",
            "integration_level":"full", "degraded_reason":null,
            "models":["default","sonnet"], "permissions":["default","acceptEdits"],
            "reasoning":["default","high"], "observation_supported":true,
            "quick_action_supported":true, "tracked_helpers_supported":true,
            "resume_supported":true, "native_fork_supported":true
        },
        {
            "agent_id":"codex", "label":"Codex", "available":false, "version":null,
            "integration_level":"launchOnly", "degraded_reason":"cliUnavailable",
            "models":["default"], "permissions":["default"], "reasoning":["default"],
            "observation_supported":false, "quick_action_supported":false,
            "tracked_helpers_supported":false, "resume_supported":false,
            "native_fork_supported":false
        },
        {
            "agent_id":"gemini", "label":"Gemini CLI", "available":true, "version":"0.39.1",
            "integration_level":"launchOnly", "degraded_reason":"observationUnavailable",
            "models":["default","flash"], "permissions":["default","plan"],
            "reasoning":["default"], "observation_supported":false,
            "quick_action_supported":false, "tracked_helpers_supported":false,
            "resume_supported":false, "native_fork_supported":false
        }
    ]))
    .unwrap();
    assert_eq!(capabilities.len(), 3);
}

#[test]
fn project_agent_preview_checks_the_saved_launch_selection() {
    assert!(validate_method_params(
        "session.previewAgent",
        &serde_json::json!({
            "projectId":"project-1", "cwd":"/tmp/project", "agentId":"codex",
            "model":"gpt-5.6-sol", "permission":"plan", "reasoning":"high"
        })
    ));
    assert!(!validate_method_params(
        "session.previewAgent",
        &serde_json::json!({
            "projectId":"project-1", "cwd":"/tmp/project", "agentId":"codex",
            "model":"gpt-5.6-sol", "permission":"unknown", "reasoning":"high"
        })
    ));
}

#[test]
fn task_launch_errors_preserve_typed_details() {
    for value in [
        serde_json::json!({"code":"conflict","message":"opaque","details":{"kind":"worktreeRequired","taskId":"task-1"}}),
        serde_json::json!({"code":"conflict","message":"opaque","details":{"kind":"worktreeUnavailable","taskId":"task-1","reason":"headMismatch"}}),
    ] {
        assert!(serde_json::from_value::<ProtocolError>(value).is_ok());
    }
}

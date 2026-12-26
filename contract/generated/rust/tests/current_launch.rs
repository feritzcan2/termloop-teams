use termloop_contract::current::{AgentCapabilityListResult, CONTRACT_IDENTITY, ProtocolError};

#[test]
fn agent_capability_surface_is_generated() {
    assert!(CONTRACT_IDENTITY.starts_with("sha256:"));
    assert_eq!(CONTRACT_IDENTITY.len(), 71);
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
fn task_launch_errors_preserve_typed_details() {
    for value in [
        serde_json::json!({"code":"conflict","message":"opaque","details":{"kind":"worktreeRequired","taskId":"task-1"}}),
        serde_json::json!({"code":"conflict","message":"opaque","details":{"kind":"worktreeUnavailable","taskId":"task-1","reason":"headMismatch"}}),
    ] {
        assert!(serde_json::from_value::<ProtocolError>(value).is_ok());
    }
}

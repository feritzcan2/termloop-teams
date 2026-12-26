use serde_json::json;
use termloop_contract::current::{METHODS, validate_mcp_tool_params};
#[test]
fn routine_reports_are_natural_language_bounded_and_not_client_attributed() {
    assert!(!METHODS.contains(&"steward.report"));
    assert!(!validate_mcp_tool_params(
        "steward_complete_assignment",
        &json!({
            "checkId":"check-1", "status":"satisfied",
            "evidence":"A current Task likely needs attention.",
            "sourceReferences":["provider://item"], "findings":[], "relatedTaskIds":[],
            "kind":"success"
        })
    ));
    assert!(validate_mcp_tool_params(
        "steward_complete_assignment",
        &json!({
            "checkId":"check-1", "status":"satisfied",
            "evidence":"The recurring scan completed.",
            "expectedContextRevision":1,
            "contextMarkdown":"# Current\nLast scan complete.",
            "summary":"The recurring scan completed with no additional findings.",
            "sourceReferences":[],
            "findings":[{
                "sourceKey":"slack:C123:1700.001",
                "summary":"A current Task likely needs attention.",
                "evidence":"The inspected message has no visible response.",
                "sourceReferences":["slack://channel/message"],
                "relatedTaskIds":[]
            }],
            "relatedTaskIds":[]
        })
    ));
    assert!(!validate_mcp_tool_params(
        "steward_complete_assignment",
        &json!({
            "checkId":"check-1", "status":"satisfied", "evidence":"Inspected current state.",
            "expectedContextRevision":1,
            "contextMarkdown":"# Current\nLast scan complete.",
            "summary":"",
            "findings":[],
            "relatedTaskIds":[]
        })
    ));
    assert!(validate_mcp_tool_params(
        "steward_complete_assignment",
        &json!({
            "checkId":"check-1", "status":"blocked",
            "evidence":"The configured provider binding is unavailable.",
            "sourceReferences":[], "findings":[], "relatedTaskIds":[]
        })
    ));
    assert!(!validate_mcp_tool_params(
        "steward_complete_assignment",
        &json!({
            "checkId":"check-1", "status":"warning", "evidence":"unsupported status",
            "sourceReferences":[], "findings":[], "relatedTaskIds":[]
        })
    ));
    assert!(!validate_mcp_tool_params(
        "worker_report_routine_problem",
        &json!({
            "projectId":"project-1", "routineId":"routine-1", "generation":1,
            "checkId":"check-1", "message":"spoof", "sourceReferences":[]
        })
    ));
}

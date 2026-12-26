use serde_json::json;
use termloop_contract::current::{
    METHODS, READ_ONLY_METHODS, validate_method_params, validate_method_result,
};

fn source() -> serde_json::Value {
    json!({
        "id": "source-1",
        "projectId": "project-1",
        "provider": "jira",
        "name": "Assigned Jira work",
        "enabled": true,
        "generation": 1,
        "siteBaseUrl": "https://example.atlassian.net",
        "scopeKind": "assignedToMe",
        "boards": [],
        "statuses": [],
        "jql": null,
        "importPolicy": "review",
        "autoImportActiveTaskLimit": 5,
        "refreshIntervalSeconds": 900,
        "branchNaming": "title",
        "credentialState": "present",
        "runtimeState": "idle",
        "failureReason": null,
        "lastAttemptAtEpochMs": null,
        "lastSuccessfulAtEpochMs": null,
        "retryAfterEpochMs": null,
        "candidateCount": 0,
        "truncated": false,
        "createdAtEpochMs": 1,
        "updatedAtEpochMs": 1
    })
}

#[test]
fn task_source_methods_are_strict_and_only_reads_join_read_only_scope() {
    for method in [
        "taskSource.list",
        "taskSource.delete",
        "taskSource.refresh",
        "taskSource.candidateList",
    ] {
        assert!(METHODS.contains(&method));
    }
    assert!(READ_ONLY_METHODS.contains(&"taskSource.list"));
    assert!(READ_ONLY_METHODS.contains(&"taskSource.candidateList"));
    let refresh = json!({"sourceId":"pr-1","expectedGeneration":1});
    let delete = json!({"sourceId":"pr-1","expectedGeneration":1,"expectedRevision":3});
    assert!(validate_method_params("taskSource.refresh", &refresh));
    assert!(!validate_method_params("taskSource.refresh", &delete));
    assert!(validate_method_params("taskSource.delete", &delete));
    assert!(!validate_method_params("taskSource.delete", &refresh));
    for method in [
        "taskSource.refresh",
        "taskSource.delete",
        "taskSource.pullRequestCreate",
        "taskSource.pullRequestUpdate",
    ] {
        assert!(METHODS.contains(&method));
        assert!(!READ_ONLY_METHODS.contains(&method));
    }
}

#[test]
fn task_source_results_reject_invalid_scope_and_candidate_identity() {
    assert!(validate_method_result(
        "taskSource.list",
        &json!({"sources":[source()], "stateRevision":1, "observationSequence":0})
    ));
    let mut unnamed = source();
    unnamed.as_object_mut().unwrap().remove("branchNaming");
    assert!(!validate_method_result(
        "taskSource.list",
        &json!({"sources":[unnamed], "stateRevision":1, "observationSequence":0})
    ));
    let mut invalid_source = source();
    invalid_source["jql"] = json!("project = TERM");
    assert!(!validate_method_result(
        "taskSource.list",
        &json!({"sources":[invalid_source], "stateRevision":1, "observationSequence":0})
    ));

    let candidate = json!({
        "sourceId":"source-1", "externalId":"10042", "key":"TERM-42",
        "url":"https://example.atlassian.net/browse/TERM-42", "summary":"Ship Task Sources",
        "description":"Inbound Jira work", "statusName":"Open", "assigneeDisplay":"Ada",
        "updatedAt":"2026-08-26T10:00:00.000+0000", "state":"new", "taskId":null,
        "observedGeneration":1, "observationSequence":1
    });
    assert!(validate_method_result(
        "taskSource.candidateList",
        &json!({
            "sourceId":"source-1", "candidates":[candidate.clone()],
            "lastSuccessfulAtEpochMs":1, "stateRevision":1, "observationSequence":1
        })
    ));
    let mut configurable_key = candidate.clone();
    configurable_key["key"] = json!("team_2-42");
    configurable_key["url"] = json!("https://example.atlassian.net/browse/team_2-42");
    assert!(validate_method_result(
        "taskSource.candidateList",
        &json!({
            "sourceId":"source-1", "candidates":[configurable_key],
            "lastSuccessfulAtEpochMs":1, "stateRevision":1, "observationSequence":1
        })
    ));
    assert!(validate_method_result(
        "taskSource.refresh",
        &json!({
            "sourceId":"source-1", "refreshed":false,
            "failureReason":"rateLimited", "candidateCount":0,
            "truncated":false, "observationSequence":1
        })
    ));
    let mut possible_duplicate = candidate.clone();
    possible_duplicate["state"] = json!("possibleDuplicate");
    possible_duplicate["taskId"] = json!("task-legacy");
    assert!(validate_method_result(
        "taskSource.candidateList",
        &json!({
            "sourceId":"source-1", "candidates":[possible_duplicate],
            "lastSuccessfulAtEpochMs":1, "stateRevision":1, "observationSequence":1
        })
    ));
    let mut invalid_candidate = candidate;
    invalid_candidate["externalId"] = json!("not-numeric");
    assert!(!validate_method_result(
        "taskSource.candidateList",
        &json!({
            "sourceId":"source-1", "candidates":[invalid_candidate],
            "lastSuccessfulAtEpochMs":1, "stateRevision":1, "observationSequence":1
        })
    ));
}

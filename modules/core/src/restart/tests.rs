use crate::CoreRuntime;
use crate::companion_integrations::playbook_runtime::tests::{
    HEAD_A, import_pull_request_task, pipeline_runtime, pipeline_runtime_with_steward,
};
use termloop_terminal::TerminalService;

const NOW: u64 = 1_000_000;

fn reopened(root: &std::path::Path) -> CoreRuntime {
    CoreRuntime::open(root.join("state.json"), TerminalService::default(), 2).unwrap()
}

#[test]
fn restart_schedules_regular_and_imported_tasks() {
    let (mut teams, root, project_id) = pipeline_runtime();
    import_pull_request_task(&mut teams, &root, &project_id, Some(HEAD_A));
    drop(teams);

    let mut teams = reopened(&root);
    let mut tasks = teams
        .admit_due_playbook_steps(NOW)
        .into_iter()
        .map(|claim| {
            claim.result["step"]["tasks"][0]["taskId"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();
    tasks.sort();
    assert_eq!(tasks, ["pr-task", "task-1", "task-2"]);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn restart_follows_pull_requests_without_a_steward() {
    let (mut teams, root, project_id) = pipeline_runtime_with_steward(false);
    import_pull_request_task(&mut teams, &root, &project_id, Some(HEAD_A));
    drop(teams);
    let teams = reopened(&root);
    assert_eq!(teams.due_task_source_refreshes(u64::MAX).len(), 1);
    assert!(teams.playbook_automation_enabled(&project_id));
    std::fs::remove_dir_all(root).ok();
}

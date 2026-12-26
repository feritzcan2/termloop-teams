use super::*;

const MINUTE: u64 = 60_000;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "termloop-server-health-{}",
            termloop_platform::generate_opaque_id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn now() -> u64 {
    termloop_platform::current_epoch_ms()
}

#[test]
fn a_server_nobody_looks_at_writes_nothing_and_reports_nothing() {
    let folder = Folder::new();
    let health = ServerHealth::new(&folder.0, 5);
    let report = health.report(ServerHealthSpan::Day, &[], now());
    assert_eq!(report["points"], json!([]));
    assert_eq!(report["measures"], json!([]));
    assert_eq!(report["leftBehind"], json!({"items": [], "notChecked": []}));
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
}

#[test]
fn takes_one_sample_a_minute_that_outlives_the_server() {
    let folder = Folder::new();
    let start = now() / MINUTE * MINUTE;
    let health = ServerHealth::new(&folder.0, start - 1);
    for second in [0, 15, 30, 45, 60] {
        health.look(&ServerActivity::default(), start + second * 1_000);
    }
    let end = start + 2 * MINUTE;
    let report = health.report(ServerHealthSpan::Day, &[], end);
    assert_eq!(report["measures"].as_array().unwrap().len(), 7);
    // Nobody measured the directory, which is not the same as empty.
    let directory = &report["measures"][4];
    assert_eq!(directory["measure"], "stateDirectoryBytes");
    assert_eq!(directory.get("value"), None);
    assert_eq!(directory["trend"], "notEnoughHistory");
    // Not every system says.
    if let Some(memory) = report["measures"][0].get("value") {
        assert!(memory.as_u64().unwrap() > 1_000_000);
        assert_eq!(report["measures"][2]["value"], 0);
    }

    health.measure_state_directory(&ServerActivity::default(), end);
    let restarted = ServerHealth::new(&folder.0, end);
    restarted.look(&ServerActivity::default(), end + 1_000);
    let report = restarted.report(ServerHealthSpan::Week, &[], end + 1_000);
    assert_eq!(report["restartsAtEpochMs"], json!([end]));
    assert_eq!(report["points"].as_array().unwrap().len(), 2);
    let lines = std::fs::read_to_string(folder.0.join(DIRECTORY).join(SAMPLES_FILE)).unwrap();
    assert_eq!(lines.lines().count(), 3);
}

#[test]
fn a_damaged_directory_does_not_stop_it() {
    let folder = Folder::new();
    std::fs::write(folder.0.join(DIRECTORY), "not a directory").unwrap();
    let health = ServerHealth::new(&folder.0, 1);
    health.look(&ServerActivity::default(), now());
    let report = health.report(ServerHealthSpan::Day, &[], now());
    assert_eq!(report["points"].as_array().unwrap().len(), 1);

    let folder = Folder::new();
    std::fs::create_dir(folder.0.join(DIRECTORY)).unwrap();
    std::fs::write(
        folder.0.join(DIRECTORY).join(REMEMBERED_FILE),
        "{\"boot\":3",
    )
    .unwrap();
    let health = ServerHealth::new(&folder.0, 1);
    health.look(&ServerActivity::default(), now());
    assert_eq!(
        health.report(ServerHealthSpan::Day, &[], now())["leftBehind"]["items"],
        json!([])
    );
}

#[test]
fn reports_each_projects_work_folders_with_the_sizes_the_last_walk_found() {
    use crate::runtime::work_folders::BusyWorkFolder;
    let folder = Folder::new();
    let clone = folder.0.join("teams-repositories/acme/payments");
    let pool = folder
        .0
        .join("teams-evaluation-worktrees/used/termloop-evaluation-1");
    for (directory, bytes) in [(&clone, 3_000_000), (&pool, 1_000_000)] {
        std::fs::create_dir_all(directory).unwrap();
        std::fs::write(directory.join("file"), vec![1; bytes]).unwrap();
    }
    let activity = ServerActivity {
        projects: vec![
            (
                "used".into(),
                termloop_platform::canonical_existing_directory_path(&clone).unwrap(),
            ),
            ("unused".into(), folder.0.join("elsewhere")),
        ],
        ..ServerActivity::default()
    };
    let folders = ["used", "unused"].map(|id| ProjectWorkFolders {
        project_id: id.into(),
        busy: vec![],
        waiting: 0,
    });
    let health = ServerHealth::new(&folder.0, 1);
    let rows = |folders: &[ProjectWorkFolders]| {
        health.report(ServerHealthSpan::Day, folders, now())["workFolders"].clone()
    };
    // Nobody measured yet, and a report does not.
    let unmeasured = json!({
        "projectId": "used", "placeCount": 4, "busy": [], "waitingCount": 0, "everUsed": true,
    });
    assert_eq!(rows(&folders)[0], unmeasured);
    health.measure_state_directory(&activity, now());
    let measured = rows(&folders);
    // Not every system says how large a folder is.
    if let Some(bytes) = measured[0].get("placesBytes") {
        assert!((1_000_000..1_200_000).contains(&bytes.as_u64().unwrap()));
        let clone = measured[0]["repositoryBytes"].as_u64().unwrap();
        assert!((3_000_000..3_200_000).contains(&clone));
    }
    assert_eq!(
        measured[1],
        json!({"projectId": "unused", "placeCount": 4, "busy": [], "waitingCount": 0, "everUsed": false})
    );

    let busy = ProjectWorkFolders {
        project_id: "unused".into(),
        busy: vec![
            BusyWorkFolder {
                since_epoch_ms: 7,
                run: RunLabel {
                    project_id: Some("unused".into()),
                    kind: Some(termloop_domain::AgentRunKind::Fix),
                    id: Some("run-1".into()),
                    title: Some("Retry deliveries".into()),
                },
                step: Some("Review".into()),
            },
            BusyWorkFolder {
                since_epoch_ms: 8,
                run: RunLabel::default(),
                step: None,
            },
        ],
        waiting: 3,
    };
    let row = &rows(&[busy])[0];
    assert_eq!(row["everUsed"], true);
    assert_eq!(row["waitingCount"], 3);
    assert_eq!(
        row["busy"],
        json!([
            {"sinceEpochMs": 7, "title": "Retry deliveries", "step": "Review", "run": {"kind": "fix", "id": "run-1"}},
            {"sinceEpochMs": 8},
        ])
    );
    assert!(
        !rows(&folders)
            .to_string()
            .contains(folder.0.to_str().unwrap())
    );
}

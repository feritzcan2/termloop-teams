use termloop_teams_containers::memory_gate::light::only_runs_these;
const PROVES_NOTHING: &[&str] = &[":", "exit", "export", "mkdir", "set", "sleep", "touch"];
pub(crate) fn proves_nothing(check: &str) -> Option<&'static str> {
    if check
        .replace("&&", "")
        .replace("2>&1", "")
        .contains(['|', ';', '&'])
    {
        return Some("join steps with && only; |, ;, ||, and & hide a failure");
    }
    let is_empty = only_runs_these(check, PROVES_NOTHING)
        || check.split("&&").all(|part| {
            only_runs_these(part, PROVES_NOTHING)
                || part
                    .split_whitespace()
                    .any(|word| ["--version", "--help", "-version"].contains(&word))
        });
    is_empty.then_some("it has to build or test the project, not only print or read")
}

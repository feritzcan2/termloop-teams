use super::*;
use crate::{
    changed_files::ChangeSource,
    tests::{FakeCli, Folders, configuration, request},
};

const ID: &str = "01234567-89ab-4cde-8123-456789abcdef";
fn config(home: &Path) -> serde_json::Value {
    serde_json::json!({"home":home,"projects":[{"id":ID,"cpus":2,"memoryGib":3,"diskGib":20,"provision":"apt-get install -qy dotnet-sdk-8.0; echo ready >> /opt/runner-test"}]})
}
fn selected(f: &Folders, home: &Path) -> Arc<ContainerRuntime> {
    termloop_platform::write_private_file(
        &f.0.join("managed-runners.json"),
        &serde_json::to_vec(&config(home)).unwrap(),
    )
    .unwrap();
    Arc::new(
        ContainerRuntime::with_cli(
            ContainerProgram::Docker,
            &f.0,
            FakeCli::new(|_| panic!("must not use the host engine")),
        )
        .with_warnings(|message| eprintln!("{message}"))
        .with_managed_runners(&f.0),
    )
}

#[test]
fn unconfigured_runner_never_starts_a_host_job() {
    let f = Folders::new();
    let runtime = Arc::new(
        ContainerRuntime::with_cli(
            ContainerProgram::Docker,
            &f.0,
            FakeCli::new(|_| panic!("unexpected host execution")),
        )
        .with_managed_runners(&f.0),
    );
    assert_eq!(
        runtime.start_workspace(&request(&f, configuration(ID))),
        Err(RunContainerFailure::RuntimeUnavailable)
    );
}

#[test]
fn runner_lock_excludes_a_second_server_until_release() {
    let f = Folders::new();
    let path = f.0.join("termloop.lock");
    let guard = termloop_platform::try_lock_private_file(&path).unwrap();
    assert!(termloop_platform::try_lock_private_file(&path).is_err());
    drop(guard);
    assert!(termloop_platform::try_lock_private_file(&path).is_ok());
}

#[test]
fn rejects_ambiguous_or_unbounded_configuration() {
    let valid = config(Path::new("/var/lib/test"));
    let parse = |v| {
        serde_json::from_value::<Settings>(v)
            .ok()
            .and_then(Settings::machines)
    };
    assert!(parse(valid.clone()).is_some());
    for (field, bad) in [
        ("id", serde_json::json!("../other")),
        ("memoryGib", serde_json::json!(0)),
        ("cpus", serde_json::json!(200)),
        ("unknown", serde_json::json!(true)),
    ] {
        let mut value = valid.clone();
        value["projects"][0][field] = bad;
        assert!(parse(value).is_none());
    }
    let mut twice = valid.clone();
    twice["projects"]
        .as_array_mut()
        .unwrap()
        .push(valid["projects"][0].clone());
    assert!(parse(twice).is_none());
}

#[test]
fn only_trusted_workspaces_with_open_network_can_start_and_one_at_a_time() {
    let f = Folders::new();
    let runtime = selected(&f, &f.0);
    let mut req = request(&f, configuration(ID));
    for docker in [OwnDocker::ForMembersOnly, OwnDocker::Off] {
        req.docker = docker;
        assert_eq!(
            runtime.start_workspace(&req),
            Err(RunContainerFailure::NetworkUnavailable)
        );
    }
    req.docker = OwnDocker::Started;
    for network in [
        RunNetwork::None,
        RunNetwork::AllowList,
        RunNetwork::Internet,
    ] {
        req.environment.network = network;
        assert!(!eligible(&req));
    }
    req.environment.network = RunNetwork::Open;
    assert!(eligible(&req));
    assert_eq!(
        runtime.managed_runner(ID).unwrap(),
        serde_json::json!({"cpus":2,"memoryGib":3,"diskGib":20,"reserved":false})
    );
    let holder = runtime.managed[0].claim().unwrap();
    assert_eq!(runtime.managed_runner(ID).unwrap()["reserved"], true);
    assert_eq!(
        runtime.start_workspace(&req),
        Err(RunContainerFailure::CreateFailed)
    );
    holder.setting_up("run", "dotnet restore Foo.sln");
    assert_eq!(
        runtime.runner_preparation(ID, "run"),
        Some("restoringPackages")
    );
    assert_eq!(runtime.runner_preparation(ID, "other"), None);
    assert!(holder.finish());
    assert_eq!(runtime.runner_preparation(ID, "run"), None);
}

// Dedicated disposable Lima home only. Leave the VM stopped for inspection.
#[test]
#[ignore = "Requires Lima 2, virtualization, network, and a fresh TERMLOOP_TEST_LIMA_HOME"]
fn real_managed_workspace() {
    let root = PathBuf::from(std::env::var_os("TERMLOOP_TEST_LIMA_HOME").unwrap());
    assert!(root.is_absolute() && root.read_dir().unwrap().next().is_none());
    let f = Folders::new();
    let runtime = selected(&f, &root);
    let mut req = request(&f, configuration(ID));
    req.docker = OwnDocker::Started;
    req.environment.setup_commands =
        vec!["test \"$(cat /opt/runner-test)\" = ready && docker compose version >/dev/null && docker info >/dev/null && printf ready".into()];
    std::fs::write(f.source().join("hello"), "before").unwrap();
    std::fs::write(f.source().join(".git"), "private").unwrap();
    for index in 0..2 {
        req.run_id = format!("attempt-{index}");
        let prepared = runtime.start_workspace(&req).unwrap();
        let run = prepared.container;
        let exercised = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_eq!(prepared.setup[0].output, "ready");
            let check = "test $(id -u) != 0 && /usr/local/bin/runner-probe";
            if index == 0 {
                assert_ne!(
                    run.run_command(check, None, CommandUser::Own)
                        .unwrap()
                        .exit_code,
                    Some(0)
                );
                let installed = run
                    .run_command(
                        r#"set -eu
test "$(id -u)" = 0
test "$HOME" = /root
test "$PWD" = /
test -z "${SSL_CERT_FILE:-}"
if flock -n /run/termloop-install.lock true; then exit 1; fi
printf '#!/bin/sh\necho installed\n' > /usr/local/bin/runner-probe
chmod 755 /usr/local/bin/runner-probe"#,
                        Some(30),
                        CommandUser::Root,
                    )
                    .unwrap();
                assert_eq!(installed.exit_code, Some(0), "{installed:?}");
            }
            let retried = run.run_command(check, None, CommandUser::Own).unwrap();
            assert_eq!(retried.exit_code, Some(0), "{retried:?}");
            assert_eq!(retried.output.trim(), "installed");
            assert_eq!(run.environment().memory_mb, 3072);
            let out = run
                .run_command(
                    r#"set -eu
test ! -e .git
test ! -e /Users
test ! -e extra
test ! -e "$HOME/seen"
touch "$HOME/seen"
test "$(cat hello)" = before
echo new > extra
printf changed > hello
echo 'a $quoted value'
export DOTNET_CLI_TELEMETRY_OPTOUT=1
dotnet new console -o Example --no-restore
dotnet build Example
dotnet run --project Example --no-build"#,
                    Some(90),
                    CommandUser::Own,
                )
                .unwrap();
            assert!(out.output.contains("Hello, World!"), "{out:?}");
            assert_eq!(out.exit_code, Some(0), "{out:?}");
            assert!(out.output.contains("a $quoted value"));
            let held = run.changed_files().unwrap();
            assert_eq!(held.read("./hello", 64).unwrap(), b"changed");
            assert!(String::from_utf8_lossy(&held.differences(&[]).unwrap()).contains("./extra"));
        }));
        assert!(run.remove());
        assert!(run.remove());
        assert_eq!(std::fs::read(f.source().join("hello")).unwrap(), b"before");
        if let Err(e) = exercised {
            std::panic::resume_unwind(e);
        }
    }
}

#[test]
#[ignore = "Requires Lima, virtualization, network, and a fresh TERMLOOP_TEST_LIMA_HOME"]
fn recover_idle_app_vm_after_server_exit() {
    let home = PathBuf::from(std::env::var_os("TERMLOOP_TEST_LIMA_HOME").unwrap());
    assert!(home.is_absolute() && home.read_dir().unwrap().next().is_none());
    let fresh = || {
        let settings: Settings = serde_json::from_value(config(&home)).unwrap();
        let mut machine = settings.machines().unwrap().pop().unwrap();
        let vm = Arc::get_mut(&mut machine).unwrap();
        vm.app_owned = true;
        vm.project.provision.clear();
        machine
    };
    let mut first = fresh().claim().unwrap();
    first.provision().unwrap();
    let mut next = fresh().claim().unwrap();
    assert!(next.provision().unwrap_err().contains("lock"));
    drop(first);
    next.provision().unwrap();
    assert!(next.finish());
}

pub(crate) fn two_slots(f: &Folders, home: &Path) -> (Arc<ContainerRuntime>, &'static str) {
    let mut runtime = selected(f, home);
    let vm = Arc::get_mut(&mut Arc::get_mut(&mut runtime).unwrap().managed[0]).unwrap();
    vm.app_owned = true;
    (runtime, ID)
}

#[test]
fn parallel_slots_share_one_vm_but_not_cleanup() {
    let f = Folders::new();
    let (runtime, id) = two_slots(&f, &f.0);
    let vm = runtime.runner_machine(id).unwrap();
    let one = vm.reserve(false).unwrap();
    let two = vm.reserve(false).unwrap();
    assert!(Arc::ptr_eq(&one.vm, &two.vm));
    assert_ne!(one.slot, two.slot);
    assert!(vm.reserve(false).is_none());
    assert!(one.finish());
    assert_eq!(runtime.managed_runner(id).unwrap()["reserved"], true);
    assert!(two.finish());
    assert!(!vm.busy());
}

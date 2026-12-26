use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use termloop_teams_registry::{
    Asked, RegistryCredential, RelayedRegistry, StandInAnswer, StandInRegistry,
};

use super::super::registry_relay::RegistryAccess;
use super::*;
use termloop_invocation::PlaybookEvaluatorSetupOutcome;
use termloop_teams_registry::named::NamedRegistries;

const PASSWORD: &str = "acme-only-password-917";
const NUGET_PACKAGE: &[u8] = include_bytes!("fixtures/acme.greeting.1.0.0.nupkg");

fn access(
    files: &[(&str, &str)],
    client: termloop_teams_registry::RegistryClient,
) -> RegistryAccess {
    let mut tree = termloop_gitio::TreeFiles::default();
    for (path, content) in files {
        tree.files
            .insert((*path).to_owned(), Some(content.as_bytes().to_vec()));
    }
    let named = NamedRegistries::of(&tree);
    let registries = named
        .registries
        .iter()
        .map(|registry| RelayedRegistry {
            host: registry.host.clone(),
            credential: RegistryCredential::new(None, PASSWORD.as_bytes()).unwrap(),
            feeds: registry.feeds.iter().cloned().collect(),
            files: registry.files.iter().cloned().collect(),
        })
        .collect();
    RegistryAccess::new(registries, BTreeMap::new(), named.settings, client)
}

/// Finds a word but not the command that looks for it.
fn pattern(word: &str) -> String {
    format!("[{}]{}", &word[..1], &word[1..])
}

/// The password in every form it is sent in.
fn secrets() -> [String; 2] {
    use base64::Engine as _;
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("token:{PASSWORD}"));
    [PASSWORD.to_owned(), basic]
}

/// Prints the files, environments, and command lines of the container that
/// hold the password.
fn search() -> String {
    let [password, basic] = secrets().map(|secret| pattern(&secret));
    format!(
        "found=$(grep -rslaE '{password}|{basic}' /proc/[0-9]*/environ /proc/[0-9]*/cmdline /cache /workspace /etc /tmp /run /var \"$HOME\"); test -z \"$found\" || {{ echo \"leaked: $found\"; exit 9; }}"
    )
}
fn refuses(asked: &Asked, wanted: &str) -> Option<StandInAnswer> {
    (asked.authorization.as_deref() != Some(wanted))
        .then(|| StandInAnswer::new(401, "text/plain", "who are you"))
}

#[test]
#[ignore = "Requires Lima and a fresh TERMLOOP_TEST_LIMA_HOME"]
fn managed_private_restore_and_parallel_proof() {
    use base64::Engine as _;
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("token:{PASSWORD}"));
    let expired = Arc::new(AtomicBool::new(false));
    let is_expired = expired.clone();
    let registry = StandInRegistry::start("pkgs.acme.example", move |asked, port| {
        if is_expired.load(Ordering::Relaxed) {
            return StandInAnswer::new(401, "text/plain", "expired");
        }
        if let Some(refused) = refuses(asked, &format!("Basic {basic}")) {
            return refused;
        }
        match asked.path.as_str() {
            "/acme/nuget/v3/index.json" => StandInAnswer::new(
                200,
                "application/json",
                format!(
                    r#"{{"version":"3.0.0","resources":[{{"@id":"https://pkgs.acme.example:{port}/elsewhere/flat/","@type":"PackageBaseAddress/3.0.0"}}]}}"#
                ),
            ),
            "/elsewhere/flat/acme.greeting/index.json" => {
                StandInAnswer::new(200, "application/json", r#"{"versions":["1.0.0"]}"#)
            }
            "/elsewhere/flat/acme.greeting/1.0.0/acme.greeting.1.0.0.nupkg" => {
                StandInAnswer::new(200, "application/octet-stream", NUGET_PACKAGE)
            }
            _ => StandInAnswer::new(404, "text/plain", "nothing"),
        }
    });
    // A port of its own, as on a private network.
    let address = format!("pkgs.acme.example:{}", registry.port());
    let configuration = format!(
        r#"<configuration><packageSources><clear /><add key="acme" value="https://{address}/acme/nuget/v3/index.json" /></packageSources></configuration>"#
    );
    let files = [
        ("nuget.config", configuration.as_str()),
        (
            "app.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="Acme.Greeting" Version="1.0.0" /></ItemGroup></Project>"#,
        ),
    ];

    let home = PathBuf::from(std::env::var_os("TERMLOOP_TEST_LIMA_HOME").unwrap());
    assert!(home.is_absolute() && home.read_dir().unwrap().next().is_none());
    let f = Folders::new();
    for (name, body) in files {
        std::fs::write(f.source().join(name), body).unwrap();
    }
    let (runtime, project) = crate::managed::tests::two_slots(&f, &home);
    let mut req = request(&f, super::configuration(project));
    req.docker = OwnDocker::Started;
    req.environment.setup_commands =
        vec!["dotnet restore --disable-parallel -p:NuGetAudit=false".into()];
    let given = Arc::new(access(&files, registry.client("pkgs.acme.example")));
    let first = runtime
        .start_with_packages(&req, Some(given.clone()), false)
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_eq!(
            first.setup[0].outcome,
            PlaybookEvaluatorSetupOutcome::Exited(0),
            "{:?}",
            first.setup
        );
        assert!(given.uses().values().any(|u| u.accepted));
        let out=first.container.run_command(&format!("set -e; test -f $NUGET_PACKAGES/acme.greeting/1.0.0/content/hello.txt; touch /workspace/private; docker info >/dev/null; set +e; {}",search()),Some(90),CommandUser::Own).unwrap();
        assert_eq!(out.exit_code, Some(0), "{out:?}");
        let mut proof = req.clone();
        proof.run_id = "proof".into();
        proof.environment.setup_commands =
            vec!["test ! -e /workspace/private || exit 1; timeout 2 docker info >/dev/null; test $? = 124".into()];
        let second = runtime.start_workspace(&proof).unwrap();
        assert!(first.container.release_runner_docker());
        let next =
            second
                .container
                .run_command("docker info >/dev/null", Some(30), CommandUser::Own);
        assert!(second.container.remove());
        assert_eq!(next.unwrap().exit_code, Some(0));
        assert_eq!(
            second.setup[0].outcome,
            PlaybookEvaluatorSetupOutcome::Exited(0)
        );
        assert_eq!(
            first
                .container
                .run_command(
                    "test -f /workspace/private && docker info >/dev/null",
                    None,
                    CommandUser::Own
                )
                .unwrap()
                .exit_code,
            Some(0)
        );
    }));
    assert!(first.container.remove());
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
    let probe = Arc::new(access(&files, registry.client("pkgs.acme.example")));
    runtime
        .check_runner_packages(project, probe.clone())
        .unwrap();
    assert!(probe.uses().values().any(|u| u.accepted));
    req.run_id = "cached".into();
    req.environment.setup_commands=vec!["test -f $NUGET_PACKAGES/acme.greeting/1.0.0/content/hello.txt && test -z \"$SSL_CERT_FILE\"".into()];
    let again = runtime.start_workspace(&req).unwrap();
    assert!(again.container.remove());
    assert_eq!(
        again.setup[0].outcome,
        PlaybookEvaluatorSetupOutcome::Exited(0)
    );
}

//! Admin-only, asynchronous preparation. The repository can select only
//! known tool families. Neither commands nor filenames pass into provisioning.
use super::*;
use termloop_teams_containers::{RunnerBuild, RunnerRequest};

pub struct RunnerPlan {
    detection: EnvironmentDetection,
    build: RunnerBuild,
    docker: bool,
}

impl RunnerPlan {
    pub fn run(mut self) -> Option<Self> {
        let result = self.packages().and_then(|tools| self.build.prepare(tools));
        if let Err(message) = result {
            self.build.fail(message);
            return None;
        }
        Some(self)
    }

    fn packages(&self) -> Result<Vec<String>, &'static str> {
        if !self.build.auto_setup() {
            return Ok(vec![]);
        }
        let d = &self.detection;
        let branch = d
            .branch
            .as_ref()
            .ok_or("Auto Setup needs a tracked branch. Add one or turn off Auto Setup.")?;
        let source = d
            .provider
            .as_ref()
            .ok_or("No repository reader is available.")?;
        let (commit, tree) = source
            .read_branch(&d.project_id, &d.project_folder, branch)
            .map_err(|_| {
                "Cannot read the tracked branch. Check repository access or turn off Auto Setup."
            })?;
        let nested_node = requires_node(&tree);
        let recipe = recognise(&Files::new(tree));
        let mut packages = std::collections::BTreeSet::new();
        for tool in &recipe.tools {
            use EnvironmentTool::*;
            let names: &[&str] = match tool.name {
                Dotnet => match tool.version.split('.').next() {
                    Some("8") => &["dotnet-sdk-8.0"],
                    Some("9") => &["dotnet-9"],
                    Some("10") => &["dotnet-10"],
                    _ => return Err("The repository requests an unsupported .NET SDK."),
                },
                Node | Npm => &["nodejs", "npm"],
                Pnpm => &["nodejs", "npm", "pnpm"],
                Yarn => &["nodejs", "npm", "yarn"],
                Rust => &["build-essential", "cargo", "rustc"],
                Python | Pip | Uv => &["python3", "python3-pip", "python3-venv"],
                Go => &["golang-go"],
                Java => &["default-jdk"],
                Maven => &["default-jdk", "maven"],
                Gradle => &["default-jdk", "gradle"],
            };
            packages.extend(names.iter().map(|name| name.to_string()));
        }
        if !packages.contains("nodejs")
            && (nested_node
                || source
                    .runner_build_files(&d.project_folder, &commit)
                    .as_ref()
                    .is_some_and(requires_node))
        {
            packages.extend(["nodejs".to_owned(), "npm".to_owned()]);
        }
        Ok(packages.into_iter().collect())
    }
}

// Treat project text as a hint only. Never execute commands read from it.
fn requires_node(tree: &termloop_gitio::TreeFiles) -> bool {
    tree.files.iter().any(|(path, bytes)| {
        let name = path.rsplit('/').next().unwrap_or_default();
        if name == "package.json" {
            return true;
        }
        if !files::is_dotnet_project(name)
            && !matches!(name, "Directory.Build.props" | "Directory.Build.targets")
        {
            return false;
        }
        let Some(text) = bytes.as_deref().and_then(|b| std::str::from_utf8(b).ok()) else {
            return false;
        };
        let lower = text.to_ascii_lowercase();
        lower.split("<exec").skip(1).any(|tag| {
            let tag = tag.split('>').next().unwrap_or_default();
            let Some((_, command)) = tag.split_once("command") else {
                return false;
            };
            let Some(command) = command.trim_start().strip_prefix('=') else {
                return false;
            };
            let tool = command
                .trim_start()
                .trim_start_matches(['"', '\''])
                .split_ascii_whitespace()
                .next()
                .unwrap_or_default()
                .trim_end_matches(['"', '\'', '/']);
            matches!(
                tool,
                "node" | "node.exe" | "npm" | "npm.cmd" | "npx" | "pnpm" | "yarn"
            )
        })
    })
}

#[test]
fn detects_embedded_frontend_in_a_nested_dotnet_project() {
    use super::tests::tree;
    let project = "services/Auth/src/Api/Api.csproj";
    assert!(requires_node(&tree(&[(
        project,
        r#"<Exec Command="node --version" ContinueOnError="true" />"#
    )])));
    assert!(requires_node(&tree(&[(
        project,
        r#"<Exec WorkingDirectory="$(SpaRoot)" Command = "npm install" />"#
    )])));
    assert!(!requires_node(&tree(&[(
        project,
        r#"<Exec Command="dotnet build" />"#
    )])));
}

impl CoreRuntime {
    fn runner_in_use(&self, id: &str) -> bool {
        self.sets_up_environment(id)
            || self
                .workspaces_in_use()
                .any(|(project, _, _)| project == id)
    }
    pub fn plan_runner(&self, params: Value) -> Result<RunnerPlan, CoreError> {
        let req: RunnerRequest = serde_json::from_value(params)
            .map_err(|_| CoreError::InvalidParams("runner".into()))?;
        let id = &req.project_id;
        if self.runner_in_use(id) {
            return Err(CoreError::InvalidParams(
                "Wait for active jobs and setup to finish.".into(),
            ));
        }
        let detection = self.environment_detection(id.clone())?;
        let docker = self.gives_docker_to_jobs(id);
        let runtime = self
            .run_containers()
            .ok_or_else(|| CoreError::InvalidParams("Runner service unavailable.".into()))?;
        let build = runtime
            .begin_runner(req)
            .map_err(|why| CoreError::InvalidParams(why.into()))?;
        Ok(RunnerPlan {
            detection,
            build,
            docker,
        })
    }

    pub fn finish_runner(&mut self, mut plan: RunnerPlan) {
        let d = &plan.detection;
        let id = &d.project_id;
        if self.project_folder(id).ok().as_ref() != Some(&d.project_folder)
            || self.saved_run_environment(id) != d.saved.as_ref()
            || self.tracked_branches(id).into_iter().next() != d.branch
            || self.gives_docker_to_jobs(id) != plan.docker
            || self.runner_in_use(id)
            || !self
                .run_containers()
                .zip(d.containers.clone())
                .is_some_and(|(a, b)| Arc::ptr_eq(&a, &b))
        {
            plan.build.fail(
                "Project or active jobs changed during setup. Review the settings and retry.",
            );
            return;
        }
        let Some((path, bytes)) = plan.build.manifest() else {
            plan.build.fail("Runner did not finish setup.");
            return;
        };
        if termloop_platform::ensure_private_directory(path.parent().expect("manifest directory"))
            .and_then(|()| termloop_platform::atomic_replace_private_file(&path, &bytes))
            .is_err()
        {
            plan.build
                .fail("Cannot save the runner in the Teams state directory.");
            return;
        }
        plan.build.activate();
        let mut configuration = d
            .saved
            .clone()
            .unwrap_or_else(|| ProjectRunEnvironment::unconfigured(id));
        configuration.enabled = true;
        configuration.network = RunNetwork::Open;
        configuration.allowed_hosts = Some(vec![]);
        configuration.image = "termloop-managed/ubuntu:24.04".into();
        configuration.source = None;
        let result = self
            .set_agent_docker(&json!({"projectId":id,"on":true}))
            .and_then(|_| {
                self.set_project_run_environment(
                    json!({"expectedRevision":self.state_revision(),"configuration":configuration}),
                )
            });
        if result.is_err()
            && let Some(runtime) = self.run_containers()
        {
            runtime.runner_activation_failed(id);
        }
    }
}

pub struct RunnerPackageCheck {
    detection: EnvironmentDetection,
    registries: crate::package_registries::PackageRegistries,
}

impl CoreRuntime {
    pub fn plan_runner_package_check(
        &self,
        project: String,
    ) -> Result<RunnerPackageCheck, CoreError> {
        if self.runner_in_use(&project)
            || !self.gives_docker_to_jobs(&project)
            || !self
                .saved_run_environment(&project)
                .is_some_and(|e| e.enabled && e.network == RunNetwork::Open)
            || !self.run_containers().is_some_and(|runtime| {
                runtime.manages(&project) && !runtime.runner_preparing(&project)
            })
        {
            return Err(CoreError::InvalidParams(
                "An idle, trusted runner with open network access is required.".into(),
            ));
        }
        Ok(RunnerPackageCheck {
            detection: self.environment_detection(project)?,
            registries: self.package_registries.clone(),
        })
    }
}

impl RunnerPackageCheck {
    pub fn run(self) -> Result<Value, CoreError> {
        let d = self.detection;
        let unavailable =
            || CoreError::InvalidParams("Cannot read the tracked branch or runner.".into());
        let provider = d.provider.ok_or_else(unavailable)?;
        let branch = d.branch.ok_or_else(unavailable)?;
        let (_, files) = provider
            .read_branch(&d.project_id, &d.project_folder, &branch)
            .map_err(|_| unavailable())?;
        let named = termloop_teams_registry::named::NamedRegistries::of(&files);
        let access = self
            .registries
            .access_for_branch(&d.project_id, named.clone());
        let mut uses = std::collections::BTreeMap::new();
        if let Some(access) = access.as_ref() {
            d.containers
                .ok_or_else(unavailable)?
                .check_runner_packages(&d.project_id, access.clone())
                .map_err(|why| CoreError::InvalidParams(why.into()))?;
            self.registries.settle(&d.project_id, Some(access), None);
            uses = access.uses();
        }
        let checks = named
            .certain()
            .map(|r| {
                let state = match uses.get(&r.host) {
                    None => "missing",
                    Some(u) if u.rejected => "rejected",
                    Some(u) if u.accepted => "accepted",
                    Some(u) if u.unreachable => "unreachable",
                    Some(_) => "unchecked",
                };
                json!({"host":r.host.to_string(),"state":state})
            })
            .collect::<Vec<_>>();
        Ok(json!({"checks":checks}))
    }
}

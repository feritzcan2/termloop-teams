//! Trusted workspaces enrolled by the server operator or a Teams admin.
//! A job never chooses a VM, a guest user or a host command.
use super::*;
use crate::registry_relay::RegistryAccess;
use serde::Deserialize;

pub(crate) mod control;
mod lima;
#[cfg(test)]
pub(crate) mod tests;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    home: PathBuf,
    projects: Vec<Project>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Project {
    id: String,
    cpus: u32,
    memory_gib: u32,
    disk_gib: u32,
    /// Operator-supplied, installed once. Never read a bootstrap from a PR.
    #[serde(default)]
    provision: String,
}

pub(super) struct Machine {
    home: PathBuf,
    project: Project,
    owners: Mutex<[bool; 4]>,
    preparation: Mutex<[Option<(String, &'static str)>; 4]>,
    session: Mutex<Session>,
    events: Arc<control::Events>,
    app_owned: bool,
}

impl Settings {
    fn machines(self) -> Option<Vec<Arc<Machine>>> {
        if !self.home.is_absolute() || self.projects.len() > 64 {
            return None;
        }
        let mut machines = Vec::new();
        let mut ids = std::collections::HashSet::new();
        for project in self.projects {
            if !valid_id(&project.id)
                || !ids.insert(project.id.clone())
                || !(1..=64).contains(&project.cpus)
                || !(2..=256).contains(&project.memory_gib)
                || !(16..=1024).contains(&project.disk_gib)
                || project.provision.len() > 16_384
                || project.provision.contains('\0')
            {
                return None;
            }
            machines.push(Arc::new(Machine {
                home: self.home.clone(),
                project,
                owners: Mutex::default(),
                preparation: Mutex::default(),
                events: Default::default(),
                app_owned: false,
                session: Default::default(),
            }));
        }
        Some(machines)
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
            }
        })
}

impl Project {
    fn apply_limits(&self, environment: &mut ProjectRunEnvironment) {
        environment.cpus = self.cpus;
        environment.memory_mb = self.memory_gib * 1024;
        environment.disk_mb = Some(self.disk_gib * 1024);
        environment.workspace_storage = Some(termloop_domain::RunWorkspaceStorage::Disk);
    }
}

impl ContainerRuntime {
    fn runner_machine(&self, id: &str) -> Option<Arc<Machine>> {
        self.managed
            .iter()
            .find(|vm| vm.project.id == id)
            .cloned()
            .or_else(|| self.runners.active(id))
    }
    pub fn runner_preparation(&self, project: &str, run: &str) -> Option<&'static str> {
        let vm = self.runner_machine(project)?;
        lock(&vm.preparation)
            .iter()
            .flatten()
            .find(|(id, _)| id == run)
            .map(|(_, stage)| *stage)
    }

    pub fn runner_capacity(&self, project: &str) -> usize {
        self.runner_machine(project)
            .map_or(0, |m| if m.app_owned { 2 } else { 1 })
    }

    pub fn manages(&self, project_id: &str) -> bool {
        self.runner_machine(project_id).is_some()
    }

    /// Show the guest's resources in run history without changing the saved recipe.
    pub fn managed_environment(
        &self,
        environment: &ProjectRunEnvironment,
    ) -> Option<ProjectRunEnvironment> {
        let vm = self.runner_machine(&environment.project_id)?;
        let mut actual = environment.clone();
        vm.project.apply_limits(&mut actual);
        actual.image = "termloop-managed/ubuntu:24.04".into();
        Some(actual)
    }

    pub fn managed_runner(&self, project_id: &str) -> Option<serde_json::Value> {
        let vm = self.runner_machine(project_id)?;
        Some(serde_json::json!({
            "cpus": vm.project.cpus, "memoryGib": vm.project.memory_gib,
            "diskGib": vm.project.disk_gib, "reserved": vm.busy()
        }))
    }

    #[must_use]
    pub fn with_managed_runners(mut self, state: &Path) -> Self {
        self.runners.load(state, &*self.warn);
        let path = state.join("managed-runners.json");
        match termloop_platform::read_bounded_file_if_present(&path, 128 * 1024) {
            Ok(None) => return self,
            Ok(Some(bytes)) => {
                if let Some(machines) = serde_json::from_slice::<Settings>(&bytes)
                    .ok()
                    .and_then(Settings::machines)
                {
                    self.managed = machines;
                    return self;
                }
            }
            Err(_) => {}
        }
        (self.warn)("Cannot read managed-runners.json. Managed runners are off.");
        self
    }

    /// The workspace planner grants Started only to trusted changes with
    /// Docker access. No automatic promotion of an internet-only job to LAN.
    pub fn start_workspace(
        self: &Arc<Self>,
        request: &RunContainerRequest,
    ) -> Result<PreparedRun, RunContainerFailure> {
        self.start_with_packages(request, None, false)
    }

    pub fn start_with_packages(
        self: &Arc<Self>,
        request: &RunContainerRequest,
        access: Option<Arc<RegistryAccess>>,
        proof: bool,
    ) -> Result<PreparedRun, RunContainerFailure> {
        if self.runner_preparing(&request.environment.project_id) {
            return Err(RunContainerFailure::CreateFailed);
        }
        let Some(vm) = self.runner_machine(&request.environment.project_id) else {
            #[cfg(feature = "test-support")]
            if !self.runners.enabled {
                return self.start(request);
            }
            (self.warn)("Create a runner in Project settings before running commands.");
            return Err(RunContainerFailure::RuntimeUnavailable);
        };
        if !eligible(request) {
            return Err(RunContainerFailure::NetworkUnavailable);
        }
        let mut lease = vm.reserve(proof).ok_or_else(|| {
            (self.warn)("The Project's managed runner is busy.");
            RunContainerFailure::CreateFailed
        })?;
        let vm = lease.vm.clone();
        lease.phase(&request.run_id, "startingVm");
        vm.events
            .note("preparing", "Starting the VM and copying a fresh checkout.");
        if let Err(reason) = lease
            .prepare(request)
            .and_then(|()| lease.connect_packages(access))
        {
            (self.warn)(reason);
            if !lease.finish() {
                (self.warn)("Could not stop the managed runner. It remains reserved.");
            }
            vm.events.note("failed", reason);
            return Err(RunContainerFailure::CreateFailed);
        }
        vm.events
            .note("running", "Workspace ready. Running setup commands.");
        let total = Duration::from_secs(request.environment.total_seconds.into());
        let mut environment = request.environment.clone();
        vm.project.apply_limits(&mut environment);
        let container = Arc::new(RunContainer {
            runtime: self.clone(),
            run_id: request.run_id.clone(),
            name: lease.id.clone(),
            managed: Some(lease),
            parts: RunParts::default(),
            disk: None,
            asked_docker: request.docker,
            docker: None,
            allowed_mb: Mutex::new(environment.memory_mb),
            environment,
            has_proxy: false,
            // Only eligible, trusted VM jobs reach this constructor.
            installs_programs: true,
            reads_cache: false,
            is_background: false,
            is_a_run: true,
            commands_max: RUN_COMMANDS_MAX,
            ends_at_epoch_ms: termloop_platform::current_epoch_ms()
                .saturating_add(total.as_millis() as u64),
            ends_at: Instant::now() + total,
            state: Mutex::default(),
        });
        self.measures.begin(&request.run_id, vec![]);
        let setup = container.set_up();
        if container.is_closed() {
            container.remove();
            return Err(RunContainerFailure::CreateFailed);
        }
        if let Some(lease) = &container.managed {
            lease.phase(&request.run_id, "startingAgent");
        }
        let platform = container.platform();
        Ok(PreparedRun {
            container,
            setup,
            platform,
        })
    }
}

fn eligible(r: &RunContainerRequest) -> bool {
    r.environment.enabled
        && r.environment.network == RunNetwork::Open
        && r.docker == OwnDocker::Started
        && !r.makes_image
        && !r.is_background()
}

pub(super) struct Lease {
    vm: Arc<Machine>,
    id: String,
    /// Serialise guest calls with cleanup. A delayed cleanup from a previous
    /// run must never power down its successor.
    packages: Mutex<Option<Arc<RegistryAccess>>>,
    slot: usize,
    started: bool,
    finished: Mutex<bool>,
    cancel: Cancellation,
}

#[derive(Default)]
struct Session {
    host_lock: Option<termloop_platform::ExclusiveFileLock>,
    users: usize,
    ready: bool,
}

impl Machine {
    fn active(&self) -> usize {
        lock(&self.owners).iter().filter(|held| **held).count()
    }
    fn busy(&self) -> bool {
        self.active() != 0
    }

    fn claim(self: &Arc<Self>) -> Option<Lease> {
        self.reserve_slot(3..4, true)
    }

    fn reserve(self: &Arc<Self>, proof: bool) -> Option<Lease> {
        // The helper keeps its workspace while its proposal runs from scratch.
        if proof {
            self.reserve_slot(2..3, false)
        } else {
            self.reserve_slot(0..if self.app_owned { 2 } else { 1 }, false)
        }
    }

    fn reserve_slot(
        self: &Arc<Self>,
        slots: std::ops::Range<usize>,
        exclusive: bool,
    ) -> Option<Lease> {
        let mut owners = lock(&self.owners);
        if owners[3] || (exclusive && owners.iter().any(|o| *o)) {
            return None;
        }
        let slot = slots.into_iter().find(|i| !owners[*i])?;
        owners[slot] = true;
        Some(Lease {
            vm: self.clone(),
            id: termloop_platform::generate_uuid_v4(),
            slot,
            packages: Mutex::default(),
            started: false,
            finished: Mutex::new(false),
            cancel: Cancellation::default(),
        })
    }
}

impl Lease {
    fn connect_packages(
        &mut self,
        access: Option<Arc<RegistryAccess>>,
    ) -> Result<(), &'static str> {
        let Some(access) = access else { return Ok(()) };
        *lock(&self.packages) = Some(access.clone());
        access
            .connect_guest(&self.id, self.slot, |script| self.vm.shell(script))
            .ok_or("Could not start the private package relay.")?;
        self.vm
            .events
            .note("preparing", "Private package relay connected.");
        Ok(())
    }

    fn phase(&self, run: &str, stage: &'static str) {
        if !*lock(&self.finished) && !self.cancel.is_cancelled() {
            lock(&self.vm.preparation)[self.slot] = Some((run.to_owned(), stage));
        }
    }

    pub(super) fn setting_up(&self, run: &str, command: &str) {
        let mut words = command.split_whitespace();
        let phase = match (words.next(), words.next()) {
            (Some("dotnet"), Some("restore"))
            | (Some("npm" | "pnpm" | "yarn"), Some("ci" | "install")) => "restoringPackages",
            _ => "runningSetup",
        };
        self.phase(run, phase);
    }

    pub(super) fn finish(&self) -> bool {
        self.cancel.cancel();
        let mut finished = lock(&self.finished);
        if *finished {
            return true;
        }
        if let Some(access) = lock(&self.packages).take() {
            access.end(&self.id);
            for used in access.uses().values() {
                let message = if used.rejected {
                    "Private registry rejected a request."
                } else if used.accepted {
                    "Private registry accepted package access."
                } else if used.unreachable {
                    "Private registry unreachable."
                } else {
                    continue;
                };
                self.vm.events.note("running", message);
            }
        }
        lock(&self.vm.preparation)[self.slot] = None;
        if self.started && !self.end_job() {
            self.vm
                .events
                .note("failed", "Workspace cleanup failed. Slot remains reserved.");
            return false;
        }
        *finished = true;
        lock(&self.vm.owners)[self.slot] = false;
        true
    }

    pub(super) fn execute(
        &self,
        run: &RunContainer,
        user: CommandUser,
        command: &str,
        bounds: Bounds,
    ) -> Result<(Option<i32>, String, u64), RunCommandRefusal> {
        let began = (termloop_platform::current_epoch_ms(), Instant::now());
        let installing = user == CommandUser::Root;
        if installing {
            self.vm
                .events
                .note("running", "Requested a root command in the project VM.");
        }
        let answer = self.command(command, bounds, installing);
        lock(&run.state).worked += began.1.elapsed();
        let Some(answer) = answer else {
            run.close();
            return Err(RunCommandRefusal::ContainerGone);
        };
        let (output, dropped) =
            bounded_output(&answer.stdout, &answer.stdout_tail, bounds.output_max_bytes);
        let text = bounded_excerpt(command, COMMAND_TEXT_MAX_BYTES);
        run.note_command(
            (command, &text),
            began,
            answer.code,
            &output,
            CommandMemory {
                waited: Duration::ZERO,
                expected_mb: self.vm.project.memory_gib * 1024,
                was_killed: false,
                peak_mb: None,
            },
        );
        self.vm.events.note(
            "running",
            &format!(
                "Command ended with {}.",
                answer
                    .code
                    .map_or_else(|| "a timeout".into(), |code| format!("exit code {code}"))
            ),
        );
        if answer.code.is_none() || answer.code == Some(255) {
            run.close();
        }
        Ok((answer.code, output, dropped))
    }
}

impl ContainerRuntime {
    /// Probe only known package indexes via the same loopback bridge as jobs.
    /// No checkout, setup command, or response body is needed for this.
    pub fn check_runner_packages(
        &self,
        project: &str,
        access: Arc<RegistryAccess>,
    ) -> Result<(), &'static str> {
        let vm = self
            .runner_machine(project)
            .ok_or("Create a runner first.")?;
        let mut lease = vm.claim().ok_or("Runner busy. Try again when idle.")?;
        let result=lease.provision().and_then(|()|lease.connect_packages(Some(access.clone()))).map(|()|{
            for index in access.probe_indexes().take(8){
                let _ = lease.inspect(r#"exec sudo -n systemd-run --quiet --collect --wait --pipe --uid="$(id -u)" --property=RuntimeMaxSec=25 --property=BindReadOnlyPaths=/run/termloop-registry/hosts:/etc/hosts -- curl -q --silent --fail --max-time 20 --cacert /run/termloop-registry/all.pem --output /dev/null -- "$1""#,&[index],Duration::from_secs(30),256);
            }
        });
        if !lease.finish() {
            return Err("Could not confirm runner shutdown.");
        }
        result
    }
}

impl RunContainer {
    pub fn release_runner_docker(&self) -> bool {
        self.managed.as_ref().is_none_or(Lease::quiesce)
    }
}

//! The app owns these VMs. A replacement gets a fresh private Lima home.
//! Core persists the pointer only after a successful boot and shutdown.
use super::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerRequest {
    pub project_id: String,
    pub generation: String,
    cpus: u32,
    memory_gib: u32,
    disk_gib: u32,
    pub auto_setup: bool,
    trust_project: bool,
    install_lima: bool,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Saved {
    id: String,
    generation: String,
    cpus: u32,
    memory_gib: u32,
    disk_gib: u32,
    auto_setup: bool,
    packages: Vec<String>,
}

impl Saved {
    fn machine(&self, events: Arc<Events>) -> Option<Arc<Machine>> {
        if !valid_id(&self.generation)
            || self.packages.len() > 32
            || self
                .packages
                .iter()
                .any(|name| !PACKAGES.contains(&name.as_str()))
        {
            return None;
        }
        let home = termloop_platform::user_home_directory()?
            .join(format!(".tl-{}", self.generation.replace('-', "")));
        let mut apt = Vec::new();
        let mut extra = String::new();
        for name in &self.packages {
            match name.as_str() {
                "dotnet-9" | "dotnet-10" => {
                    apt.extend(["libicu74", "libssl3t64", "libunwind8"]);
                    let major = if name == "dotnet-10" { 10 } else { 9 };
                    extra.push_str(&format!(
                        r#"
sdk=$(docker create mcr.microsoft.com/dotnet/sdk:{major}.0)
mkdir -p /usr/share/dotnet
docker cp "$sdk:/usr/share/dotnet/." /usr/share/dotnet/
docker rm "$sdk"
ln -sf /usr/share/dotnet/dotnet /usr/local/bin/dotnet
dotnet --version
"#
                    ));
                }
                "pnpm" | "yarn" => extra.push_str(&format!("npm install -g {name}\n")),
                "nodejs" => {
                    extra.insert_str(
                        0,
                        r#"node=$(docker create node:22-bookworm-slim)
docker cp "$node:/usr/local/." /usr/local/
docker rm "$node"
node --version
npm --version
"#,
                    );
                }
                "npm" => {}
                name => apt.push(name),
            }
        }
        let mut provision = String::new();
        if !apt.is_empty() {
            provision = format!(
                "apt-get install -qy --no-install-recommends {}\n",
                apt.join(" ")
            );
        }
        provision.push_str(&extra);
        let project = Project {
            id: self.id.clone(),
            cpus: self.cpus,
            memory_gib: self.memory_gib,
            disk_gib: self.disk_gib,
            provision,
        };
        let mut machine = Settings {
            home,
            projects: vec![project],
        }
        .machines()?
        .pop()?;
        let vm = Arc::get_mut(&mut machine)?;
        vm.events = events;
        vm.app_owned = true;
        Some(machine)
    }
}

const PACKAGES: &[&str] = &[
    "dotnet-9",
    "dotnet-10",
    "pnpm",
    "yarn",
    "dotnet-sdk-8.0",
    "nodejs",
    "npm",
    "python3",
    "python3-pip",
    "python3-venv",
    "golang-go",
    "cargo",
    "rustc",
    "default-jdk",
    "maven",
    "gradle",
    "build-essential",
];

#[derive(Default)]
pub(super) struct Events(Mutex<History>);
#[derive(Default)]
struct History {
    state: String,
    lines: VecDeque<String>,
}
impl Events {
    pub(super) fn note(&self, state: &str, line: &str) {
        let mut h = lock(&self.0);
        h.state = state.into();
        if h.lines.len() >= 60 {
            h.lines.pop_front();
        }
        h.lines.push_back(format!(
            "{} {}",
            termloop_platform::current_epoch_ms(),
            line
        ));
    }
}

struct Active {
    vm: Arc<Machine>,
    saved: Saved,
}
#[derive(Default)]
struct Slot {
    active: Option<Active>,
    preparing: bool,
    attempt: Option<Arc<Events>>,
}
#[derive(Default)]
pub(crate) struct Registry {
    slots: Mutex<BTreeMap<String, Slot>>,
    pub(super) enabled: bool,
}
impl Registry {
    pub(super) fn active(&self, id: &str) -> Option<Arc<Machine>> {
        lock(&self.slots)
            .get(id)?
            .active
            .as_ref()
            .map(|a| a.vm.clone())
    }
    pub(super) fn load(&mut self, state: &Path, warn: &dyn Fn(&str)) {
        let dir = state.join("runner-vms");
        let Ok(names) = termloop_platform::plain_file_names_if_present(&dir, 1024) else {
            warn("Cannot list runner-vms.");
            return;
        };
        self.enabled = true;
        for name in names.unwrap_or_default() {
            let Some(id) = name
                .to_str()
                .and_then(|n| n.strip_suffix(".json"))
                .filter(|id| valid_id(id))
            else {
                continue;
            };
            let load = || {
                let bytes = termloop_platform::read_bounded_file(&dir.join(&name), 8192).ok()?;
                let saved: Saved = serde_json::from_slice(&bytes).ok()?;
                if saved.id != id {
                    return None;
                }
                let vm = saved.machine(Default::default())?;
                vm.events.note(
                    "stopped",
                    "Loaded saved runner. VM health will be checked on the next run.",
                );
                Some(Active { vm, saved })
            };
            let mut slots = lock(&self.slots);
            let slot = slots.entry(id.into()).or_default();
            slot.active = load();
            if slot.active.is_none() {
                warn("Cannot load a saved runner.");
                let events = Arc::new(Events::default());
                events.note(
                    "failed",
                    "The saved VM configuration is invalid. Ask the server operator to restore it.",
                );
                slot.attempt = Some(events);
            }
        }
    }
}

impl ContainerRuntime {
    pub fn runner_activation_failed(&self, id: &str) {
        if let Some(vm) = self.runner_machine(id) {
            vm.events.note(
                "failed",
                "VM saved but environment activation failed. Check project permissions and retry.",
            );
        }
    }
    pub fn runner_preparing(&self, id: &str) -> bool {
        lock(&self.runners.slots)
            .get(id)
            .is_some_and(|s| s.preparing)
    }
    pub fn runner_control(&self, id: &str) -> Option<Value> {
        if !self.runners.enabled || !valid_id(id) || self.managed.iter().any(|m| m.project.id == id)
        {
            return None;
        }
        let slots = lock(&self.runners.slots);
        let slot = slots.get(id);
        let active = slot.and_then(|s| s.active.as_ref());
        let events = slot
            .and_then(|s| s.attempt.as_ref())
            .or_else(|| active.map(|a| &a.vm.events));
        let history = events.map(|e| lock(&e.0));
        let state = history.as_ref().map_or("absent", |h| h.state.as_str());
        let state = if active.is_some_and(|a| a.vm.busy()) && state == "stopped" {
            "running"
        } else {
            state
        };
        Some(json!({
            "generation":active.map_or("",|a|&a.saved.generation),
            "state":state,
            "activeJobs":active.map_or(0, |a| a.vm.active()),
            "autoSetup":active.is_none_or(|a|a.saved.auto_setup),
            "logs":history.as_ref().map(|h|h.lines.clone()).unwrap_or_default(),
        }))
    }
    pub fn begin_runner(self: &Arc<Self>, req: RunnerRequest) -> Result<RunnerBuild, &'static str> {
        let id = &req.project_id;
        if !req.trust_project || self.runner_control(id).is_none() {
            return Err("Only explicitly trusted Projects can use app-managed runners.");
        }
        let saved = Saved {
            id: id.clone(),
            generation: termloop_platform::generate_uuid_v4(),
            cpus: req.cpus,
            memory_gib: req.memory_gib,
            disk_gib: req.disk_gib,
            auto_setup: req.auto_setup,
            packages: vec![],
        };
        let events = Arc::new(Events::default());
        saved
            .machine(events.clone())
            .ok_or("Check the resource limits and server home directory.")?;
        let mut slots = lock(&self.runners.slots);
        if slots.len() >= 64 && !slots.contains_key(id) {
            return Err("The runner limit has been reached.");
        }
        let slot = slots.entry(id.clone()).or_default();
        if slot.preparing || slot.active.as_ref().is_some_and(|a| a.vm.busy()) {
            return Err("The runner is busy. Wait until it is idle.");
        }
        if slot.active.as_ref().map_or("", |a| &a.saved.generation) != req.generation {
            return Err("Runner changed. Refresh Project settings.");
        }
        slot.preparing = true;
        events.note("preparing", "Preparing a new Ubuntu 24.04 VM.");
        slot.attempt = Some(events.clone());
        Ok(RunnerBuild {
            runtime: self.clone(),
            saved,
            events,
            install: req.install_lima,
            ready: None,
            finished: false,
        })
    }
}

pub struct RunnerBuild {
    runtime: Arc<ContainerRuntime>,
    saved: Saved,
    events: Arc<Events>,
    install: bool,
    ready: Option<Arc<Machine>>,
    finished: bool,
}
impl RunnerBuild {
    pub fn project_id(&self) -> &str {
        &self.saved.id
    }
    pub fn auto_setup(&self) -> bool {
        self.saved.auto_setup
    }
    pub fn prepare(&mut self, packages: Vec<String>) -> Result<(), &'static str> {
        self.saved.packages = packages;
        let vm = self
            .saved
            .machine(self.events.clone())
            .ok_or("Unsupported SDK selection.")?;
        if self.saved.auto_setup {
            self.events.note(
                "preparing",
                if self.saved.packages.is_empty() {
                    "No supported SDK detected. Installing base tools only."
                } else {
                    "Repository scanned. Using Ubuntu packages."
                },
            );
            if !self.saved.packages.is_empty() {
                self.events
                    .note("preparing", &self.saved.packages.join(", "));
            }
        }
        lima::ensure_lima(self.install, &self.events)?;
        let mut lease = vm.claim().ok_or("The new VM is busy.")?;
        self.events.note(
            "preparing",
            "Starting Ubuntu. The first boot downloads the image.",
        );
        let result = lease.provision();
        if !lease.finish() {
            return Err("Cannot confirm VM shutdown. Check Lima on the server.");
        }
        result?;
        self.events
            .note("preparing", "Health checks passed. Saving runner settings.");
        self.ready = Some(vm);
        Ok(())
    }
    pub fn manifest(&self) -> Option<(PathBuf, Vec<u8>)> {
        self.ready.as_ref()?;
        let path = self
            .runtime
            .identity_path
            .parent()?
            .join("runner-vms")
            .join(format!("{}.json", self.saved.id));
        Some((path, serde_json::to_vec(&self.saved).ok()?))
    }
    pub fn activate(mut self) {
        let Some(vm) = self.ready.take() else { return };
        let mut slots = lock(&self.runtime.runners.slots);
        let slot = slots.get_mut(&self.saved.id).expect("reserved slot");
        slot.active = Some(Active {
            vm,
            saved: self.saved.clone(),
        });
        slot.preparing = false;
        slot.attempt = None;
        self.events
            .note("ready", "Ready. The VM will start on demand.");
        self.finished = true;
    }
    pub fn fail(&mut self, message: &'static str) {
        self.events.note("failed", message);
        if let Some(slot) = lock(&self.runtime.runners.slots).get_mut(&self.saved.id) {
            slot.preparing = false;
        }
        self.finished = true;
    }
}
impl Drop for RunnerBuild {
    fn drop(&mut self) {
        if !self.finished {
            self.fail("Setup interrupted. Retry when the server is available.");
        }
    }
}

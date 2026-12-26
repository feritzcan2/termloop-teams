//! All shell programs here run in the guest. Host processes are exact argv
//! calls through platform. No host paths are mounted or agent sockets forwarded.
use super::*;
use termloop_platform::{run_command, run_command_keeping_tail};

const BOOT: Duration = Duration::from_secs(600);
const INSTALL: Duration = Duration::from_secs(1200);
const STOP: Duration = Duration::from_secs(120);
const PREPARE: &str = include_str!("prepare.sh");
const CLEAN: &str = include_str!("clean.sh");
const EXEC: &str = r#"unit=$1
seconds=$2
mode=$3
set --
root=/var/lib/termloop-jobs/$unit
# Privileged installs use the guest's own home and package configuration.
# Never import job-supplied environment files or registry settings as root.
if [ "$mode" = install ]; then
  exec sudo -n systemd-run --quiet --collect --wait --pipe --unit="tl-$unit" --uid=0 \
    --property="BindPaths=$root/workspace:/workspace $root/docker.sock:/run/docker.sock" \
    --property=PrivateTmp=yes --property="RuntimeMaxSec=$seconds" --property=TimeoutStopSec=5 \
    --working-directory=/ --setenv=HOME=/root --setenv=DEBIAN_FRONTEND=noninteractive \
    -- /usr/bin/flock -w 30 -E 75 /run/termloop-install.lock /bin/sh -s 2>&1
fi
d=/run/termloop-registry-$unit
if [ -d "$d" ]; then
  set -- "--property=BindReadOnlyPaths=$d/hosts:/etc/hosts" "--property=EnvironmentFile=$d/env" "--setenv=SSL_CERT_FILE=$d/all.pem" "--setenv=NODE_EXTRA_CA_CERTS=$d/ca.pem" "--setenv=CURL_CA_BUNDLE=$d/all.pem" "--setenv=REQUESTS_CA_BUNDLE=$d/all.pem" "--setenv=PIP_CERT=$d/all.pem" "--setenv=CARGO_HTTP_CAINFO=$d/all.pem"
fi
exec sudo -n systemd-run "$@" --property="BindPaths=$root/workspace:/workspace $root/docker.sock:/run/docker.sock" --property="BindReadOnlyPaths=$root/source:/source" --property=PrivateTmp=yes --quiet --collect --wait --pipe --unit="tl-$unit" --uid="$(id -u)" --working-directory=/workspace --property="RuntimeMaxSec=$seconds" --property=TimeoutStopSec=5 --setenv=HOME="$root/home" --setenv=COMPOSE_PROJECT_NAME="tl-$unit" --setenv=XDG_CACHE_HOME=/var/cache/termloop --setenv=npm_config_cache=/var/cache/termloop/npm --setenv=NUGET_PACKAGES=/var/cache/termloop/nuget -- /bin/sh -s 2>&1"#;

const HOST_PATH: &str =
    "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:/home/linuxbrew/.linuxbrew/bin";

fn isolated_host(path: &Path) -> Option<CommandRequest> {
    Some(
        CommandRequest::isolated(path)
            .environment("HOME", termloop_platform::user_home_directory()?)
            .environment("PATH", HOST_PATH),
    )
}

fn host(program: &str) -> Option<CommandRequest> {
    isolated_host(termloop_platform::resolve_executable(program).ok()?.path())
}

// Homebrew ships a shebang entry point. Keep the native-only resolver for
// limactl and tar, and restrict package-manager discovery to known paths.
fn homebrew(search: &str) -> Option<CommandRequest> {
    let env = termloop_platform::LaunchEnvironment::isolated_process_baseline()
        .with_explicit("PATH", search);
    let target = termloop_platform::resolve_launch_target("brew", &env).ok()?;
    let (path, args) = target.command_line(["install", "lima"]);
    Some(
        isolated_host(&path)?
            .args(args)
            .environment("HOMEBREW_NO_AUTO_UPDATE", "1")
            .environment("HOMEBREW_NO_INSTALL_CLEANUP", "1")
            .environment("HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK", "1"),
    )
}

fn ok(request: CommandRequest, timeout: Duration) -> bool {
    let answer = run_command(request.timeout(timeout).output_limit(8192));
    #[cfg(test)]
    if let Ok(ref a) = answer
        && !a.success()
    {
        eprintln!(
            "Lima test failed {:?}: {}",
            a.termination,
            String::from_utf8_lossy(&a.stderr)
        );
    }
    answer.is_ok_and(|r| r.success())
}

impl Machine {
    fn name(&self) -> String {
        if self.app_owned {
            return "runner".into();
        }
        format!("tl-{}", self.project.id.replace('-', ""))
    }
    fn lima(&self) -> Option<CommandRequest> {
        Some(host("limactl")?.environment("LIMA_HOME", &self.home))
    }
    pub(super) fn shell(&self, script: &str) -> Option<CommandRequest> {
        Some(self.lima()?.args([
            "shell",
            "--workdir=/",
            &self.name(),
            "--",
            "sh",
            "-c",
            script,
            "termloop",
        ]))
    }
    // Never adopt a non-plain instance, even if somebody gives it our name.
    fn status(&self) -> Option<String> {
        let reply = run_command(
            self.lima()?
                .args(["list", "--json"])
                .timeout(INSPECT_TIMEOUT)
                .output_limit(1024 * 1024),
        )
        .ok()?;
        if !reply.success() || reply.stdout_truncated {
            return None;
        }
        for line in std::str::from_utf8(&reply.stdout).ok()?.lines() {
            let item: serde_json::Value = serde_json::from_str(line).ok()?;
            if item["name"] != self.name() {
                continue;
            }
            if item["cpus"] != self.project.cpus
                || item["memory"] != u64::from(self.project.memory_gib) << 30
                || item["disk"] != u64::from(self.project.disk_gib) << 30
                || item["config"]["plain"] != true
                || item["config"]["mounts"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
                || item["config"]["ssh"]["forwardAgent"] == true
            {
                return None;
            }
            return Some(item["status"].as_str()?.to_owned());
        }
        Some("Absent".into())
    }
    fn boot(&self) -> Option<()> {
        let name = self.name();
        let marker = self.home.join(&name).join("termloop-owner");
        let status = self.status()?;
        match status.as_str() {
            "Absent" => {
                let create = self.lima()?.args([
                    "create",
                    "-y",
                    "--plain",
                    "--mount-none",
                    "--name",
                    &name,
                    "--memory",
                    &self.project.memory_gib.to_string(),
                    "--cpus",
                    &self.project.cpus.to_string(),
                    "--disk",
                    &self.project.disk_gib.to_string(),
                    "template:ubuntu-24.04",
                ]);
                if !ok(create, BOOT) || self.status()?.as_str() != "Stopped" {
                    return None;
                }
                termloop_platform::create_private_file(&marker, self.project.id.as_bytes()).ok()?;
            }
            "Stopped" | "Running" => {
                let owner = termloop_platform::read_bounded_file_if_present(&marker, 64).ok()??;
                if owner != self.project.id.as_bytes() {
                    return None;
                }
                if status == "Running" {
                    // Only recover a dedicated app VM under the cross-process lease.
                    // A guest command may have outlived its server.
                    if !self.app_owned {
                        return None;
                    }
                    let idle = self.shell(
                        r#"set -eu
units=$(systemctl list-units 'tl-*.service' --no-legend)
test -z "$units"
ids=$(sudo -n docker ps -q)
test -z "$ids""#,
                    )?;
                    if !ok(idle, INSPECT_TIMEOUT) {
                        self.events.note(
                            "preparing",
                            "The VM is already running and could not be confirmed idle.",
                        );
                        return None;
                    }
                    self.events.note(
                        "preparing",
                        "Restarting an idle VM left running after server shutdown.",
                    );
                    if !ok(self.lima()?.args(["stop", &name]), STOP) {
                        return None;
                    }
                }
            }
            _ => return None,
        }
        ok(self.lima()?.args(["start", "-y", &name]), BOOT).then_some(())
    }
    pub(super) fn stop(&self) -> bool {
        match self.status().as_deref() {
            Some("Stopped" | "Absent") => true,
            Some("Running") => {
                if let Some(clean) = self.shell(CLEAN) {
                    let _ = ok(clean, STOP);
                }
                self.lima()
                    .is_some_and(|cmd| ok(cmd.args(["stop", &self.name()]), STOP))
            }
            _ => false,
        }
    }

    /// The archive is local to this transfer. Never follow checkout symlinks
    /// or copy the checkout's Git metadata. Core supplies a sanitised Git view.
    fn send(&self, source: &Path, git: bool, id: &str) -> Option<()> {
        let path = self
            .home
            .join(format!("{}.tar", termloop_platform::generate_uuid_v4()));
        let mut tar = host("tar")?
            .cwd(source)
            .environment("COPYFILE_DISABLE", "1")
            .args(["-cf"])
            .args([&path]);
        if !git {
            tar = tar.args(["--exclude=.git"]);
        }
        let copy = self
            .lima()?
            .args(["copy", "--backend=scp", "--"])
            .args([&path])
            .args([format!("{}:/tmp/termloop-{id}.tar", self.name())]);
        let unpack=self.shell(if git {
            r#"set -eu; cd "/var/lib/termloop-jobs/$1"; mkdir workspace/.git; tar -xf "/tmp/termloop-$1.tar" -C workspace/.git; rm "/tmp/termloop-$1.tar""#
        } else {
            r#"set -eu; cd "/var/lib/termloop-jobs/$1"; tar -xf "/tmp/termloop-$1.tar" -C workspace; sudo -n tar --no-same-owner -xf "/tmp/termloop-$1.tar" -C source; sudo -n chmod -R a+rX source; rm "/tmp/termloop-$1.tar""#
        })?.args([id]);
        termloop_platform::create_private_file(&path, &[]).ok()?;
        let sent =
            ok(tar.args(["."]), COPY_TIMEOUT) && ok(copy, COPY_TIMEOUT) && ok(unpack, COPY_TIMEOUT);
        termloop_platform::remove_file_if_present(&path).ok()?;
        sent.then_some(())
    }
}

impl Lease {
    pub(super) fn provision(&mut self) -> Result<(), &'static str> {
        let vm = &self.vm;
        let mut session = lock(&vm.session);
        if session.users == 0 {
            termloop_platform::ensure_private_directory(&vm.home)
                .map_err(|_| "Runner directory unavailable.")?;
            let held = termloop_platform::try_lock_private_file(
                &vm.home.join(format!("{}.lock", vm.name())),
            )
            .map_err(|_| "Could not acquire the runner lock. Check for another Teams server.")?;
            vm.boot()
                .ok_or("Managed runner: Lima could not start a plain Ubuntu VM.")?;
            session.host_lock = Some(held);
            session.users = 1;
            self.started = true;
            vm.events.note(
                "preparing",
                "Checking Git, Docker Engine, Compose and selected SDKs.",
            );
            let prepare = vm
                .shell(PREPARE)
                .ok_or("Managed runner: limactl unavailable.")?
                .stdin(vm.project.provision.as_bytes().to_vec());
            if !ok(prepare, INSTALL) {
                return Err("Managed runner: provisioning or Docker health check failed.");
            }
            session.ready = true;
        } else {
            if !session.ready {
                return Err("Runner setup did not finish.");
            }
            session.users += 1;
            self.started = true;
        }
        Ok(())
    }

    fn job(&self) -> bool {
        self.vm
            .shell(include_str!("job.sh"))
            .is_some_and(|cmd| ok(cmd.args([&self.id, include_str!("docker_gate.py")]), STOP))
    }

    pub(super) fn end_job(&self) -> bool {
        if !self
            .vm
            .shell(include_str!("end_job.sh"))
            .is_some_and(|cmd| ok(cmd.args([&self.id]), STOP))
        {
            return false;
        }
        let mut session = lock(&self.vm.session);
        if session.users == 1 {
            session.ready = false;
            if !self.vm.stop() {
                return false;
            }
            self.vm.events.note("stopped", "VM stopped.");
            session.host_lock.take();
        }
        session.users -= 1;
        true
    }

    pub(super) fn prepare(&mut self, r: &RunContainerRequest) -> Result<(), &'static str> {
        self.provision()?;
        self.phase(&r.run_id, "workspace");
        if !self.job() {
            return Err("Cannot prepare the job directory or Docker socket.");
        }
        let vm = &self.vm;
        vm.send(&r.source, false, &self.id)
            .ok_or("Managed runner: could not transfer the checkout.")?;
        if let Some(git) = &r.git {
            vm.send(git, true, &self.id)
                .ok_or("Managed runner: could not transfer the Git view.")?;
        }
        Ok(())
    }

    pub(crate) fn inspect(
        &self,
        script: &str,
        args: &[String],
        timeout: Duration,
        limit: usize,
    ) -> Option<ContainerAnswer> {
        let root = format!("/var/lib/termloop-jobs/{}", self.id);
        let script = script
            .replace("/workspace", &format!("{root}/workspace"))
            .replace("/source", &format!("{root}/source"))
            .replace(
                "/run/termloop-registry",
                &format!("/run/termloop-registry-{}", self.id),
            );
        self.call(self.vm.shell(&script)?.args(args), timeout, limit)
    }
    fn call(
        &self,
        cmd: CommandRequest,
        timeout: Duration,
        limit: usize,
    ) -> Option<ContainerAnswer> {
        let guard = lock(&self.finished);
        if *guard || self.cancel.is_cancelled() {
            return None;
        }
        let (head, tail) = split(limit);
        let (out, stdout_tail) = run_command_keeping_tail(
            cmd.cancelled_by(&self.cancel)
                .timeout(timeout)
                .output_limit(head),
            tail,
        )
        .ok()?;
        Some(ContainerAnswer {
            code: match out.termination {
                CommandTermination::Exited { code } => Some(code),
                _ => None,
            },
            stdout: out.stdout,
            stdout_tail,
            stderr: out.stderr,
        })
    }
    pub(super) fn command(
        &self,
        command: &str,
        bounds: Bounds,
        installing: bool,
    ) -> Option<ContainerAnswer> {
        let cmd = self
            .vm
            .shell(EXEC)?
            .args([
                self.id.as_str(),
                &bounds.timeout.as_secs().max(1).to_string(),
                if installing { "install" } else { "job" },
            ])
            .stdin(command.as_bytes().to_vec());
        self.call(cmd, bounds.timeout, bounds.output_max_bytes)
    }
    pub(crate) fn quiesce(&self) -> bool {
        let finished = lock(&self.finished);
        if *finished || self.cancel.is_cancelled() {
            return false;
        }
        self.vm
            .shell(
                r#"set -eu
sudo -n systemctl stop "termloop-docker-$1.service"
sudo -n rm -f "/var/lib/termloop-jobs/$1/docker.sock""#,
            )
            .is_some_and(|cmd| ok(cmd.args([&self.id]), STOP))
            && self.job()
    }
}

pub(super) fn ensure_lima(install: bool, events: &control::Events) -> Result<(), &'static str> {
    if host("limactl").is_some() {
        return Ok(());
    }
    if !install {
        return Err(
            "Lima is missing. Allow installation or ask the server operator to provide limactl.",
        );
    }
    static INSTALLING: Mutex<()> = Mutex::new(());
    let _guard = lock(&INSTALLING);
    if host("limactl").is_some() {
        return Ok(());
    }
    let brew = homebrew(HOST_PATH).ok_or("Homebrew was not found in the standard installation directories. Install Lima on the server or make limactl available on PATH.")?;
    events.note("preparing", "Installing Lima on the server with Homebrew.");
    if ok(brew, INSTALL) && host("limactl").is_some() {
        Ok(())
    } else {
        Err("Homebrew could not install Lima. Check server permissions, network and PATH.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_homebrew_script_with_fixed_install_arguments() {
        let folders = crate::tests::Folders::new();
        let brew = folders.0.join("brew");
        std::fs::write(&brew, b"#!/bin/sh\ntest \"$#\" = 2 && test \"$1\" = install && test \"$2\" = lima && test \"$HOMEBREW_NO_AUTO_UPDATE\" = 1\n").unwrap();
        let Some(chmod) = host("chmod") else { return };
        assert!(ok(
            chmod.args(["700"]).args([&brew]),
            Duration::from_secs(5)
        ));
        let install =
            homebrew(folders.0.to_str().unwrap()).expect("resolve the script entry point");
        assert!(ok(install, Duration::from_secs(5)));
    }
}

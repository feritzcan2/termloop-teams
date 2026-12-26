# TermLoop Teams on your own server

There are two ways to install it:

| | One command on a Linux host | Container |
| --- | --- | --- |
| Review pull requests and follow merges | yes | yes |
| Agents that build, test and write code | With Lima and a managed runner | no |
| Needs | Docker, Git, systemd | Docker with Compose |

## Install on a Linux host

Docker builds the server. Command-enabled jobs also require virtualization and Lima. It takes
about 10 minutes, 4 GB of memory and 15 GB of disk space the first time.

```sh
git clone https://github.com/feritzcan2/termloop-teams.git
cd termloop-teams/deploy/teams
./install.sh
```

Run it as the user who will own the server, not as root. A user of its own
is best, because the agents can read what that user can. If something is missing, the script says what
to do and stops before it changes anything.

It ends with the four steps that are left: open the dashboard, enter a one-time
code, sign the agent in, and connect GitHub. After that:

- **Another port:** `./install.sh --port 9000`.
- **Behind your own TLS proxy:** `./install.sh --origin https://teams.example.com`,
  and forward that address to `http://127.0.0.1:8480` with WebSocket upgrades
  and the `Origin` header unchanged.
- **Upgrade:** `git pull && ./install.sh`. It keeps your settings, and a copy of
  the state from before the upgrade in `~/.local/share/termloop-teams`.
- **Manage it:** with `~/.local/bin/termloopctl`, as the dashboard shows.
- **Log:** `journalctl --user -u termloop-teams`.

The rest of this page is about the container.

## In a container

This runs the server and its web dashboard behind a bundled
reverse proxy (Caddy). The daemon listens on loopback only; the two containers
share one network namespace, and only the proxy is published, on
`127.0.0.1:8480` by default.

You need Docker with BuildKit and Docker Compose 2.24 or newer, and about 4 GB
of memory for the build. The image builds for `linux/arm64` and `linux/amd64`.

Run every command below in this directory (`deploy/teams`).

## Build and start

Settings go in a file named `.env` here. All are optional, and none is secret:

| Setting | Default | Meaning |
| --- | --- | --- |
| `TERMLOOP_PORT` | `8480` | Host port of the dashboard |
| `TERMLOOP_BIND` | `127.0.0.1` | Host address it is published on |
| `CLAUDE_CODE_VERSION` | empty | Exact Claude Code version to build in, such as `2.1.356` |
| `CODEX_VERSION` | empty | Exact Codex version to build in, such as `0.179.0` |
| `TERMLOOP_IMAGE_TAG` | `local` | Tag of the built image |

```sh
docker compose up -d --build --wait
docker compose ps
```

The first start creates the data volume and turns the dashboard on. It does
that once; what you change later with `termloopctl access` is kept.

### Teams mode

The daemon always starts as TermLoop Teams. Older services may still set
`TERMLOOP_PRODUCT=teams`. Any other explicit value prevents startup before
the daemon opens its state.

### Upgrading from control protocol v9

Upgrade the daemon, Companion, CLI and web assets together. Reload open
dashboards after the upgrade. A v9 client cannot connect to a v10 daemon.
Finish any pending Jira issue proposals before stopping the old daemon.
The v10 server no longer offers the proposal tool, manual session launch,
personal agent editors or the Desktop workflow and routine editors.
Existing project settings and pull request sources stay in the Teams store.

### Agent CLIs

The image contains neither Claude Code nor Codex by default. They are separate
products with their own licenses and release schedules, and they add about
350 MB of compressed image. Choose one of these ways:

- **In the image, pinned.** Set the version in `.env` and rebuild. This suits
  servers that must be reproducible. Both come from their official npm packages.
- **On the volume.** `docker compose exec termloop termloopctl agent install --agent claude`
  (or `codex`) installs the current version for the server's user. It survives
  image upgrades, and it is used in preference to one in the image.

**Codex needs one more setting.** Codex runs commands in its own sandbox,
which needs user namespaces, and Docker's default seccomp profile blocks them.
Without them a read-only Codex agent cannot run any command. Add
`compose.codex.yaml` to turn that profile off for the daemon's container:

```sh
docker compose -f compose.yaml -f compose.codex.yaml up -d
```

This exposes more of the host's kernel to the container, so leave it out if you
use only Claude Code. On hosts that enforce AppArmor (Ubuntu, for example) you
may also have to allow it there.

## First-time set-up

1. **Allow the dashboard's address.** Browsers are refused until their exact
   origin is listed. The command replaces the list; repeat `--allow-origin` for
   more than one.

   ```sh
   docker compose exec termloop termloopctl access browser --allow-origin http://localhost:8480
   ```

   Use the scheme, host and port you type in the browser. Anything but
   `localhost` and `127.0.0.1` must be `https`.

2. **Pair the first administrator.** Open the dashboard, then issue a code and
   enter it there. It works once, for two minutes.

   ```sh
   docker compose exec termloop termloopctl access pair --name "Your name"
   ```

   Add `--scope readOnly` for someone who may only watch.

3. **Sign the agents in.** This prints a link to open in your own browser.

   ```sh
   docker compose exec termloop termloopctl agent login --agent claude
   docker compose exec termloop termloopctl agent login --agent codex
   docker compose exec termloop termloopctl agent status
   ```

4. **Connect GitHub.** Sign `gh` in, and let Git use that sign-in:

   ```sh
   docker compose exec termloop gh auth login --hostname github.com --git-protocol https
   docker compose exec termloop gh auth setup-git
   ```

   Then create the server's GitHub App on the dashboard's GitHub page.

5. **Add a project.** Keep repositories on the volume, under `/data/projects`:

   ```sh
   docker compose exec termloop git clone https://github.com/<owner>/<repo>.git /data/projects/<repo>
   docker compose exec termloop termloopctl project-create --name <name> --folder /data/projects/<repo>
   docker compose exec termloop termloopctl teams status --project <project id>
   ```

   `teams status` lists what is still missing and the command for each.

## Reaching it from other machines

**Behind your own TLS proxy.** Leave the default publish address and forward
`https://teams.example.com` to `http://127.0.0.1:8480`, including WebSocket
upgrades. Pass the `Origin` header on unchanged. Then allow the origin:

```sh
docker compose exec termloop termloopctl access browser --allow-origin https://teams.example.com
```

**With the bundled proxy.** It obtains and renews the certificate itself. The
name must resolve to this host, and ports 80 and 443 must be reachable. This
publishes on every address of the host.

```sh
echo 'TERMLOOP_HOSTNAME=teams.example.com' >> .env
docker compose -f compose.yaml -f compose.tls.yaml up -d --build --wait
docker compose exec termloop termloopctl access browser --allow-origin https://teams.example.com
```

To avoid repeating `-f`, set
`COMPOSE_FILE=compose.yaml:compose.tls.yaml` in `.env`.

For a quick look from your own machine, an SSH tunnel is enough:
`ssh -L 8480:127.0.0.1:8480 <server>`, then open `http://localhost:8480`.

## Upgrade

Back up first. Then update the checkout, and build and replace the containers:

```sh
git pull
docker compose build
docker compose up -d --wait
```

The daemon migrates its own state when it starts. To go back to an older
version, restore the backup you made with it. Running agents stop during the
upgrade.

## Backup and restore

Everything that lasts is in the `data` volume. Stop the daemon for a consistent
copy:

```sh
docker compose stop termloop
docker compose run --rm --no-deps -T --entrypoint tar termloop -C /data -czf - . > termloop-backup.tgz
docker compose start termloop
```

Treat that file as a secret. To restore, stop the daemon and unpack into an
empty volume:

```sh
docker compose run --rm --no-deps -T --entrypoint tar termloop -C /data -xzf - < termloop-backup.tgz
```

The `proxy-data` volume holds only TLS certificates, which can be issued again.

## Not available in the image

Command-enabled agents and writers need a managed Ubuntu runner on a
native Teams server with Lima. The server image cannot create this VM.
Leave the host Docker socket unmounted. Read-only steps without commands,
the dashboard, the GitHub App and published verdicts work without a VM.

## Security notes

- Only the proxy is published, and only on the host's loopback unless you change
  `TERMLOOP_BIND` or add `compose.tls.yaml`.
- The daemon and its agents run as uid 10001 without capabilities and cannot
  gain any. For a bind mount in place of the volume, make the directory
  writable by that uid.
- The volume holds the agent and GitHub sign-ins and the GitHub App's private
  key. The key is encrypted, but its encryption key is on the same volume, so
  whoever can read the volume can use them.
- Agents run as the same user as the daemon, so they can read the volume too.
  Give this server access only to repositories you trust.
- Anyone who can run `docker` on the host is an administrator of this server.

## If something is wrong

- `docker compose logs termloop` shows the daemon's log.
- **The dashboard answers 502 although `termloop` is healthy.** The proxy was
  restarted alone, so the daemon is still in its old network. Run
  `docker compose restart proxy`; Compose restarts both.
- **The dashboard loads but cannot connect or pair.** Its address is not an
  allowed origin; `docker compose exec termloop termloopctl access status` lists
  them.
- **It is not back after the host restarted.** Run `docker compose up -d`.

## Managed Runner in Project settings

On a native Teams server, open **Project settings → Runner → Create Runner**
as an administrator. Choose CPU, RAM and disk capacity. **Auto Setup** reads
the first tracked branch through the existing Git reader. No branch is
needed for a base VM with Auto Setup off. Confirm the Project is trusted
before starting. This enables commands, open networking and Docker for
eligible jobs. It replaces the Project's configured environment image
and keeps its per-run setup commands. Check those commands for compatibility
with Ubuntu. The same trust and network considerations below apply.

Teams runs up to two workflow jobs in one app-managed VM per Project.
Each job has a fresh checkout and home. A helper can reserve a separate
workspace to verify its proposal. The first job to use Docker holds the
engine until it finishes or releases it for verification. Other jobs can
continue non-Docker work. The last job stops the VM. SDKs, NuGet and npm
package caches and Docker images persist across starts.

Agents with Run Commands can explicitly request guest root with `asRoot`.
This includes trials, helpers and replayed verification commands. Root starts
in `/` with its own home, and installs are serialized across jobs. Agents are
instructed to verify missing tools and retry the original command once without
root. This is prompt guidance. Root can change the entire VM, including other
jobs and persistent tools. Only enable this for mutually trusted workloads.

Admins can use **Runner → Check access** on an idle VM. Teams discovers
private feeds on the first tracked branch and probes supported package
indexes through the server relay. Credentials stay on the server. An
accepted index does not guarantee access to every package. An unconfigured
Project cannot fall back to a host build container.

The server needs virtualization, internet access and Lima. The optional
installation checkbox lets Teams run `brew install lima` if Lima is absent
and Homebrew is available. The dashboard client needs neither Lima nor
Docker. The VM installs Git, Docker Engine and Compose at first boot.
Auto Setup supports .NET SDK 8, 9 and 10, Node.js 22, npm, pnpm, Yarn,
Python 3, Go, Rust and Java tooling. It chooses tool families, without
guaranteeing every pinned version or installing private dependencies.
The Ubuntu package repositories, Docker Hub, Microsoft container registry
or npm may be needed. No repository script runs during VM provisioning.

**Preparing** covers repository detection, first boot and the Docker
health check. **Ready** means the VM was prepared and stopped for on-demand
use. **Running** and **Stopped** track jobs. After daemon restart the
saved runner shows Stopped until the next health check. **Logs** shows
admins the last 60 setup and job events for the current daemon session,
including command exit codes. Command text and stdout stay out of this log.
**Failed** includes a short reason. Resolve it and retry from the panel.

Manual check trials appear in **Runs** while Teams prepares the workspace.
The same row follows VM startup, setup commands and agent launch. If a
trial ends before the agent starts, check the workflow step and runner logs.

After a server interruption, the next job can restart an idle app-created
VM. Teams checks its ownership marker and configuration, holds an exclusive
host lock and checks for active job services and Docker containers in the
guest. If any check fails, inspect the runner before retrying. Keep the
VM dedicated to Teams. Other processes inside it can be interrupted.

**Rebuild** requires the currently displayed generation and no active job.
It provisions a new disk before changing the active VM. A failed provision
leaves the previous VM selected. A successful replacement keeps the old
disk for recovery. Plan space for both. The active pointer is in
`runner-vms/<project-id>.json` under the Teams state directory. Each VM
uses the daemon account's `~/.tl-<generation without hyphens>` Lima home
and the instance name `runner`. Inspect the pointer before any manual disk
cleanup. Never remove an active generation.

### Operator configuration for the original pilot

On a native Teams daemon, an operator can dedicate one persistent Ubuntu
24.04 VM to a trusted Project. The pilot has been exercised on an Apple
Silicon Mac with Lima 2.3.0. The Linux installer and Compose service do
not install Lima. Managed workflow commands use
Docker Engine and Compose installed by Teams **inside the VM**.

Only enrol Projects where every permitted contributor and every build
script can be trusted with guest root, the private network and future
runs of the same Project. The VM has open networking. Installed software,
package caches, Docker images and other machine state persist. The fresh
checkout and job home separate routine builds. They cannot protect a
later run against a malicious guest administrator.

1. Make `limactl` available on the daemon user's PATH. Allow virtualization,
   Ubuntu image downloads and apt access. Give each daemon its own short,
   absolute Lima home on a private disk. Its parent must exist. Never share
   it with another daemon or a personal Lima installation.
2. Copy [managed-runners.example.json](managed-runners.example.json) to
   `managed-runners.json` in the Teams server state directory. Restrict
   write access to the operator. Replace the sample path, Project UUID
   and resources. The optional `provision` script runs as guest root on
   first setup and retries if setup fails. Use idempotent commands for
   the SDKs your build requires. Never include credentials. No script
   is read from the repository for this step.
3. In a maintenance window with no active jobs, start the daemon with
   this file. Check its warnings and confirm **Managed Runner** under the
   Project's **Building and testing** settings before sending work.
   Without a valid entry, configure the runner in Project settings.
4. Use an enabled Project run environment with network `open` via
   `project.runEnvironmentSet`. Turn on **Docker for agents**. Existing
   per-run setup commands must work on Ubuntu with the provisioned SDKs.
   The configured OCI image does not supply tools to the VM. Enrolled
   jobs without the required trust or network permission cannot start.
5. The first eligible job creates the VM and installs Git, Docker and
   Compose. Teams copies a checkout without host Git metadata, optionally
   adds its sanitized Git view, and runs commands in `/workspace`. Only one
   workflow job uses the VM at a time. Teams stops it after the job and
   clears the checkout, job home and previous containers before reuse.
   Idle and Reserved describe the Teams reservation, not VM health.

After an interrupted start, check `limactl list` with `LIMA_HOME` set to
the dedicated path. Teams leaves operator-configured VMs alone if already running.
Confirm no job is using it before stopping that instance. To change
resources or re-run provisioning, drain jobs and point the configuration
at a new empty home during a planned restart. This recreates all listed
VMs on demand. Retain the old disks until the replacements work. To switch to app management, drain jobs, remove the entry, restart
and create the runner in Project settings.

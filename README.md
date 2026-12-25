# TermLoop Teams

Self-hosted AI agents for GitHub pull requests. Give agents a playbook,
review their findings in the web dashboard, and decide which steps need
human approval.

## Install on Linux

Use a dedicated non-root account with Docker, Git and systemd.

```sh
git clone https://github.com/feritzcan2/termloop-teams.git
cd termloop-teams/deploy/teams
./install.sh
```

See the [deployment guide](deploy/teams/README.md) for access, upgrades,
backups and the lighter Compose installation. Choose the Linux host
installer for agents that need to build, test or modify code.

## Development

Use Node.js 22 or later, pnpm 10.14.0 and the pinned Rust toolchain.
Run these commands from the repository root.

```sh
pnpm install --frozen-lockfile
pnpm build
pnpm check
pnpm test
```

The installer configures the daemon with `TERMLOOP_PRODUCT=teams` and
separate state and runtime directories. Use the installer for deployment.
The server source retains compatibility with the original desktop protocol.

## Origin and license

Derived from [TermLoop at b676d922](https://github.com/feritzcan2/termloop/tree/b676d92233764b70b771a221e73d47a027137671).
Distributed under [GPL-3.0-or-later](LICENSE).

# TermLoop Teams

This repository is standalone. Work from the repository root and read each
affected package's local AGENTS.md. Keep changes scoped to the task.

- The daemon in apps/server serves clients/web and clients/cli. Core owns
  durable writes. Run OS operations through platform and Git through gitio.
- Keep per-run isolation. Never pass provider credentials to build containers.
- Edit schemas and generators, then run pnpm codegen. Do not edit generated
  contract sources by hand.
- Use pnpm 10.14.0. Install with pnpm install --frozen-lockfile. Build with
  pnpm build. Run focused tests, then pnpm check and pnpm test for changes
  across packages.
- Use deploy/teams for installation. Keep Teams state isolated from Desktop.
  Do not interrupt working agents during upgrades.

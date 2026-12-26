import type { ContainerRuntimeState } from "@termloop/contract/current";

/** Docker is not there at all, or does not answer. */
export type DockerDown = Exclude<ContainerRuntimeState, "available">;

/** Null while it runs, and on a server that does not say. */
export function dockerDown(runtime: ContainerRuntimeState | undefined): DockerDown | null {
  return runtime === "programMissing" || runtime === "engineNotAnswering" ? runtime : null;
}

export const downTitle = (down: DockerDown, program = "Docker") => `${program} is not ${down === "programMissing" ? "installed" : "running"}`;

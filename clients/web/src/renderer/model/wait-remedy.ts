/** What says more about a wait: how far the Project's environment is, or the
    page about Docker. */
export type WaitRemedy = "runEnvironment" | "docker";

/** Why something that needs a container waits for Docker itself. */
export const DOCKER_WAITS = {
  engineMemory: "The runner has no memory free for it now. It starts when there is enough.",
  engineRestarting: "The runner is restarting. The job starts when it is ready.",
} as const;

/** Null for any other reason. */
export function dockerWait(reason: string | null | undefined): string | null {
  return reason === "engineMemory" || reason === "engineRestarting" ? DOCKER_WAITS[reason] : null;
}

/** Null for a reason that ends by itself or is mended elsewhere. */
export function waitRemedy(reason: string | null | undefined): WaitRemedy | null {
  return reason === "runEnvironmentMissing" || reason === "runEnvironmentOff" || reason === "runCacheMissing" || reason === "containerRuntimeUnavailable" || reason === "runNetworkUnavailable" || reason === "runContainerFailed" ? "runEnvironment" : dockerWait(reason) || reason === "runDiskLimit" ? "docker" : null;
}

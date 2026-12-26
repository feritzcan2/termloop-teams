import { TermLoopControlError, type AccessDeviceScope, type ParamsFor, type ResultFor } from "@termloop/contract/current";
import type { ControlConnection } from "../../access/access-connection.js";
import { cleanLine } from "../../model/untrusted.js";
import type { ConnectionIdentity } from "../../state/decision.js";
import type { DockerPort, DockerResult } from "../../state/docker.js";

/** Kept apart from the dashboard's other lists so none widens another. Only
    a full-scope connection sends them, and the daemon refuses any other. */
export const DOCKER_ADMIN_METHODS = [
  "containerEngine.get", "containerEngine.setLimits",
] as const;

export type DockerMethod = (typeof DOCKER_ADMIN_METHODS)[number];

type Live = Readonly<{ connection: ControlConnection; identity: ConnectionIdentity | null }>;

export function dockerAllowed(method: string, connectionScope: AccessDeviceScope, identity: ConnectionIdentity | null): method is DockerMethod {
  return (DOCKER_ADMIN_METHODS as readonly string[]).includes(method) && connectionScope === "full" && identity?.scope === "full";
}

function failure(error: unknown, what: string): string {
  if (!(error instanceof TermLoopControlError)) return `${what} failed: nothing could be sent.`;
  if (error.code === "capabilityDenied") return "The server does not allow this device to do that.";
  if (error.code === "methodNotFound") return "This server runs an older version that does not report runner usage.";
  if (error.code === undefined || error.code === "serviceBusy") return "The server did not answer.";
  const detail = cleanLine(error.message, 600);
  return detail ? `${what} failed: ${detail}` : `${what} failed.`;
}

export function daemonDocker(current: () => Live | null): DockerPort {
  const call = async <M extends DockerMethod>(what: string, method: M, params: ParamsFor<M>): Promise<DockerResult<ResultFor<M>>> => {
    const live = current();
    if (!live) return { ok: false, message: "Not connected to the TermLoop server." };
    if (!dockerAllowed(method, live.connection.scope, live.identity)) return { ok: false, message: "Only an admin can see this." };
    try {
      return { ok: true, value: await live.connection.call(method, params) };
    } catch (error) {
      return { ok: false, message: failure(error, what) };
    }
  };
  return {
    get: (span) => call("Reading runner usage", "containerEngine.get", { span }),
    setLimits: async (limits) => {
      const result = await call("Saving the limits", "containerEngine.setLimits", { limits });
      return result.ok ? { ok: true, value: result.value.limits } : result;
    },
  };
}

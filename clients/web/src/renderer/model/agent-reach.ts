import type { PlaybookStepActionDto } from "@termloop/contract/current";
import { usesContainer } from "./team-model.js";

export type Reach = Readonly<{
  permission: "Read" | "Write";
  container: "off" | "enabled" | "unavailable" | "unknown";
  managed?: boolean;
  detail: string;
}>;

export type ReachPlace = Readonly<{ enabled: boolean; managed?: boolean; ownDocker: boolean }> | null;

const READS: Reach = { permission: "Read", container: "off", detail: "Reads code and CI results. Cannot run commands or submit changes." };
const WITH_GIT: Reach = { ...READS, detail: "Reads the code and may use GitHub. It runs none of the code." };

function isolated(permission: Reach["permission"], place: ReachPlace): Reach {
  const write = permission === "Write";
  if (place?.managed) return {
    permission, managed: true, container: place.enabled ? "enabled" : "unavailable",
    detail: place.enabled
      ? `Trusted changes run on the Project's Ubuntu VM with Docker access. ${write ? "Can submit changes." : "Cannot submit changes."}`
      : "Check the Project's Managed Runner settings before running commands.",
  };
  if (place && !place.enabled) return {
    permission, container: "unavailable",
    detail: write ? "Waits for a container before making changes." : "Reads only until a container is available. Cannot run tests or submit changes.",
  };
  const capability = write ? "edit code, build, test and submit changes" : "run commands, build and test";
  return {
    permission, container: place ? "enabled" : "unknown",
    detail: `Can ${capability} ${place ? "in an isolated container" : "when a container is available"}.${write ? "" : " Cannot submit changes."}${place?.ownDocker ? " It can start containers of its own there." : ""}`,
  };
}

export function answeringReach(agent: Parameters<typeof usesContainer>[0], place: ReachPlace): Reach {
  return usesContainer(agent) && agent?.permission !== "write" ? isolated("Read", place) : READS;
}

export const writingReach = (place: ReachPlace): Reach => isolated("Write", place);

export function actionReach(action: Pick<PlaybookStepActionDto, "kind" | "repository">, place: ReachPlace): Reach | null {
  return action.kind === "pullRequest" ? writingReach(place) : action.kind === "agent" && action.repository ? WITH_GIT : null;
}

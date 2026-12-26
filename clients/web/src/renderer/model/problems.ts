import type { TeamsProjectSnapshot } from "../state/teams-snapshot.js";
import { routeHref } from "../state/route.js";
import { projectChanges } from "./change-model.js";
import { serviceName } from "./flow-tools.js";
import { toolParts } from "./outside-tools.js";
import { cleanLine, cleanText } from "./untrusted.js";

export type Problem = {
  key: string;
  step: string;
  stepId: string;
  agentId: string | null;
  message: string;
  service: string | null;
  at: number;
  changes: Map<string, string>;
  runHref: string | null;
  trial: boolean;
};

/** Count current problems, not every attempt. A negative review is a verdict. */
export function projectProblems(project: TeamsProjectSnapshot): Problem[] {
  const groups = new Map<string, Problem>();
  const projectId = project.project.id;
  const steps = new Map(project.playbook?.milestones.map(step => [step.id, step]));
  const progress = new Map(project.runtime?.steps.map(step => [step.milestoneId, step.progress]));
  const changes = projectChanges(project).filter(change => !change.off);
  for (const change of changes) {
    for (const step of change.steps) {
      const row = progress.get(step.milestoneId)?.find(item => item.taskId === change.taskId);
      if (step.isCurrent && step.error) {
        const needs = row?.technicalError?.needs || (row?.waitingOn?.kind === "connector" ? row.waitingOn.reference : undefined);
        const service = needs ? serviceName(toolParts(needs).service || needs) : null;
        const key = JSON.stringify([step.milestoneId, service || step.error.message]);
        const at = row?.technicalError?.sinceEpochMs ?? step.decidedAtEpochMs ?? 0;
        const group = groups.get(key) ?? {
          key, stepId: step.milestoneId, step: step.title, agentId: steps.get(step.milestoneId)?.teamAgentId ?? null,
          message: step.error.message, service, at, changes: new Map<string, string>(), runHref: null, trial: false,
        };
        if (at > group.at) {
          group.at = at;
          group.message = step.error.message;
        }
        group.changes.set(change.taskId, change.title);
        groups.set(key, group);
      }
      const seen = new Set<string>();
      for (const run of [...step.actions].sort((a, b) => b.atEpochMs - a.atEpochMs)) {
        const key = JSON.stringify([change.taskId, step.milestoneId, run.answer, run.kind]);
        if (seen.has(key)) continue;
        seen.add(key);
        if (!run.error) continue;
        groups.set(key, { key, stepId: step.milestoneId, step: step.title + " · " + run.label, agentId: null,
          message: run.message || run.note || run.reason || "The action could not finish.", service: null,
          at: run.atEpochMs, changes: new Map([[change.taskId, change.title]]), runHref: null, trial: false });
      }
    }
  }
  const seen = new Set<string>();
  for (const trial of [...project.runtime?.stepTrials ?? []].sort((a,b) => b.startedAtEpochMs - a.startedAtEpochMs)) {
    const step = steps.get(trial.milestoneId);
    if (!step || seen.has(step.id)) continue;
    seen.add(step.id);
    if (trial.outcome !== "failed") continue;
    const at = trial.finishedAtEpochMs ?? trial.startedAtEpochMs;
    const row = progress.get(step.id)?.find(item => item.taskId === trial.taskId);
    if (row && row.decidedAtEpochMs > at && (row.verdict === "passed" || !row.technicalError)) continue;
    const runHref = trial.hasRun ? routeHref({ view: "run", run: { projectId, kind: "check", id: trial.id } }) : null;
    const same = [...groups.values()].filter(item => item.stepId === step.id && item.service);
    const change = changes.find(item => item.taskId === trial.taskId);
    if (!trial.hasRun && same.length === 1 && same[0]!.agentId === (step.teamAgentId ?? null)) {
      if (change) same[0]!.changes.set(change.taskId, change.title);
      continue;
    }
    const key = "trial:" + step.id;
    groups.set(key, { key, stepId: step.id, step: cleanLine(step.title, 180), agentId: step.teamAgentId ?? null,
      message: cleanText(trial.evidence, 600) || "The trial ended without a report.", service: null, at,
      changes: change ? new Map([[change.taskId, change.title]]) : new Map(), runHref, trial: true });
  }
  // Step helpers can report a missing dependency without starting a run.
  // Those reports survive a server restart in the saved step.
  for (const step of steps.values()) {
    for (const trial of step.trials ?? []) {
      if (trial.state !== "failed" || !trial.missing) continue;
      if (!trial.kind && [...groups.values()].some(item => item.stepId === step.id)) continue;
      const key = JSON.stringify(["missing", step.id, trial.answer, trial.kind]);
      groups.set(key, { key, stepId: step.id, step: cleanLine(step.title, 180), agentId: trial.kind ? null : step.teamAgentId ?? null,
        message: cleanText(trial.missing, 600), service: null, at: 0, changes: new Map(), runHref: null, trial: true });
    }
  }
  return [...groups.values()].sort((a,b) => b.at - a.at);
}

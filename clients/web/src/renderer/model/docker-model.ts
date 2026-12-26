import type { ContainerEngineGetResult, ContainerRunDto, ContainerSizingDto, ContainerSizingReasonDto } from "@termloop/contract/current";
import type { HealthSpan } from "../state/health.js";
import type { TeamsSnapshot } from "../state/teams-snapshot.js";
import type { StatusTone } from "../ui/icons.js";
import { formatAgo, formatDuration, formatElapsed } from "./duration.js";
import { formatMemory, runHref, timeChart, type ChartedValue, type HealthChart } from "./health-model.js";
import { outcomeOf } from "./run-model.js";
import { cleanLine } from "./untrusted.js";
import { capitalized } from "./workflow-facts.js";
const runs = (count: number) => `${count} ${count === 1 ? "run" : "runs"}`;
const listed = (parts: readonly string[]) => parts.length < 2 ? parts[0] ?? "" : `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}`;
function projectName(projectId: string, snapshot: TeamsSnapshot): string {
  return cleanLine(snapshot.projects.find(({ project }) => project.id === projectId)?.project.name, 100) || "A removed Project";
}

export type MemoryUse = Readonly<{ value: string; words: string; chart: HealthChart | null; /** What the engine has, for the key of the chart. */ limit: string | null }>;

/** Historical memory samples and the limit in effect when they were recorded. */
export function memoryUse(engine: ContainerEngineGetResult, span: HealthSpan): MemoryUse {
  const { points, nowEpochMs: now } = engine;
  const known = points.flatMap(({ atEpochMs: at, memoryUsedMb: value }, index): ChartedValue[] => {
    // Nothing ran since a zero, so the line starts from there again.
    const rest = index > 0 && value > 0 && points[index - 1]!.memoryUsedMb === 0 && at - points[index - 1]!.atEpochMs > 60_000;
    return [...rest ? [{ at: at - 60_000, value: 0 }] : [], { at, value }];
  });
  const limit = engine.capacity.sizing?.engineMemoryMb ?? points.reduce<number | undefined>((found, point) => point.engineMemoryMb ?? found, undefined);
  const last = points.at(-1);
  const highest = points.reduce<typeof last>((best, point) => !best || point.memoryUsedMb > best.memoryUsedMb ? point : best, undefined);
  const of = limit === undefined ? "" : ` of ${formatMemory(limit)}`;
  return {
    value: last?.memoryUsedMb ? `${formatMemory(last.memoryUsedMb)}${of}` : "No memory use recorded",
    words: highest?.memoryUsedMb ? `Highest ${formatMemory(highest.memoryUsedMb)}${of}, ${formatAgo(highest.atEpochMs, now)}` : span === "day" ? "No samples in the last 24 hours" : "No samples in the last 7 days",
    chart: highest?.memoryUsedMb ? timeChart({ known, unit: "memory", span, now, first: points[0]?.atEpochMs, restarts: [], limit }) : null,
    limit: limit === undefined ? null : formatMemory(limit),
  };
}

const COUNTED: Partial<Record<ContainerSizingReasonDto["code"], readonly [string, string]>> = { packages: ["package", "packages"], crates: ["crate", "crates"], modules: ["module", "modules"] };

/** Where the number for the heaviest command comes from. */
export function sizingBasis({ basis, reasons }: ContainerSizingDto): string {
  if (basis === "measured") {
    const peak = reasons.find(({ code }) => code === "measuredPeak");
    return peak?.mb === undefined ? "Measured" : `Measured: up to ${formatMemory(peak.mb)}${peak.count ? ` in ${runs(peak.count)}` : ""}`;
  }
  if (basis === "runLimit") return "Not measured yet: its whole limit";
  const languages = reasons.flatMap(({ code, name }) => code === "language" && name ? [cleanLine(name, 64)] : []);
  const counts = reasons.flatMap(({ code, count }) => COUNTED[code] && count ? [`${count} ${COUNTED[code][count === 1 ? 0 : 1]}`] : []);
  const source = reasons.find(({ code, mb }) => code === "sourceSize" && mb)?.mb;
  const from = [...languages, ...counts, ...source === undefined ? [] : [`${formatMemory(source)} of source`]];
  return `Estimated${from.length ? ` from ${listed(from)}` : " from the repository"}`;
}

export type DockerProjectRow = Readonly<{ projectId: string; name: string; needs: string; basis: string; /** Every job's limit is below that. */ low: boolean }>;

/** Those that need the most first. */
export function dockerProjects({ projects, capacity }: ContainerEngineGetResult, snapshot: TeamsSnapshot): readonly DockerProjectRow[] {
  const low = new Set(capacity.reasons.flatMap(({ code, projectIds }) => code === "limitTooLow" ? projectIds : []));
  return [...projects].sort((left, right) => right.sizing.perRunMb - left.sizing.perRunMb).map(({ projectId, sizing }) => ({
    projectId, name: projectName(projectId, snapshot), needs: formatMemory(sizing.perRunMb), basis: sizingBasis(sizing), low: low.has(projectId),
  }));
}

export type DockerRunRow = Readonly<{
  key: string; title: string; href: string | null; /** "Payments API, commands waited 14m for memory, took 4m" */ about: string; tone: StatusTone; result: string; at: number; ago: string;
  /** Empty while it is not known. */ memory: string; /** It was stopped for its memory. */ killed: boolean;
}>;

const WARM_UPS: Readonly<Record<string, string>> = { succeeded: "Done", commandFailed: "A command failed", runDiskLimit: "Too much disk", configurationChanged: "Not used" };
const SET_UPS: Readonly<Record<string, string>> = { succeeded: "Done", failed: "Did not finish", cancelled: "Cancelled", interrupted: "Interrupted", running: "Running" };

function resultOf({ kind, outcome, finishedAtEpochMs }: ContainerRunDto): Readonly<{ label: string; tone: StatusTone }> {
  if (finishedAtEpochMs === undefined) return { label: "Running", tone: "evaluating" };
  if (outcome === undefined) return { label: "Not known", tone: "notRecorded" };
  if (kind === "run") return outcomeOf(outcome);
  return { label: (kind === "cacheWarmUp" ? WARM_UPS : SET_UPS)[outcome] ?? "Did not finish", tone: outcome === "succeeded" ? "passed" : outcome === "cancelled" || outcome === "interrupted" || outcome === "configurationChanged" ? "notRecorded" : "blocked" };
}

const KINDS: Readonly<Record<string, string>> = { cacheWarmUp: "Filling the dependency cache", setUp: "Preparing the Project", branchBuild: "Building the branch for later runs" };

/** Whole minutes from the first on. */
const shortly = (ms: number) => (ms < 60_000 ? formatDuration : formatElapsed)(0, ms);

export function dockerRuns({ runs: rows, nowEpochMs: now }: ContainerEngineGetResult, snapshot: TeamsSnapshot): readonly DockerRunRow[] {
  return rows.map((run) => {
    const { memoryPeakMb: peak, memoryLimitMb: limit, waitedMs, waitingSinceEpochMs: waits } = run;
    const reason = run.waitReason === "engineMemory" ? " for memory" : "";
    const { label, tone } = resultOf(run);
    return {
      key: `${run.kind}:${run.id}`, title: KINDS[run.kind] ?? (cleanLine(run.title, 200) || "A run"), href: run.kind === "run" ? runHref(run.projectId, run.run) : null,
      about: [
        projectName(run.projectId, snapshot),
        ...waits !== undefined ? [`a command has waited ${shortly(Math.max(0, now - waits))} for memory`] : waitedMs !== undefined && waitedMs >= 1_000 ? [`commands waited ${shortly(waitedMs)}${reason}`] : [],
        ...run.finishedAtEpochMs === undefined ? [] : [`took ${shortly(run.finishedAtEpochMs - run.startedAtEpochMs)}`],
      ].join(", "),
      tone, result: label, at: run.startedAtEpochMs, ago: formatAgo(run.startedAtEpochMs, now),
      memory: peak === undefined ? "" : `${formatMemory(peak)}${limit === undefined ? "" : ` of ${formatMemory(limit)}`}`, killed: run.killedForMemory === true,
    };
  });
}

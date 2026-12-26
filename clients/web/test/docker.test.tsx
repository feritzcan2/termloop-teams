// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ProjectionStore } from "../src/renderer/state/projection-store.js";
import { DOCKER_ADMIN_METHODS } from "../src/renderer/transport/daemon/docker.js";
import type { ContainerRunDto } from "@termloop/contract/current";
import { dockerRuns, memoryUse, sizingBasis } from "../src/renderer/model/docker-model.js";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { formatMemory } from "../src/renderer/model/health-model.js";
import { demoSnapshot } from "../src/renderer/transport/fixture/fixture-data.js";
import { fixtureDocker, fixtureEngine, fixtureSizing, type FixtureDocker } from "../src/renderer/transport/fixture/fixture-docker.js";
import { createFixtureTransport } from "../src/renderer/transport/fixture/fixture-transport.js";
import type { TeamsTransport } from "../src/renderer/transport/teams-transport.js";
import { App } from "../src/renderer/ui/App.js";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOW = Date.UTC(2026, 11, 23, 12, 0);
const MINUTE = 60_000;
const GB = 1_024;
const SNAPSHOT = demoSnapshot(NOW);
describe("the numbers below it", () => {
  it("counts memory in units of 1024", () => {
    expect([0, 640, GB, 7_936, 16 * GB].map(formatMemory)).toEqual(["0 GB", "640 MB", "1 GB", "7.8 GB", "16 GB"]);
  });

  it("says where the need of a Project comes from", () => {
    expect(sizingBasis(fixtureSizing())).toBe("Estimated from Rust, TypeScript, 41 crates, 12 packages and 38 MB of source");
    expect(sizingBasis(fixtureSizing({ basis: "measured", reasons: [{ code: "measuredPeak", mb: 2 * GB, count: 1 }] }))).toBe("Measured: up to 2 GB in 1 run");
    expect(sizingBasis(fixtureSizing({ basis: "runLimit", reasons: [] }))).toBe("Not measured yet: its whole limit");
  });

  it("draws nothing where nothing ran", () => {
    const engine = fixtureEngine("tooSmall", "day", NOW);
    const at = (minutes: number, memoryUsedMb: number) => ({ atEpochMs: NOW - minutes * MINUTE, memoryUsedMb, runCount: memoryUsedMb ? 1 : 0 });
    const use = memoryUse({ ...engine, points: [at(600, 2 * GB), at(595, 0), at(60, 4 * GB), at(0, 0)] }, "day");
    expect(use).toMatchObject({ value: "No memory use recorded", words: "Highest 4 GB of 7.8 GB, 1h ago", limit: "7.8 GB" });
    expect(use.chart!.limit).not.toBeNull();
    expect(memoryUse({ ...engine, points: [] }, "week")).toMatchObject({ words: "No samples in the last 7 days", chart: null });
  });

  it("says of a run what is known and nothing else", () => {
    const run = (change: Partial<ContainerRunDto>) => dockerRuns({ ...fixtureEngine("ok", "day", NOW), runs: [{ id: "x", kind: "run", projectId: "proj-payments", startedAtEpochMs: NOW - 10 * MINUTE, commandCount: 0, ...change }] }, SNAPSHOT)[0]!;
    expect(run({})).toMatchObject({ title: "A run", href: null, about: "Payments API", memory: "", killed: false, result: "Running" });
    expect(run({ title: "<b>x</b>\u202e", run: { kind: "check", id: "run-01" }, finishedAtEpochMs: NOW - 5 * MINUTE, outcome: "passed", memoryPeakMb: GB, memoryLimitMb: 2 * GB, waitedMs: 14 * MINUTE + 9_000, waitReason: "engineMemory", killedForMemory: true }))
      .toMatchObject({ title: "<b>x</b>", href: "#/runs/proj-payments/check/run-01", about: "Payments API, commands waited 14m for memory, took 5m", memory: "1 GB of 2 GB", killed: true, tone: "passed" });
    expect(run({ waitingSinceEpochMs: NOW - 2 * MINUTE, waitedMs: 5 * MINUTE, waitReason: "engineMemory" })).toMatchObject({ about: "Payments API, a command has waited 2m for memory", result: "Running" });
    expect(run({ finishedAtEpochMs: NOW }).result).toBe("Not known");
    expect(run({ kind: "cacheWarmUp", outcome: "later", finishedAtEpochMs: NOW })).toMatchObject({ title: "Filling the dependency cache", result: "Did not finish" });
  });

});

describe("in the dashboard", () => {
  let root: Root;
  let container: HTMLElement;
  const settle = (ms = 1_000) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
  const open = async (transport: TeamsTransport, hash = "#/docker") => {
    window.history.replaceState(null, "", hash);
    const store = new ProjectionStore(transport);
    container = document.body.appendChild(document.createElement("div"));
    root = createRoot(container);
    act(() => { store.start(); root.render(createElement(App, { source: store })); });
    await settle();
  };
  const admin = (docker: FixtureDocker): TeamsTransport => {
    // Its passwords have a mark of their own.
    const { registries: _registries, ...transport } = createFixtureTransport({ scenario: "admin", docker });
    return transport;
  };
  const viewer = (port = fixtureDocker("tooSmall", () => NOW)) => ({ ...createFixtureTransport({ scenario: "viewer" }), docker: port });
  const main = () => container.querySelector("main")!;
  const row = () => [...container.querySelectorAll<HTMLElement>(".nav-shared .nav-item")].at(-1)!;

  beforeEach(() => {
    vi.useFakeTimers({ now: NOW });
    window.matchMedia ??= (() => ({ matches: false, addEventListener() {}, removeEventListener() {} })) as never;
  });
  afterEach(() => { act(() => root.unmount()); container.remove(); vi.useRealTimers(); });

  it("asks and tells a viewer nothing", async () => {
    const port = fixtureDocker("tooSmall", () => NOW);
    const asked = [vi.spyOn(port, "get"), vi.spyOn(port, "setLimits")];
    await open(viewer(port));
    expect(row().textContent).toBe("Server");
    expect(container.querySelector('[href="#/docker"]')).toBeNull();
    expect(main().textContent).toContain("Only an admin can see this");
    expect(main().querySelector(".docker-chat")).toBeNull();
    for (const one of asked) expect(one).not.toHaveBeenCalled();
  });

  it("shows runner history, the chart, the Projects and ten runs at first", async () => {
    await open(admin("tooSmall"));
    expect(main().textContent).toContain("Runners");
    expect(main().textContent).not.toContain("Docker");
    expect(main().querySelector(".health-limit")).not.toBeNull();
    expect([...main().querySelectorAll(".need-row h4")].map((name) => name.textContent)).toEqual(["Payments API", "Checkout API", "Mobile App"]);
    expect(main().querySelectorAll(".used-row")).toHaveLength(10);
    act(() => [...main().querySelectorAll("button")].find(({ textContent }) => textContent === "Show 6 more")!.click());
    expect(main().querySelectorAll(".used-row")).toHaveLength(16);
  });

  it("shows and changes the one setting for every Project's jobs", async () => {
    const source = admin("tight");
    const setLimits = vi.spyOn(source.docker!, "setLimits");
    await open(source);
    const limits = () => main().querySelector<HTMLElement>("section[aria-labelledby=docker-limits]")!;
    const input = (name: string) => limits().querySelector<HTMLInputElement>(`input[name=${name}]`)!;
    const type = (name: string, value: string) => act(() => { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input(name), value); input(name).dispatchEvent(new Event("input", { bubbles: true })); });
    const save = async () => { act(() => limits().querySelector("form")!.requestSubmit()); await settle(0); };
    expect(limits().querySelector("dl")!.textContent).toBe("Memory per job5.8 GBCPUs per job4Disk per job40 GBTime per command30mTime per job1hJobs at once4");
    act(() => limits().querySelector("button")!.click());
    expect(document.activeElement).toBe(input("memoryMb"));
    type("memoryMb", "7");
    await save();
    expect(limits().querySelector("[role=alert]")!.textContent).toBe("Memory per job: from 256 MB to 6 GB.");
    expect([input("memoryMb").getAttribute("aria-invalid"), setLimits.mock.calls.length]).toEqual(["true", 0]);
    type("memoryMb", "5.75");
    type("jobsAtOnce", "2");
    await save();
    // The memory reads the same, so not a megabyte of it moved.
    expect(setLimits).toHaveBeenCalledExactlyOnceWith({ memoryMb: 5_888, cpus: 4, diskMb: 40_960, commandTimeoutSeconds: 1_800, totalSeconds: 3_600, jobsAtOnce: 2 });
    expect(limits().querySelector("dl")!.textContent).toContain("Jobs at once2");
    expect(document.activeElement!.textContent).toBe("Change");
    expect(main().querySelectorAll(".need-row a, .docker-finding a[href*=settings]")).toHaveLength(0);
  });

  it("keeps the form and says why when the server refuses", async () => {
    const source = admin("ok");
    vi.spyOn(source.docker!, "setLimits").mockResolvedValue({ ok: false, message: "Saving the limits failed: too much" });
    await open(source);
    const limits = main().querySelector<HTMLElement>("section[aria-labelledby=docker-limits]")!;
    act(() => limits.querySelector("button")!.click());
    act(() => limits.querySelector("form")!.requestSubmit());
    await settle(0);
    expect(limits.querySelector("[role=alert]")!.textContent).toBe("Saving the limits failed: too much");
    act(() => { limits.querySelector("input")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })); });
    expect(limits.querySelector("form")).toBeNull();
    expect(window.location.hash).toBe("#/docker");
  });

  it("shows no limits for a server that says none", async () => {
    const source = admin("ok");
    const get = source.docker!.get;
    vi.spyOn(source.docker!, "get").mockImplementation(async (span) => { const answer = await get(span); if (!answer.ok) return answer; const { limits: _limits, ...value } = answer.value; return { ok: true, value }; });
    await open(source);
    expect(main().querySelector("#docker-limits")).toBeNull();
  });
});

it("restricts the runner dashboard to reporting and shared limits", () => {
  expect(DOCKER_ADMIN_METHODS).toEqual(["containerEngine.get", "containerEngine.setLimits"]);
});

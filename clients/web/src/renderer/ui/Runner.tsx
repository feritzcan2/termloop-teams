import { useState } from "react";
import { RegistryPasswordForm } from "./RegistryPassword.js";
import type { RunnerControlDto, RunnerPackageCheckDto } from "@termloop/contract/current";
import type { RunEnvironmentStatus } from "../state/run-environment.js";
import type { RunEnvironmentAccess } from "./EnvironmentState.js";
import { AgentDockerSetting } from "./AgentDocker.js";
import { StatusIcon } from "./icons.js";

const STATES = new Map([
  ["absent", "Not configured"], ["preparing", "Preparing"], ["ready", "Ready"],
  ["running", "Running"], ["stopped", "Idle · Starts automatically"], ["failed", "Failed"],
]);

const resources = [
  ["cpus", "CPUs", 1, 64], ["memoryGib", "Memory (GiB)", 2, 256], ["diskGib", "Disk (GiB)", 16, 1024],
] as const;

function entry(line: string) {
  const match = /^(\d{13}) (.*)$/.exec(line);
  return match ? new Date(Number(match[1])).toLocaleTimeString() + "  " + match[2] : line;
}

type Props = {
  projectId: string; access: RunEnvironmentAccess; status: RunEnvironmentStatus;
  control: RunnerControlDto; onChanged: () => Promise<void>;
};

export function Runner({ projectId, access, status, control, onChanged }: Props) {
  const vm = status.managedRunner;
  const { state, logs, generation } = control;
  const [editing, edit] = useState(false);
  const [sending, send] = useState(false);
  const [error, fail] = useState("");
  const [trust, agree] = useState(false);
  const [auto, detect] = useState(control.autoSetup);
  const [install, allowInstall] = useState(false);
  const [values, change] = useState({ cpus: String(vm?.cpus ?? 4), memoryGib: String(vm?.memoryGib ?? 8), diskGib: String(vm?.diskGib ?? 64) });
  const blocked = sending || state === "preparing" || state === "running" || !!vm?.reserved || !access.connected;
  const prepare = access.admin && access.port?.prepareRunner;
  const action = vm ? "Rebuild" : "Create Runner";
  const submit = async () => {
    if (!prepare || blocked || !trust) return;
    send(true);
    fail("");
    try {
      const result = await prepare({
        projectId, generation, autoSetup: auto, installLima: install, trustProject: trust,
        cpus: Number(values.cpus), memoryGib: Number(values.memoryGib), diskGib: Number(values.diskGib),
      });
      if (!result.ok) { fail(result.message); return; }
      agree(false);
      edit(false);
      await onChanged();
    } finally { send(false); }
  };
  return <section className="setting-group runner-panel">
    <h3>Runner</h3>
    <div className="setting">
      <div className="setting-words">
        <p role="status" className="setting-status">
          <StatusIcon tone={state === "failed" ? "error" : state === "preparing" || state === "running" ? "evaluating" : state === "ready" ? "passed" : "off"} />
          {STATES.get(state) ?? "Unknown"}
        </p>
        <p>{vm ? `Ubuntu 24.04 · ${vm.cpus} CPUs · ${vm.memoryGib} GiB RAM · ${vm.diskGib} GiB disk` : "Give this Project a dedicated Ubuntu VM for builds and tests."}</p>
        {vm ? <p className="setting-note">{control.activeJobs ?? 0} active · One VM runs up to two jobs in separate workspaces. Docker access is queued. Agents can install tools as root. Tools and package caches persist.</p> : null}
        {state === "failed" ? <p role="alert" className="setting-problem">{logs.length ? entry(logs[logs.length - 1]!) : "Setup failed. Ask an admin to check the logs."}</p> : null}
        {vm && (!status.configuration.enabled || status.configuration.network !== "open" || !status.agentDocker?.on) ? <p className="setting-problem">Commands require an enabled environment, open network access and Docker for agents.</p> : null}
      </div>
      {prepare && !editing ? <button className="button primary" disabled={blocked} onClick={() => edit(true)}>{action}</button> : null}
      {editing && prepare ? <form className="setting-more runner-form" onSubmit={(event) => { event.preventDefault(); void submit(); }}>
        <div className="runner-resources">{resources.map(([key, label, min, max]) =>
          <label key={key}>{label}<input required type="number" className="setup-select" min={min} max={max} value={values[key]} onChange={(event) => change({ ...values, [key]: event.target.value })} /></label>
        )}</div>
        <label><input type="checkbox" checked={auto} onChange={(e) => detect(e.target.checked)} /> Auto Setup</label>
        <p className="setting-note">Scan the first tracked branch for supported SDKs. Git, Docker and Compose are always installed in the VM.</p>
        <label><input type="checkbox" checked={install} onChange={(e) => allowInstall(e.target.checked)} /> Allow Teams to install Lima with Homebrew on the server if missing.</label>
        {vm ? <p className="setting-problem">Rebuild creates a fresh VM with empty caches. The old disk stays on the server after the switch.</p> : null}
        <label><input type="checkbox" required checked={trust} onChange={(e) => agree(e.target.checked)} /> I trust this Project. Enable commands, Docker and open network access. Agents with Run Commands can run as root in this VM. Changes persist across jobs. Build scripts can reach the private network.</label>
        {error ? <p role="alert" className="access-error">{error}</p> : null}
        <div className="access-actions">
          <button type="submit" className="button primary" disabled={blocked || !trust}>{sending ? "Starting…" : action}</button>
          <button type="button" className="button" disabled={sending} onClick={() => { edit(false); agree(false); fail(""); }}>Cancel</button>
        </div>
      </form> : null}
      {access.admin && logs.length ? <details className="setting-more setting-details"><summary>Logs</summary><pre>{logs.map(entry).join("\n")}</pre></details> : null}
    </div>
    {vm && access.admin && access.port?.checkPackages ? <PackageAccess projectId={projectId} access={access} disabled={blocked} refresh={onChanged} /> : null}
    {vm && status.agentDocker ? <AgentDockerSetting managed docker={status.agentDocker} preparing={false} projectId={projectId} access={access} onChanged={onChanged} /> : null}
  </section>;
}

const PACKAGE_STATES = { accepted: "Access verified", rejected: "Access denied", missing: "Password missing", unreachable: "Unreachable", unchecked: "Not verified" };

function PackageAccess({ projectId, access, disabled, refresh }: { projectId: string; access: RunEnvironmentAccess; disabled: boolean; refresh: () => Promise<void> }) {
  const [results, show] = useState<readonly RunnerPackageCheckDto[] | null>(null);
  const [checking, busy] = useState(false);
  const [error, fail] = useState("");
  const [editing, edit] = useState("");
  const check = async () => {
    if (!access.port?.checkPackages || checking || disabled) return;
    busy(true);
    fail("");
    edit("");
    show(null);
    try {
      const result = await access.port.checkPackages(projectId);
      if (result.ok) show(result.value.checks);
      else fail(result.message);
      await refresh();
    } finally { busy(false); }
  };
  return <div className="setting">
    <div className="setting-words">
      <p>Private packages</p>
      <p className="setting-note">Check package access from the VM using the first tracked branch. Passwords stay on the Teams server.</p>
      {error ? <p role="alert" className="setting-problem">{error}</p> : null}
      {results?.length === 0 ? <p role="status">No private feeds detected.</p> : null}
      {results?.map(({ host, state }) => <div key={host}>
        <p role="status">{host} · {PACKAGE_STATES[state]}</p>
        {access.registries && (state === "missing" || state === "rejected") ? editing === host
          ? <RegistryPasswordForm port={access.registries} connected={access.connected} host={host} kind={undefined} stored={state === "rejected"} rejected={state === "rejected"} onStored={() => { edit(""); void check(); }} onCancel={() => edit("")} />
          : <button className="link-button" onClick={() => edit(host)}>{state === "missing" ? "Add password" : "Replace password"}</button> : null}
      </div>)}
    </div>
    <button className="button" type="button" disabled={disabled || checking} onClick={() => void check()}>{checking ? "Checking…" : "Check access"}</button>
  </div>;
}

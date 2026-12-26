import { useState, type ReactNode } from "react";
import type { ActionGroup } from "../model/action-groups.js";
import type { StepGroup } from "../model/step-groups.js";
import type { StepTrial } from "../model/step-trials.js";
import { routeHref } from "../state/route.js";

type InspectorData = {
  editing: boolean;
  projectId: string;
  actions: readonly ActionGroup[];
  groups: readonly StepGroup[];
  trials: readonly StepTrial[];
};

export function WorkflowInspector({ data, settings, children }: { data: InspectorData; settings: ReactNode; children: ReactNode }) {
  const [choice, setChoice] = useState<{ editing: boolean; name: string } | null>(null);
  const tab = choice?.editing === data.editing ? choice.name : data.editing ? "Settings" : "Runs";
  return <>
    <div className="segmented inspector-tabs" role="group" aria-label="Step details">
      {["Settings", "Runs", "Logs"].map(name => <button key={name} type="button" aria-pressed={tab === name} onClick={() => setChoice({ editing: data.editing, name })}>{name}</button>)}
    </div>
    <div hidden={tab !== "Settings"} className="inspector-section">{settings}</div>
    <div hidden={tab !== "Runs"} className="inspector-section">{children}</div>
    {tab === "Logs" ? <Logs {...data} /> : null}
  </>;
}

function Logs({ trials, actions, groups, projectId }: InspectorData) {
  const changes = groups.flatMap(group => group.changes);
  return <section className="inspector-section">
    {trials.map(trial => <div key={trial.id}>
      <strong>{trial.change} · {trial.label}</strong>
      {trial.said ? <p>{trial.said}</p> : null}
      {trial.runHref ? <a href={trial.runHref}>Trial log</a> : null}
    </div>)}
    {actions.flatMap(group => group.actions).map(({ change, run, runHref }, i) => <div key={i}>
      <strong>{change} · {run.label}</strong>
      {runHref ? <p><a href={runHref}>Action log</a></p> : null}
    </div>)}
    {changes.map(change => <div key={change.taskId}>
      <a href={routeHref({ view: "runs", filter: { projectId, taskId: change.taskId } })}>{change.name} · All runs</a>
      {change.reason ? <p>{change.reason}</p> : null}
    </div>)}
    {!changes.length && !actions.length && !trials.length ? <p className="quiet">No activity recorded for this step.</p> : null}
    <a href={routeHref({ view: "runs", filter: { projectId } })}>All project runs</a>
  </section>;
}

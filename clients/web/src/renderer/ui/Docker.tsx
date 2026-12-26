import { useCallback, useState } from "react";
import type { ContainerEngineGetResult } from "@termloop/contract/current";
import { dockerProjects, dockerRuns, memoryUse, type DockerProjectRow, type DockerRunRow } from "../model/docker-model.js";
import { formatTimestamp } from "../model/duration.js";
import type { DockerPort } from "../state/docker.js";
import type { HealthSpan } from "../state/health.js";
import type { TeamsSnapshot } from "../state/teams-snapshot.js";
import { DockerLimits } from "./DockerLimits.js";
import { SpanChoice } from "./Health.js";
import { MeasureChart } from "./HealthChart.js";
import { StatusIcon } from "./icons.js";
import { PageHead, StatePanel } from "./parts.js";
import { usePolled } from "./Requests.js";

export type DockerAccess = Readonly<{ port: DockerPort | null; admin: boolean; connected: boolean; }>;

/** As many of the last runs as are listed at first. */
const RUNS_SHOWN = 10;

type Read = Readonly<{ span: HealthSpan; engine: ContainerEngineGetResult }>;
/** Something goes on that is worth reading again soon. */
const goesOn = ({ engine }: Read) => engine.runs.some((run) => run.finishedAtEpochMs === undefined);

export function DockerView(props: { access: DockerAccess; snapshot: TeamsSnapshot }) {
  const { port, admin, connected } = props.access;
  const [span, setSpan] = useState<HealthSpan>("day");
  const read = useCallback(() => port!.get(span).then((answer) => answer.ok ? { ok: true as const, value: { span, engine: answer.value } } : answer), [port, span]);
  const { state, again } = usePolled(port && admin && connected ? read : null, goesOn, props.snapshot.observedAtEpochMs);
  const none = !port ? <StatePanel title="Not available here"><p>This source does not report runner usage.</p></StatePanel>
    : !admin ? <StatePanel title="Only an admin can see this"><p>This device can only view. Ask the server's owner for an admin pairing code.</p></StatePanel> : null;
  return <>
    <PageHead crumbs={[{ label: "Runners" }]}>{!none && state.kind === "ready" ? <SpanChoice span={span} onSpan={setSpan} /> : null}</PageHead>
    <h2 className="visually-hidden">Runners</h2>
    {none ? <div className="page-body">{none}</div> : <div className="docker">
      <div className="docker-facts">
        {state.kind === "failed" ? <p className="access-error health-note" role="alert">{state.message}</p>
          : state.kind === "loading" ? <p className="quiet health-note" role="status">Reading runner usage…</p>
            : <DockerFacts read={state.value} port={port!} connected={connected} snapshot={props.snapshot} onChanged={again} />}
      </div>
    </div>}
  </>;
}

function DockerFacts(props: { read: Read; port: DockerPort; connected: boolean; snapshot: TeamsSnapshot; onChanged: () => Promise<void> }) {
  const { read: { span, engine }, snapshot } = props;
  const [all, setAll] = useState(false);
  const [limiting, setLimiting] = useState(false);
  const memory = memoryUse(engine, span);
  const projects = dockerProjects(engine, snapshot);
  const runs = dockerRuns(engine, snapshot);
  return <>
    <section aria-labelledby="docker-memory">
      <header className="group-head"><h3 id="docker-memory">Recorded memory</h3>{memory.chart && memory.limit ? <span className="health-key docker-key"><span aria-hidden="true" />Recorded limit, {memory.limit}</span> : null}</header>
      <div className="measure-row">
        <div><p className="measure-value">{memory.value}</p><p className="measure-words">{memory.words}</p></div>
        {memory.chart ? <MeasureChart row={{ name: "Recorded memory", unit: "memory", leaking: false }} chart={memory.chart} /> : null}
      </div>
    </section>
    {engine.limits ? <DockerLimits limits={engine.limits} port={props.port} connected={props.connected} editing={limiting} onEditing={setLimiting} onChanged={props.onChanged} /> : null}
    {projects.length ? <section aria-labelledby="docker-projects">
      <header className="group-head"><h3 id="docker-projects">What the heaviest command needs</h3></header>
      <ul className="rows">{projects.map((row) => <ProjectNeeds key={row.projectId} row={row} />)}</ul>
    </section> : null}
    {runs.length ? <section aria-labelledby="docker-runs">
      <header className="group-head"><h3 id="docker-runs">Last runs</h3></header>
      <ul className="rows">{(all ? runs : runs.slice(0, RUNS_SHOWN)).map((row) => <UsedRow key={row.key} row={row} />)}</ul>
      {all || runs.length <= RUNS_SHOWN ? null : <p className="runs-more"><button type="button" className="button" onClick={() => setAll(true)}>Show {runs.length - RUNS_SHOWN} more</button></p>}
    </section> : null}
  </>;
}

function ProjectNeeds({ row }: { row: DockerProjectRow }) {
  return <li className="need-row">
    <h4>{row.name}</h4>
    <p className={`need-size${row.low ? " low" : ""}`}>{row.needs}</p>
    <p className="need-basis">{row.basis}</p>
  </li>;
}

function UsedRow({ row }: { row: DockerRunRow }) {
  return <li><div className="row used-row">
    <StatusIcon tone={row.tone} />
    <p className="used-title">{row.href ? <a className="stretched" href={row.href}>{row.title}</a> : row.title}</p>
    <p className="used-about">{row.about}</p>
    <p className={`used-memory${row.killed ? " low" : ""}`}>{row.memory}{row.killed ? <span className="used-killed">{row.memory ? ", ran out" : "Ran out of memory"}</span> : null}</p>
    <p className="used-result">{row.result}</p>
    <time className="used-when" dateTime={new Date(row.at).toISOString()} title={formatTimestamp(row.at)}>{row.ago}</time>
  </div></li>;
}

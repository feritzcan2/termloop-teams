import { useEffect, useMemo, useState } from "react";
import type { OutsideToolServiceDto, TeamAgentDto } from "@termloop/contract/current";
import { formatTimestamp } from "../model/duration.js";
import { plainName } from "../model/outside-tools.js";
import { projectProblems } from "../model/problems.js";
import { cleanLine } from "../model/untrusted.js";
import { routeHref } from "../state/route.js";
import type { TeamsProjectSnapshot } from "../state/teams-snapshot.js";
import type { TeamAccess } from "./TeamAgent.js";
import { StatusIcon } from "./icons.js";
import { PageHead, StatePanel } from "./parts.js";

export function connectionAdvice(name: string, services: readonly OutsideToolServiceDto[]): string | null {
  const match = services.find(item => plainName(item.name) === plainName(name));
  switch (match?.status) {
    case "needsSignIn": return `Sign in to ${name} with the server’s Claude account. Then select Check again and retry the step.`;
    case "pending": return `${name} is still connecting. Check again in a moment.`;
    case "failed": return `Claude could not connect to ${name}. Check the connection in Outside tools.`;
    case "connected": return match.tools.length ? `${name} is connected. Check the agent’s tool permissions and retry the step.` : `${name} is connected but has no usable tools. Check the account permissions.`;
    default: return null;
  }
}

export function ProblemsView({ project, team, agents }: { project: TeamsProjectSnapshot; team: TeamAccess; agents: readonly TeamAgentDto[] }) {
  const projectId = project.project.id;
  const problems = useMemo(() => projectProblems(project), [project]);
  const { port, admin, connected } = team;
  const canCheck = admin && connected && problems.some(problem => problem.service);
  const [services, setServices] = useState<readonly OutsideToolServiceDto[]>([]);
  const [refresh, setRefresh] = useState(0);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!canCheck || !port) return;
    let active = true;
    setChecking(true);
    setError("");
    void port.outsideTools(refresh > 0).then(result => {
      if (!active) return;
      setChecking(false);
      if (result.ok && !result.value.failure) setServices(result.value.services);
      else {
        setServices([]);
        setError("Could not check the current service connections.");
      }
    });
    return () => { active = false; };
  }, [canCheck, port, refresh]);
  return <>
    <PageHead crumbs={[{ label: "Problems" }]}>
      {canCheck && port ? <button className="button" disabled={checking} onClick={() => setRefresh(n => n + 1)}>{checking ? "Checking…" : "Check again"}</button> : null}
    </PageHead>
    <div className="page-body problems-page">
      {error ? <p role="alert" className="access-error">{error}</p> : null}
      {!project.runtime ? <StatePanel title="Workflow status unavailable"><p>Problems will appear when workflow data is available.</p></StatePanel>
        : !problems.length ? <StatePanel title="No open problems"><p>No workflow errors or failed trials need attention.</p></StatePanel>
        : <h2 className="section-title">{problems.length} open {problems.length === 1 ? "problem" : "problems"}</h2>}
      {problems.map(problem => {
        const agent = agents.find(item => item.id === problem.agentId);
        const advice = problem.service && canCheck ? connectionAdvice(problem.service, services) : null;
        return <article className="workflow-problem" key={problem.key}>
          <div className="problem-heading">
            <h3 className="setting-status"><StatusIcon tone="error" />{problem.step}</h3>
            {problem.at > 0 ? <span className="quiet">{formatTimestamp(problem.at)}</span> : null}
          </div>
          <p className="quiet">{[agent && cleanLine(agent.name), problem.trial ? "Failed trial" : "Technical error", problem.service].filter(Boolean).join(" · ")}</p>
          {advice ? <>
            <p role="status" className="problem-advice">{advice}</p>
            <details><summary>Original report</summary><p>{problem.message}</p></details>
          </> : <p>{problem.message}</p>}
          {[...problem.changes].map(([taskId, title]) => <a key={taskId} href={routeHref({view:"change",projectId,taskId})}>{title}</a>)}
          <div className="problem-links">
            {problem.service && admin ? <a className="button" href={routeHref({view:"teamTools"})}>Outside tools</a> : null}
            {problem.runHref ? <a className="button" href={problem.runHref}>View run</a> : null}
            {!problem.service && admin ? <a className="button" href={routeHref({view:"projectSettings",projectId})}>Project settings</a> : null}
            <a className="button" href={routeHref({view:"workflow",projectId})}>Workflow</a>
          </div>
        </article>;
      })}
    </div>
  </>;
}

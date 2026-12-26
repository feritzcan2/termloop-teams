import type { ChangeView } from "../model/change-model.js";
import { formatAgo, formatTimestamp } from "../model/duration.js";
import { StatusIcon } from "./icons.js";

export function StageOverview({ change, showPipeline }: { change: ChangeView; showPipeline: () => void }) {
  if (change.lines.length < 2) return null;
  function jump(key: string) {
    showPipeline();
    requestAnimationFrame(() => {
      const section = document.getElementById(`stage-${key}`);
      section?.focus({ preventScroll: true });
      section?.scrollIntoView({ block: "start" });
    });
  }
  return <nav className="change-stages" aria-label="Pipeline stages">
    {change.lines.map(({ line, tone, short, word }) => {
      const steps = change.steps.slice(line.first, line.end);
      const passed = steps.filter(step => step.state === "passed" && !step.skipped).length;
      return <button key={line.key} title={word} onClick={() => jump(line.key)}>
        <span><StatusIcon tone={tone} /><strong>{line.short === "PR" && !line.start ? "Pull request" : line.short}</strong></span>
        <span>{short}<span>{passed}/{steps.length} passed</span></span>
        <span className="stage-meter" aria-hidden="true">
          {steps.map(step => <i key={step.milestoneId} className={step.skipped ? "skipped" : step.error ? "error" : step.state} />)}
        </span>
      </button>;
    })}
  </nav>;
}

export function ChangeActivity({ change, now }: { change: ChangeView; now: number }) {
  const events: { at: number; label: string }[] = [];
  for (const step of change.steps) {
    if (step.decidedAtEpochMs !== null) {
      const result = step.skipped ? "Skipped" : step.error ? "Technical error" : step.state;
      events.push({ at: step.decidedAtEpochMs, label: `${step.title} · ${result}` });
    }
    for (const action of step.actions) events.push({ at: action.atEpochMs, label: `${step.title} · ${action.label} · ${action.on}` });
    for (const fix of step.fixer?.runs ?? []) events.push({ at: fix.atEpochMs, label: `${step.title} · ${fix.agentName} · ${fix.label}` });
  }
  for (const landing of change.landings) events.push({ at: landing.landedAtEpochMs, label: `Reached ${landing.branch}${landing.pullRequestNumber ? " via #" + landing.pullRequestNumber : ""}` });
  const move = change.lastManualMove;
  if (move) events.push({ at: move.atEpochMs, label: `${move.by} · ${move.from} → ${move.to}` });
  return <section className="detail-section">
    <h3 className="section-title">Recent activity</h3>
    {!events.length ? <p className="quiet">No activity recorded yet.</p> : <ol className="change-events">
      {events.sort((a, b) => b.at - a.at).map(({ at, label }, index) => <li key={index}>
        <span>{label}</span><time title={formatTimestamp(at)} dateTime={new Date(at).toISOString()}>{formatAgo(at, now)}</time>
      </li>)}
    </ol>}
  </section>;
}

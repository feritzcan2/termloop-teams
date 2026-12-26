import { useEffect, useRef, useState } from "react";
import type { ActiveLine } from "../model/active-work.js";
import type { Missing } from "../model/attention.js";
import { formatDuration, formatElapsed } from "../model/duration.js";
import { routeHref } from "../state/route.js";
import { StatusIcon } from "./icons.js";

/** More runs than this are a number that leads to all of them. */
const LINES = 3;
/** What is over sooner is not worth a line that comes and goes. */
const CALM_MS = 2_000;

/** The lines that are there for a while already. */
export function useCalm(lines: readonly ActiveLine[]): readonly ActiveLine[] {
  const seen = useRef<ReadonlyMap<string, number>>(new Map());
  const [, look] = useState(0);
  const at = Date.now();
  // The server knows since when; its clock may be ahead of this one.
  const first = new Map(lines.map(({ key, since }) => [key, Math.min(seen.current.get(key) ?? at, since ?? at)]));
  const young = lines.flatMap(({ key }) => { const left = first.get(key)! + CALM_MS - at; return left > 0 ? [left] : []; });
  const next = young.length ? Math.min(...young) : null;
  useEffect(() => { seen.current = first; });
  useEffect(() => {
    if (next === null) return;
    const timer = setTimeout(() => look((count) => count + 1), next);
    return () => clearTimeout(timer);
  }, [next]);
  return lines.filter(({ key }) => first.get(key)! + CALM_MS <= at);
}

/** What goes on now and what is still missing, above the server's rows. Not
    there while there is nothing to say. */
export function MenuStatus(props: { active: readonly ActiveLine[]; /** Where the rest of them is. */ runsHref: string; missing: readonly Missing[]; now: number }) {
  const { active, missing, now } = props;
  if (!active.length && !missing.length) return null;
  const more = active.length - LINES;
  return <div className="menu-status">
    {active.length ? <><h2 className="menu-heading">{active.some(line => line.waits) ? "Active & queued" : "Active agents"}</h2><ul>
      {active.slice(0, LINES).map(({ key, words, title, href, waits, since, agent }) => <li key={key}><a href={href} title={title || words}>
        <StatusIcon tone={waits ? "pending" : "evaluating"} /><span>{agent ? <strong>{agent}</strong> : null}{words}</span>
        {since !== null && now >= since ? <RunTime since={since} now={now} /> : null}
      </a></li>)}
      {more > 0 ? <li><a className="menu-status-more" href={props.runsHref}>View all {active.length} runs</a></li> : null}
    </ul></> : null}
    {missing.length ? <><h2 className="menu-heading">Needs attention</h2><ul>
      {missing.map(({ words, mark, route }) => <li key={words}><a className="menu-status-missing" href={routeHref(route)} title={`${mark}. ${words}`}><i className="status-dot" /><span>{words}</span></a></li>)}
    </ul></> : null}
  </div>;
}

function RunTime({ since, now }: { since: number; now: number }) {
  const [tick, setTick] = useState(0);
  const end = Math.max(tick, now);
  const underMinute = end - since < 60_000;
  useEffect(() => {
    if (!underMinute) return;
    const timer = setInterval(() => setTick(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [underMinute]);
  return <time>{underMinute ? formatDuration(since, end) : formatElapsed(since, end)}</time>;
}

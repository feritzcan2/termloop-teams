import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { candidatesByTask } from "../model/change-model.js";
import { cleanLine, pullRequestRef } from "../model/untrusted.js";
import { homeRoute } from "../state/project-choice.js";
import { routeHref } from "../state/route.js";
import type { TeamsSnapshot } from "../state/teams-snapshot.js";
import { Glyph, type GlyphName } from "./icons.js";

type Destination = { label: string; href: string; glyph: GlyphName; detail?: string };

export function QuickSearch({ snapshot, pages, recent, close }: {
  snapshot: TeamsSnapshot | null;
  pages: readonly Destination[];
  recent: readonly string[];
  close: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  useLayoutEffect(() => {
    const node = dialog.current!;
    if (node.showModal) node.showModal();
    else node.open = true;
    node.querySelector("input")?.focus();
    return () => node.close?.();
  }, []);
  const catalog = useMemo(() => {
    const projects: Destination[] = [];
    const changes: Destination[] = [];
    for (const project of snapshot?.projects ?? []) {
      const projectId = project.project.id;
      const name = cleanLine(project.project.name, 120);
      projects.push({ label: name, glyph: "overview", href: routeHref(homeRoute(projectId)) });
      const candidates = candidatesByTask(project.pullRequestCandidates);
      for (const task of project.tasks) {
        if (task.archived_at_epoch_ms !== null) continue;
        const pr = candidates.get(task.id);
        const ref = pr ? pullRequestRef(pr.repositoryOwner, pr.repositoryName, pr.number) : "";
        changes.push({ label: cleanLine(task.title, 300) || "Untitled change", detail: [name, ref].filter(Boolean).join(" · "),
          glyph: "pullRequest", href: routeHref({ view: "change", projectId, taskId: task.id }) });
      }
    }
    const agents: Destination[] = (snapshot?.teamAgents?.agents ?? []).map(agent => ({
      label: cleanLine(agent.name, 80), glyph: "agent", href: routeHref({ view: "teamAgent", agentId: agent.id }),
    }));
    return { projects, changes, agents };
  }, [snapshot]);
  const limit = query.trim() ? 50 : 8;
  const words = query.trim().toLowerCase().split(/\s+/);
  const matches = (entry: Destination) => words.every(word => (entry.label + " " + (entry.detail ?? "")).toLowerCase().includes(word));
  const recentChanges = query.trim() ? [] : recent.flatMap(href => catalog.changes.find(change => change.href === href) ?? []);
  const groups = [
    { title: "Recent", items: recentChanges },
    { title: "Navigation", items: pages.filter(matches) },
    { title: "Projects", items: catalog.projects.filter(matches) },
    { title: "Changes", items: catalog.changes.filter(change => !recentChanges.includes(change) && matches(change)).slice(0, limit) },
    { title: "Agents", items: catalog.agents.filter(matches) },
  ];
  const entries = groups.flatMap(group => group.items);
  const selected = Math.min(index, entries.length - 1);
  useEffect(() => {
    dialog.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [selected, query]);
  const positions = new Map(entries.map((entry, position) => [entry, position]));
  return <dialog className="quick-dialog" ref={dialog} aria-label="Quick search"
    onCancel={event => { event.preventDefault(); close(); }}
    onClick={event => { if (event.target === dialog.current) close(); }}
    onKeyDown={event => {
      if (event.nativeEvent.isComposing) return;
      if (event.key === "Escape") { event.preventDefault(); close(); }
      if (!entries.length) return;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        setIndex((selected + (event.key === "ArrowDown" ? 1 : -1) + entries.length) % entries.length);
      }
      if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
        event.preventDefault();
        window.location.hash = entries[selected]!.href;
        close();
      }
    }}>
    <div className="quick-field"><Glyph name="search" />
      <input role="combobox" aria-label="Search pages, projects, changes and agents" aria-controls="quick-results"
        aria-expanded="true" aria-activedescendant={selected >= 0 ? `quick-${selected}` : undefined}
        placeholder="Search pages, projects, changes and agents" value={query}
        onChange={event => { setQuery(event.target.value); setIndex(0); }} />
      <button className="icon-button" aria-label="Close search" onClick={close}><Glyph name="close" /></button>
    </div>
    <div id="quick-results" role="listbox" aria-label="Results">
      {!entries.length ? <p className="nav-empty" role="status">No matches found</p> : null}
      {groups.map(group => group.items.length ? <div key={group.title} role="group" aria-label={group.title}>
        <h3 className="menu-heading">{group.title}</h3>
        {group.items.map(item => {
          const at = positions.get(item)!;
          return <a key={item.href} id={`quick-${at}`} role="option" aria-selected={at === selected} tabIndex={-1}
            href={item.href} onClick={close} className="nav-item">
            <Glyph name={item.glyph} /><span className="nav-label">{item.label}</span>
            {item.detail ? <small>{item.detail}</small> : null}
          </a>;
        })}
      </div> : null)}
    </div>
    <footer>↑ ↓ Navigate · Enter Open · Esc Close</footer>
  </dialog>;
}

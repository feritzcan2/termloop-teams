import type { ReactNode } from "react";
import type { CardAnswer } from "../model/line-changes.js";
import type { TreeBranch, TreeNode } from "../model/line-tree.js";
import { Act, Card, FixerCard, Leads, type LinesProps, type Pointing } from "./WorkflowCards.js";

type TreeProps = LinesProps & Readonly<{
  /** How a change was answered at a step; null for all changes. */
  answerOf: (stepId: string) => CardAnswer | null;
  /** Whether the line was gone along at all. */
  followed: boolean;
  /** In place of the steps where there are none. */
  empty: ReactNode;
  pointing: Pointing;
  source?: string | undefined;
}>;

/** What follows something, as nested lists: a branch for each answer, the yes
    first, and in it what starts together. The styles draw the connectors. */
export function WorkflowTree(props: TreeProps & Readonly<{ branches: readonly TreeBranch[] }>) {
  const { branches, answerOf } = props;
  if (!branches.length) return null;
  const taken = ({ stepId, answer, gap }: TreeBranch) => !gap && props.followed && (!props.change || stepId === null || (answerOf(stepId)?.[answer] ?? false));
  return <ul className="line-ways" role="list">{branches.map((branch, index) => {
    const past = branches.slice(index + 1).some(taken);
    const source = props.source;
    return <li data-route={branch.word} key={index} className={`line-way${taken(branch) ? "" : " off"}${past ? " past" : ""}${branch.gap ? " gap" : ""}`}>
      {branch.word ? <span className="line-word">{branch.word}</span> : null}
      <ul className="line-leads" role="list">{branch.leads.map((node) => <li key={node.key} className="line-lead">
        {props.onAdd && !branch.gap && node.kind !== "empty" ? <button type="button" className="edge-add"
          aria-label={`Insert step before ${destination(node)}`} onClick={() => props.onAdd!(
            `Insert a step ${source ? `after "${source}" on ${branch.answer}, ` : ""}before "${destination(node)}" that `
          )} /> : null}
        <span className="line-tip" aria-hidden="true" />
        <div className="line-main"><Content {...props} node={node} /></div>
        <WorkflowTree {...props} source={node.kind === "empty" ? undefined : destination(node)} branches={node.branches} />
      </li>)}</ul>
    </li>;
  })}</ul>;
}

function destination(node: Exclude<TreeNode, { kind: "empty" }>): string {
  switch (node.kind) {
    case "step": return node.card.title;
    case "fixer": return node.exit.fixer!.job;
    case "action": return node.action.title;
    case "exit": return node.exit.to?.title ?? node.exit.text;
  }
}

function Content(props: TreeProps & Readonly<{ node: TreeNode }>) {
  const { node } = props;
  switch (node.kind) {
    case "step": return <>
      <Card {...props} card={node.card} answer={props.answerOf(node.card.step.id)} />
      <div className="line-outcomes">
        {props.ends?.has(node.card.step.id) && !node.branches.some(branch => branch.answer === "yes") ?
          <span className="line-end">Yes · End</span> : null}
        {node.nothing ? <p className="line-nothing" title="No action is configured for this answer">No <span>Wait</span></p> : null}
      </div>
    </>;
    case "action": return <Act {...props} stepId={node.stepId} action={node.action} />;
    case "fixer": return <FixerCard {...props} stepId={node.stepId} exit={node.exit} />;
    case "exit": return <p className={node.exit.to ? "line-exit retry" : "line-exit"}><Leads exit={node.exit} pointing={props.pointing} /></p>;
    case "empty": return props.empty;
  }
}

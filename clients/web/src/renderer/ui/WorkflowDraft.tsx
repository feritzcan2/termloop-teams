import type { PlaybookMilestoneDto } from "@termloop/contract/current";
import { cleanLine } from "../model/untrusted.js";
import { agentDecides, type NamedAgents } from "../model/workflow-facts.js";
import { stepLabel } from "../model/workflow-exits.js";

/** Only changed fields become a draft. The assistant still proposes the
    revision and Core applies it after review. */
export function WorkflowDraft({ steps, index, agents, onDraft }: {
  steps: readonly PlaybookMilestoneDto[];
  index: number;
  agents: NamedAgents;
  onDraft: (request: string) => void;
}) {
  const step = steps[index]!;
  const automatic = agentDecides(step) && step.gate !== "human";
  return <form className="workflow-draft" onSubmit={event => {
    event.preventDefault();
    const form = event.currentTarget;
    const values = new FormData(form);
    const changes: string[] = [];
    const agent = agents.find(a => a.id === values.get("agent"));
    if (agent) changes.push(`Assign "${cleanLine(agent.name, 100)}" (${agent.id}).`);
    const model = String(values.get("model") ?? "").trim();
    if (model) changes.push(`Use model "${model}" for this step.`);
    const instructions = String(values.get("instructions") ?? "").trim();
    if (instructions) changes.push(`Update the completion criteria to: ${instructions}`);
    for (const answer of ["yes", "no"]) {
      const target = values.get(answer);
      if (target === "end") changes.push(`On ${answer}, ${answer === "yes" ? "finish" : "stop"}.`);
      else if (target) changes.push(`On ${answer}, go to "${stepLabel(steps, Number(target))}" (step ${Number(target) + 1}).`);
    }
    if (!changes.length) return;
    onDraft(`Change "${stepLabel(steps, index)}" (step ${index + 1}).\n${changes.join("\n")}`);
    form.reset();
  }}>
    {automatic ? <label>Agent<select name="agent">
      <option value="">Keep current agent</option>
      {agents.filter(a => a.id !== step.teamAgentId).map(a => <option key={a.id} value={a.id}>{cleanLine(a.name, 100)}</option>)}
    </select></label> : null}
    {automatic ? <label>Model<input name="model" placeholder="Keep current model" maxLength={120} /></label> : null}
    {!step.deterministicCheck ? <label>New completion criteria<textarea name="instructions" rows={3} placeholder="Leave blank to keep current instructions" /></label> : null}
    {["yes", "no"].map(answer => <label key={answer}>On {answer}<select name={answer}>
      <option value="">Keep current route</option>
      {steps.map((s, i) => i !== index ? <option key={s.id} value={i}>{stepLabel(steps, i)}</option> : null)}
      <option value="end">{answer === "yes" ? "Finish" : "Stop"}</option>
    </select></label>)}
    <button type="submit" className="button">Draft changes</button>
  </form>;
}

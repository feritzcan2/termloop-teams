import assert from "node:assert/strict";
import test from "node:test";
import { METHODS } from "../dist/current.js";

test("Teams does not expose the desktop file editor or Git panel", () => {
  assert.deepEqual(METHODS.filter(method => method.startsWith("workspace.") || method.startsWith("sourceControl.")), []);
  assert.ok(METHODS.includes("project.listLocalBranches"));
  assert.ok(METHODS.includes("task.provisionWorktree"));
});

import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    environment: "node",
    maxWorkers: 4,
    minWorkers: 1,
    include: ["test/**/*.test.{ts,tsx}"],
  },
});

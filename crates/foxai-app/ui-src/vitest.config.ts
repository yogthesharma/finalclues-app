import { defineConfig } from "vitest/config";

/**
 * Unit tests for the pure overlay helpers. They run in Node with no DOM, so
 * they do not need the React/Tailwind Vite plugins the app build uses.
 */
export default defineConfig({
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});

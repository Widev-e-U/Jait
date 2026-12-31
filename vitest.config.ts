import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

export default defineConfig({
  resolve: {
    dedupe: ["react", "react-dom"],
    alias: {
      "@": fileURLToPath(new URL("./apps/web/src", import.meta.url)),
      "bun:sqlite": fileURLToPath(new URL("./tests/shims/bun-sqlite.ts", import.meta.url)),
      "drizzle-orm/bun-sqlite": "drizzle-orm/better-sqlite3",
      "@jait/shared": fileURLToPath(new URL("./packages/shared/src/index.ts", import.meta.url)),
      "@jait/api-client": fileURLToPath(new URL("./packages/api-client/src/index.ts", import.meta.url)),
      "@jait/screen-share": fileURLToPath(new URL("./packages/screen-share/src/index.ts", import.meta.url)),
      "@jait/ui-shared": fileURLToPath(new URL("./packages/ui-shared/src/index.ts", import.meta.url)),
    },
  },
  test: {
    globals: true,
    clearMocks: false,
    setupFiles: [fileURLToPath(new URL("./tests/vitest-state.ts", import.meta.url))],
    // Bound simultaneous fixtures on memory-limited local and CI hosts.
    maxWorkers: 4,
    environment: "node",
    testTimeout: 30_000,
    include: [
      // The gateway has a separate Rust test runner. Keep client and shared suites here.
      "packages/!(gateway)/src/**/*.test.ts",
      "apps/*/src/**/*.test.ts",
      "apps/*/src/**/*.test.tsx",
    ],
    server: {
      // @lobehub/icons pulls in @lobehub/ui (for its Avatar variant), which
      // transitively imports @emoji-mart/data's JSON without an import
      // attribute. Node's native ESM loader (used for externalized deps)
      // rejects that; routing these through Vite's transform pipeline
      // instead handles the bare JSON import correctly.
      deps: {
        inline: [/@lobehub\//, /@emoji-mart\//],
      },
    },
    coverage: {
      provider: "v8",
      include: ["packages/!(gateway)/src/**/*.ts", "apps/*/src/**/*.tsx", "apps/*/src/**/*.ts"],
      exclude: ["**/*.test.ts", "**/*.test.tsx", "**/*.spec.ts", "**/index.ts"],
    },
  },
});

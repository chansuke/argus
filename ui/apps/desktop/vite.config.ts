import { defineConfig } from "vitest/config";

export default defineConfig({
  esbuild: { jsx: "automatic" },
  clearScreen: false,
  // The address crates/argus-app/tauri.conf.json loads in development.
  server: { host: "127.0.0.1", port: 5173, strictPort: true },
  test: { environment: "jsdom" },
});

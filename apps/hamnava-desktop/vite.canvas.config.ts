import { defineConfig } from "vite";

// The canvas page is served by Rust on its own origin, so its runtime is one
// classic script (no module imports to resolve across origins).
export default defineConfig({
  publicDir: false,
  build: {
    emptyOutDir: false,
    lib: {
      entry: "src/canvas/runtime.ts",
      formats: ["iife"],
      name: "canvasRuntime",
      fileName: () => "canvas-runtime.js",
    },
  },
});

import react from "@vitejs/plugin-react";
import { resolve } from "node:path";
import { defineConfig } from "vite";

// The pages: the main window (index.html) and video display windows (display.html).
// Tauri loads dist/ in builds and the dev server (npm run tauri dev).
export default defineConfig({
  plugins: [react()],
  base: "./",
  clearScreen: false,
  server: { port: 5174, strictPort: true },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    rollupOptions: {
      input: {
        main: resolve(import.meta.dirname, "index.html"),
        display: resolve(import.meta.dirname, "display.html"),
      },
    },
  },
});

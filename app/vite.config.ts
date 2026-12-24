import react from "@vitejs/plugin-react";
import { resolve } from "node:path";
import { defineConfig } from "vite";

// The pages: the main window (index.html), video display windows (display.html),
// and the monitor numbers Identify shows (identify.html).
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
        identify: resolve(import.meta.dirname, "identify.html"),
      },
    },
  },
});

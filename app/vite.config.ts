import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// The window's page. Tauri loads dist/ in builds and the dev server (npm run tauri dev).
export default defineConfig({
  plugins: [react()],
  base: "./",
  clearScreen: false,
  server: { port: 5174, strictPort: true },
  build: { outDir: "dist", emptyOutDir: true, target: "es2022" },
});

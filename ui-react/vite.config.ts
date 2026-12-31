import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri ouvre http://localhost:5173 en mode dev (voir src-tauri/tauri.react.conf.json).
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: { outDir: "dist", target: "es2022", emptyOutDir: true },
});

import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const engine = `http://127.0.0.1:${process.env.SLICENP_PORT ?? 7878}`;

// Tauri expects a fixed port. /rpc is forwarded to `slicenp serve` when it is running.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5183,
    strictPort: true,
    proxy: { "/rpc": { target: engine, configure: (p) => p.on("error", () => {}) } },
    // The tested printer list lives at the top of the repository.
    fs: { allow: [".."] },
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: { target: ["es2022", "chrome111", "safari16.4"], chunkSizeWarningLimit: 1500 },
});

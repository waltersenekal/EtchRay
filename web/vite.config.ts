import { defineConfig } from "vite";

// During development the console is served by Vite and the API is proxied to a local
// `cargo run -p etchrayd -- --data ./etchray-data`.
export default defineConfig({
  build: { outDir: "dist", emptyOutDir: true, target: "es2022" },
  server: {
    port: 5173,
    proxy: {
      "/api": "http://127.0.0.1:8788",
      "/healthz": "http://127.0.0.1:8788"
    }
  }
});

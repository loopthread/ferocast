/// <reference types="vitest/config" />
import { fileURLToPath, URL } from "node:url";

import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [vue(), tailwindcss()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
  },
  test: {
    environment: "happy-dom",
  },
  server: {
    proxy: {
      "/api": "http://127.0.0.1:8090",
      "/mcp": "http://127.0.0.1:8090",
      "/stream": "http://127.0.0.1:8090",
      "/play": "http://127.0.0.1:8090",
      "/subs": "http://127.0.0.1:8090",
      "/echo": "http://127.0.0.1:8090",
      "/health": "http://127.0.0.1:8090",
      "/ready": "http://127.0.0.1:8090",
      "/playlist": "http://127.0.0.1:8090",
      "/viewed": "http://127.0.0.1:8090",
      "/api-docs": "http://127.0.0.1:8090",
      "/swagger-ui": "http://127.0.0.1:8090",
    },
  },
});
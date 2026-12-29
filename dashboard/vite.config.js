import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import demo from "./demo/server.js";

// `npm run demo` needs no server and shows sample data.
// `npm run dev` talks to a real server: NUVORA=http://nuvora.local npm run dev
const target = process.env.NUVORA || "http://nuvora.local";
export default defineConfig(({ mode }) => ({
  plugins: [vue(), mode === "demo" && demo()],
  build: { target: "es2022", assetsInlineLimit: 0, chunkSizeWarningLimit: 700 },
  server: mode === "demo" ? { port: 5180 } : { proxy: { "/api": { target, ws: true, changeOrigin: true, headers: { origin: target } } } },
}));

import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

// `npm run dev` talks to a real server: NUVORA=http://nuvora.local npm run dev
const target = process.env.NUVORA || "http://nuvora.local";
export default defineConfig({
  plugins: [vue()],
  build: { target: "es2022", assetsInlineLimit: 0, chunkSizeWarningLimit: 700 },
  server: { proxy: { "/api": { target, ws: true, changeOrigin: true, headers: { origin: target } } } },
});

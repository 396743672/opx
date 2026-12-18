import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import path from "path";

// @ts-expect-error process is a nodejs global
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(async () => ({
  plugins: [vue()],

  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
      // Force the offline iconify entry for ALL imports of @iconify/vue
      // so addCollection (in src/utils/icons.ts) and <Icon> (used by every
      // .vue file) share the same module-local storage. The main entry's
      // addCollection returns true but registers nothing and the <Icon>
      // component falls back to the network API (unreachable here), leaving
      // every icon blank. Fixed 2026-08-18.
      "@iconify/vue": "@iconify/vue/offline",
    },
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    // 显式绑定 IPv4 127.0.0.1：host:false 时 Vite 按 localhost 解析结果只监听 [::1]，
    // 而 WebView2 访问 localhost 时先走 127.0.0.1 被拒，导致 dev 模式白屏。
    host: host || "127.0.0.1",
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri` and build-output backups
      //    (`dist.bak-*`). The backup is only a safety copy kept while
      //    `vite build` cannot empty dist/; watching it lets Vite hold a
      //    module-graph edge into a directory that is later deleted, which
      //    surfaces as "ENOENT ... dist.bak-xxxx/tauri.svg" in main.css.
      ignored: ["**/src-tauri/**", "**/dist.bak-*/**"],
    },
  },
}));

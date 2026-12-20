import { readFileSync } from "node:fs";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
export default defineConfig({
  base: "./",
  plugins: [vue()],
  server: {
    host: "127.0.0.1",
    proxy: {
      "/api": {
        target: "https://127.0.0.1:8080",
        changeOrigin: true,
        // 本地调试使用受信的回环证书，仅由 Vite 服务端读取测试令牌。
        headers: process.env.VEYDECK_DEV_ENTRY_TOKEN_FILE
          ? {
              "X-Veydeck-Entry-Token": readFileSync(
                process.env.VEYDECK_DEV_ENTRY_TOKEN_FILE,
                "utf8",
              ).trim(),
            }
          : undefined,
      },
    },
  },
});

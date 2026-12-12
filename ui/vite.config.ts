import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  base: "./",
  // 品牌設定放在 repo 根目錄的 brand/（Rust 外殼也讀同一份），開發伺服器要能讀到上一層
  server: { fs: { allow: [".."] } },
});

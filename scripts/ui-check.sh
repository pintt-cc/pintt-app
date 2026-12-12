#!/bin/sh
# 建置介面並跑自動爆版檢查（docs/ui.md）。用 root 執行。截圖在 ui/check/out/。
set -eu
# 掛整個 repo：介面會讀 repo 根目錄的 brand/brand.json
cd "$(dirname "$0")/.."
exec docker run --rm -v "$PWD":/repo -v pintt-app-npm:/root/.npm -w /repo/ui mcr.microsoft.com/playwright:v1.49.1-noble \
  sh -c 'if [ -f package-lock.json ]; then npm ci --no-audit --no-fund; else npm install --no-audit --no-fund; fi && npm run build && node check/layout.mjs'

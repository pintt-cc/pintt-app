#!/usr/bin/env python3
"""品牌設定的一致性檢查：brand/brand.json 是唯一來源；Tauri 設定檔裡重複的名稱與 ID 必須和它相同。
用法：python3 scripts/brand-check.py（scripts/test.sh 會先跑）"""
import json
import pathlib
import sys

root = pathlib.Path(__file__).resolve().parent.parent
brand = json.loads((root / "brand/brand.json").read_text(encoding="utf-8"))
conf = json.loads((root / "app/src-tauri/tauri.conf.json").read_text(encoding="utf-8"))
problems = []
if conf["productName"] != brand["name"]:
    problems.append(f'tauri.conf.json productName = {conf["productName"]!r}，brand.json name = {brand["name"]!r}')
if conf["identifier"] != brand["identifier"]:
    problems.append(f'tauri.conf.json identifier = {conf["identifier"]!r}，brand.json identifier = {brand["identifier"]!r}')
for w in conf["app"]["windows"]:
    if w.get("title") != brand["name"]:
        problems.append(f'視窗標題 {w.get("title")!r} 和 brand.json name 不同')
features = {"web", "push", "post", "terminal", "pinttMember"}
if set(brand["features"]) != features:
    problems.append(f'features 必須剛好是 {sorted(features)}')
for p in problems:
    print("品牌設定不一致：" + p, file=sys.stderr)
sys.exit(1 if problems else 0)

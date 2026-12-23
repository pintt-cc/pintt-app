// 自動爆版檢查：用無介面瀏覽器打開每個畫面，在多種寬度與字體大小下量測，抓出排版問題。
// 用法（在 Playwright 容器裡）：node check/layout.mjs   規則見 docs/ui.md
// Windows：PW_CHANNEL=msedge node check/layout.mjs（用系統的 Edge 與中文字型）
import { chromium } from "playwright";
import http from "node:http";
import fs from "node:fs";
import path from "node:path";

const DIST = path.resolve("dist");
const OUT = path.resolve("check/out");
const WIDTHS = [320, 375, 414, 768, 1280];
const SCALES = [1, 2];
// 畫面 → 要測的資料（網址參數）
const SCREENS = {
  list: ["data=ptt2", "data=extreme", "site=web"],
  article: ["data=ptt2", "data=extreme", "site=web", "data=extreme&compose=confirm", "data=ptt2&compose=error", "data=extreme&extend=1"],
  login: ["", "otp=1"],
  boards: ["", "site=web", "ball=1"],
  terminal: [""],
  mail: ["", "mail=empty"],
  compose: ["", "post=confirm", "post=error", "reply=1"],
  mailCompose: ["", "post=confirm", "post=error"],
  search: ["", "search=results", "search=empty"],
};

// 元件的 CSS 不能寫顏色值：顏色都要用 theme.css 的變數，主題才換得乾淨
{
  const css = fs.readFileSync(path.resolve("src/styles.css"), "utf8");
  const bad = css.split("\n").map((l, i) => [i + 1, l]).filter(([, l]) => /#[0-9a-fA-F]{3,8}\b|rgba?\(|hsla?\(/.test(l));
  if (bad.length) {
    for (const [n, l] of bad) console.log(`✗ src/styles.css 第 ${n} 行寫了顏色值（請改用 theme.css 的變數）：${l.trim()}`);
    process.exit(1);
  }
}

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".svg": "image/svg+xml" };
const server = http.createServer((req, res) => {
  const url = new URL(req.url, "http://x");
  let file = path.join(DIST, decodeURIComponent(url.pathname));
  if (!file.startsWith(DIST) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) file = path.join(DIST, "index.html");
  res.writeHead(200, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}/`;

// 在頁面裡執行：回傳找到的問題
function inspect() {
  const problems = [];
  const describe = (el) => {
    const t = (el.textContent || "").trim().replace(/\s+/g, " ");
    return `${el.tagName.toLowerCase()}.${[...el.classList].join(".")}「${t.slice(0, 24)}${t.length > 24 ? "…" : ""}」`;
  };
  for (const el of document.querySelectorAll("[data-lines]")) {
    const n = Number(el.dataset.lines);
    const lh = parseFloat(getComputedStyle(el).lineHeight);
    const h = el.getBoundingClientRect().height;
    if (h > lh * n + 1) problems.push(`文字超過 ${n} 行（高 ${h.toFixed(0)}px，行高 ${lh.toFixed(0)}px）：${describe(el)}`);
  }
  for (const row of document.querySelectorAll(".l-row, .l-split")) {
    const r = row.getBoundingClientRect();
    const kids = [...row.children].map((c) => [c, c.getBoundingClientRect()]).filter(([, b]) => b.width > 0);
    for (const [c, b] of kids) {
      if (b.left < r.left - 1 || b.right > r.right + 1) problems.push(`超出所在列的邊界：${describe(c)}`);
    }
    // 同一列的子元件要在同一條水平線上（有重疊的垂直範圍），否則就是掉到下一行
    for (const [c, b] of kids.slice(1)) {
      const [, first] = kids[0];
      if (b.top >= first.bottom || b.bottom <= first.top) problems.push(`掉到下一行：${describe(c)}`);
    }
    if (row.dataset.rowError !== undefined) problems.push(`Row 沒有剛好一個 Grow（有 ${row.dataset.rowError} 個）：${describe(row)}`);
  }
  // Grow 會縮：裡面不能有東西比它寬（否則被硬切，例如按鈕不肯縮）
  for (const g of document.querySelectorAll(".l-grow")) {
    if (g.scrollWidth > g.clientWidth + 1) problems.push(`內容被裁切（Grow 裡有東西比它寬 ${g.scrollWidth - g.clientWidth}px）：${describe(g)}`);
  }
  // Flow 可以換行，但每個標籤都不能超出邊界
  for (const flow of document.querySelectorAll(".l-flow")) {
    const r = flow.getBoundingClientRect();
    for (const c of flow.children) {
      const b = c.getBoundingClientRect();
      if (b.width > 0 && (b.left < r.left - 1 || b.right > r.right + 1)) problems.push(`超出所在列的邊界：${describe(c)}`);
    }
  }
  // 點擊目標至少 24×24 CSS px（WCAG 2.2 的 2.5.8）。文章內文裡的連結屬於「行內文字」例外，不檢查
  for (const t of document.querySelectorAll("button, [role=button], input, select, textarea, a.btn, a.pill")) {
    // 包在 <label> 裡的勾選框、輸入框：點整個標籤都有效，量標籤
    const b = (t.closest("label") ?? t).getBoundingClientRect();
    if (b.width > 0 && b.height > 0 && (b.width < 24 || b.height < 24)) {
      problems.push(`點擊目標太小（${Math.round(b.width)}×${Math.round(b.height)}，至少 24×24）：${describe(t)}`);
    }
  }
  if (document.documentElement.scrollWidth > window.innerWidth + 1) {
    problems.push(`整頁出現橫向捲軸（內容寬 ${document.documentElement.scrollWidth}px）`);
  }
  return problems;
}

fs.rmSync(OUT, { recursive: true, force: true });
fs.mkdirSync(OUT, { recursive: true });
// PW_CHANNEL=msedge：用系統裝的 Edge（例如在 Windows 上用 Windows 的中文字型檢查，不另外下載瀏覽器）
const browser = await chromium.launch(process.env.PW_CHANNEL ? { channel: process.env.PW_CHANNEL } : {});

// 先檢查「檢查程式」本身：故意寫壞的頁面一定要抓到每一種問題
{
  const page = await browser.newPage({ viewport: { width: 320, height: 900 } });
  await page.goto(`${base}?selftest=1`);
  await page.waitForSelector("[data-item]");
  const found = await page.evaluate(inspect);
  await page.close();
  const expected = ["Row 沒有剛好一個 Grow", "超出所在列的邊界", "文字超過 1 行", "整頁出現橫向捲軸", "內容被裁切", "點擊目標太小"];
  const missing = expected.filter((e) => !found.some((f) => f.startsWith(e)));
  if (missing.length) {
    console.log(`✗ 檢查程式失效：自我測試頁應該抓到但沒抓到「${missing.join("」「")}」`);
    process.exit(2);
  }
  console.log(`✓ 自我測試：${expected.length} 種問題都抓得到`);
}
let failed = 0;
const report = [];
for (const [screen, datasets] of Object.entries(SCREENS)) {
for (const data of datasets) {
  for (const scale of SCALES) {
    for (const width of WIDTHS) {
      const page = await browser.newPage({ viewport: { width, height: 900 }, deviceScaleFactor: 1 });
      const errors = [];
      page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
      page.on("pageerror", (e) => errors.push(String(e)));
      await page.goto(`${base}?screen=${screen}&${data}&scale=${scale}`);
      await page.waitForSelector(".screen");
      await page.waitForTimeout(400); // 模擬資料載入
      await page.evaluate(() => document.fonts.ready);
      const problems = [...(await page.evaluate(inspect)), ...errors.map((e) => `主控台錯誤：${e}`)];
      const name = `${screen}${data ? "-" + data.split("=")[1] : ""}-${width}px-${scale * 100}%`;
      await page.screenshot({ path: `${OUT}/${name}.png`, fullPage: false });
      await page.close();
      report.push({ name, problems });
      if (problems.length) {
        failed++;
        console.log(`✗ ${name}`);
        for (const p of [...new Set(problems)].slice(0, 12)) console.log(`    ${p}`);
      } else {
        console.log(`✓ ${name}`);
      }
    }
  }
}
}
fs.writeFileSync(`${OUT}/report.json`, JSON.stringify(report, null, 1));
await browser.close();
server.close();
console.log(failed ? `\n${failed} 個組合有排版問題（截圖在 check/out/）` : `\n全部 ${report.length} 個組合通過（截圖在 check/out/）`);
process.exit(failed ? 1 : 0);

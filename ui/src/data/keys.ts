// 鍵盤 → 送給 PTT 的位元組（以字串表示，核心用 UTF-8 送出）。VT100 序列，和 PuTTY 等終端機相同。

const SPECIAL: Record<string, string> = {
  Enter: "\r",
  Backspace: "\x7f",
  Tab: "\t",
  Escape: "\x1b",
  ArrowUp: "\x1b[A",
  ArrowDown: "\x1b[B",
  ArrowRight: "\x1b[C",
  ArrowLeft: "\x1b[D",
  Home: "\x1b[1~",
  Insert: "\x1b[2~",
  Delete: "\x1b[3~",
  End: "\x1b[4~",
  PageUp: "\x1b[5~",
  PageDown: "\x1b[6~",
};

/** 按鍵事件 → 要送的字串；不處理的鍵（例如單獨按 Shift）回傳 null */
export function keyToBytes(e: { key: string; ctrlKey: boolean; altKey: boolean; metaKey: boolean }): string | null {
  // ⌘ 組合鍵留給系統（複製、貼上、關視窗）
  if (e.metaKey) return null;
  if (e.ctrlKey && !e.altKey && e.key.length === 1) {
    const c = e.key.toUpperCase().charCodeAt(0);
    if (c >= 64 && c <= 95) return String.fromCharCode(c - 64); // Ctrl-A = 0x01 …
    return null;
  }
  if (e.key in SPECIAL) return SPECIAL[e.key];
  if (e.key.length === 1 && !e.ctrlKey) return (e.altKey ? "\x1b" : "") + e.key;
  return null;
}

/** 手機上沒有實體鍵盤時用的按鍵列 */
export const KEY_BAR: { label: string; keys: string; aria: string }[] = [
  { label: "←", keys: "\x1b[D", aria: "左（離開）" },
  { label: "↑", keys: "\x1b[A", aria: "上" },
  { label: "↓", keys: "\x1b[B", aria: "下" },
  { label: "→", keys: "\x1b[C", aria: "右（進入）" },
  { label: "Enter", keys: "\r", aria: "Enter" },
  { label: "空白", keys: " ", aria: "空白鍵" },
  { label: "q", keys: "q", aria: "q（離開）" },
  { label: "PgUp", keys: "\x1b[5~", aria: "上一頁" },
  { label: "PgDn", keys: "\x1b[6~", aria: "下一頁" },
  { label: "Esc", keys: "\x1b", aria: "Esc" },
];

// 看板內搜尋：標題關鍵字、作者、推文數、文章代碼。結果點開就是那篇文章。
// 搜尋結果的編號是「結果裡的第幾篇」，App 不拿它推文；從結果打開的文章，推文、回文都用文章代碼指定。
import { useState } from "react";
import { Flow, Grow, Row, Stack, Text } from "../ui/layout";
import { IconBack } from "../ui/icons";
import Notice, { type Status } from "../ui/Notice";
import { Item } from "./ArticleListScreen";
import type { ListItem } from "../types";

export type SearchKind = "title" | "author" | "pushes" | "aid";

const KINDS: { id: SearchKind; label: string; placeholder: string }[] = [
  { id: "title", label: "標題", placeholder: "關鍵字" },
  { id: "author", label: "作者", placeholder: "PTT 帳號" },
  { id: "pushes", label: "推文數", placeholder: "例如 30（負數是噓文數）" },
  { id: "aid", label: "文章代碼", placeholder: "例如 #1h6HI5wa" },
];

/** 送出前先檢查格式；回傳錯誤說明，沒問題回傳空字串 */
export function checkSearch(kind: SearchKind, text: string): string {
  const t = text.trim();
  if (t === "") return "";
  if (kind === "author" && !/^[A-Za-z][A-Za-z0-9]{1,11}$/.test(t)) return "不是 PTT 帳號的格式";
  if (kind === "pushes" && !(/^-?\d+$/.test(t) && Math.abs(Number(t)) <= 100)) return "請輸入 -100 到 100 的整數";
  if (kind === "aid" && !/^#?[0-9A-Za-z_-]{8}$/.test(t)) return "文章代碼是 8 個英數字，例如 #1h6HI5wa";
  return "";
}

export default function SearchScreen({
  board,
  results,
  status,
  onBack,
  onSearch,
  onOpen,
  initial,
}: {
  board: string;
  /** null = 還沒搜尋 */
  results: ListItem[] | null;
  status: Status;
  onBack: () => void;
  onSearch: (kind: SearchKind, text: string) => void;
  onOpen: (item: ListItem) => void;
  /** 爆版檢查用 */
  initial?: { kind?: SearchKind; text?: string };
}) {
  const [kind, setKind] = useState<SearchKind>(initial?.kind ?? "title");
  const [text, setText] = useState(initial?.text ?? "");
  const problem = checkSearch(kind, text);
  const canSearch = text.trim() !== "" && problem === "" && status.kind !== "loading";
  const current = KINDS.find((k) => k.id === kind) ?? KINDS[0];
  // PTT 列表新的在下面；這裡新的在上
  const sorted = results ? [...results].sort((a, b) => (b.number ?? 0) - (a.number ?? 0)) : [];

  return (
    <div className="screen">
      <header className="top">
        <Row gap={2}>
          <button className="icon-btn" aria-label="返回文章列表" onClick={onBack}>
            <IconBack />
          </button>
          <Grow>
            <Text lines={1} bold>
              在 {board} 搜尋
            </Text>
          </Grow>
        </Row>
      </header>
      <div className="form">
        <Stack gap={2}>
          <Flow>
            {KINDS.map((k) => (
              <button key={k.id} className={k.id === kind ? "pill pill-on" : "pill"} aria-pressed={k.id === kind} onClick={() => setKind(k.id)}>
                <Text lines={1} size="s">
                  {k.label}
                </Text>
              </button>
            ))}
          </Flow>
          <form
            className="field"
            onSubmit={(e) => {
              e.preventDefault();
              if (canSearch) onSearch(kind, text.trim());
            }}
          >
            <input
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder={current.placeholder}
              aria-label={current.label}
              inputMode={kind === "pushes" ? "numeric" : undefined}
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
            />
            {problem && (
              <Text lines="all" size="s" tone="accent">
                {problem}
              </Text>
            )}
            <button className="btn" type="submit" disabled={!canSearch}>
              <Text lines={1} bold>
                搜尋
              </Text>
            </button>
          </form>
        </Stack>
      </div>
      <Notice status={status} />
      <main className="feed">
        {results && results.length === 0 && status.kind === "idle" && (
          <div className="form">
            <Text lines="all" tone="muted">
              找不到符合的文章。
            </Text>
          </div>
        )}
        {sorted.map((i) => (
          <Item key={`${i.number}-${i.title}`} item={i} onOpen={() => onOpen(i)} />
        ))}
      </main>
    </div>
  );
}

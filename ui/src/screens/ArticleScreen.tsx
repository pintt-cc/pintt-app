// 文章頁：標題、作者、內文，下面接推文串（Threads 式）。同一人連續的推文併成一塊，只顯示一次帳號。
// 推文一次畫 SLICE 則，按「顯示更多」再畫下一批（元件數有上限）。
import { useState } from "react";
import { Flow, Grow, Row, Stack, Text } from "../ui/layout";
import { IconBack } from "../ui/icons";
import type { Article, Reply } from "../types";
import Notice, { type Status } from "../ui/Notice";
import Composer, { type PushKind } from "./Composer";
import { errorText } from "../data/errors";

const SLICE = 100;
const TAG: Record<string, string> = { push: "推", boo: "噓", arrow: "→", reply: "言" };

/** 連續、同一人、同一種（推／噓／→／留言）的推文併成一組 */
function group(replies: Reply[]): Reply[][] {
  const out: Reply[][] = [];
  for (const r of replies) {
    const last = out[out.length - 1];
    // 只合併舊格式的推／噓／→；新格式留言每則有自己的樓層，不合併
    const same = last && r.user && last[0].user === r.user && last[0].kind === r.kind && ["push", "boo", "arrow"].includes(r.kind);
    if (same) last.push(r);
    else out.push([r]);
  }
  return out;
}

function ReplyGroup({ g }: { g: Reply[] }) {
  const first = g[0];
  if (first.kind === "note" || first.kind === "meta") {
    return (
      <div className="note">
        <Text lines="all" size={first.kind === "meta" ? "s" : "m"} tone="muted">
          {first.text}
        </Text>
      </div>
    );
  }
  return (
    <div className="reply" data-item>
      <Row gap={3} top>
        <span className={`tag tag-${first.kind}`} aria-label={TAG[first.kind]}>
          {TAG[first.kind]}
        </span>
        <Grow>
          <Stack gap={0}>
            {/* 帳號、時間、樓層：窄螢幕時整個換行，不會被切開 */}
            <Flow>
              <Text lines={1} size="s" bold>
                {first.user}
              </Text>
              <Text lines={1} size="s" tone="muted">
                {first.time}
              </Text>
              {first.floor !== null && (
                <Text lines={1} size="s" tone="muted">
                  #{first.floor}
                </Text>
              )}
            </Flow>
            {g.map((r, i) => (
              <Text key={i} lines="all" tone={r.removed ? "muted" : "normal"}>
                {r.text}
              </Text>
            ))}
          </Stack>
        </Grow>
      </Row>
    </div>
  );
}

/** 評分列：推、噓、取消。按下就送出（PTT 的評分沒有確認，但可以取消），結果照 PTT 的訊息顯示 */
function RatingBar({ onRate }: { onRate: (rating: "up" | "down" | "clear") => Promise<string> }) {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ text: string; error: boolean } | null>(null);
  const run = async (r: "up" | "down" | "clear") => {
    setBusy(true);
    try {
      setResult({ text: await onRate(r), error: false });
    } catch (e) {
      setResult({ text: errorText(e), error: true });
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="rating">
      <Stack gap={2}>
        <Flow>
          <Text lines={1} size="s" tone="muted">
            評分
          </Text>
          <button className="pill tag-push" onClick={() => run("up")} disabled={busy}>
            <Text lines={1} size="s" bold>
              推
            </Text>
          </button>
          <button className="pill tag-boo" onClick={() => run("down")} disabled={busy}>
            <Text lines={1} size="s" bold>
              噓
            </Text>
          </button>
          <button className="pill" onClick={() => run("clear")} disabled={busy}>
            <Text lines={1} size="s">
              取消評分
            </Text>
          </button>
        </Flow>
        {(busy || result) && (
          <Text lines="all" size="s" tone={result?.error ? "accent" : "muted"}>
            {busy ? "送出中…" : result?.text}
          </Text>
        )}
      </Stack>
    </div>
  );
}

export default function ArticleScreen({
  article,
  board,
  status,
  onBack,
  onRetry,
  onTerminal,
  readOnly = false,
  onPush,
  pushRoom = 48,
  composeInitial,
  actions = [],
  onReply,
  replyLabel = "回文",
  onRate,
}: {
  /** 評分（PTT2 才有）；回傳 PTT 的結果訊息 */
  onRate?: (rating: "up" | "down" | "clear") => Promise<string>;
  /** 回文；網頁版或關掉發文功能時不給 */
  onReply?: () => void;
  /** 回文按鈕的字（信件用「回信」） */
  replyLabel?: string;
  /** 下游專案加的動作按鈕（顯示在標題下方） */
  actions?: { id: string; label: string; run: () => void }[];
  /** 推文；沒給就不顯示推文欄 */
  onPush?: (kind: PushKind, text: string) => Promise<void>;
  pushRoom?: number;
  composeInitial?: Parameters<typeof Composer>[0]["initial"];
  /** 唯讀（網頁版）：不顯示推文欄 */
  readOnly?: boolean;
  article: Article | null;
  board: string;
  status: Status;
  onBack?: () => void;
  onRetry?: () => void;
  onTerminal?: () => void;
}) {
  const [shown, setShown] = useState(SLICE);
  const h = article?.header ?? null;
  const replies = article?.replies ?? [];
  const groups = group(replies.slice(0, shown));
  const rest = replies.length - shown;
  return (
    <div className="screen">
      <header className="top">
        <Row gap={2}>
          <button className="icon-btn" aria-label="返回" onClick={onBack}>
            <IconBack />
          </button>
          <Grow>
            <Text lines={1} bold>
              {h?.board || board}
            </Text>
          </Grow>
          {onReply && article && (
            <button className="pill" onClick={onReply}>
              <Text lines={1} size="s" bold>
                {replyLabel}
              </Text>
            </button>
          )}
        </Row>
      </header>
      <Notice status={status} onRetry={onRetry} onTerminal={onTerminal} />
      <main className="feed">
        {h && (
          <section className="art-head">
            <Stack gap={2}>
              <Flow>
                <Text lines={1} size="s" tone="muted">
                  {h.author}
                  {h.nick ? ` (${h.nick})` : ""}
                </Text>
                <Text lines={1} size="s" tone="muted">
                  {h.time}
                </Text>
              </Flow>
              <Text lines="all" size="l" bold>
                {h.title}
              </Text>
              {actions.length > 0 && (
                <Flow>
                  {actions.map((a) => (
                    <button key={a.id} className="pill" onClick={a.run}>
                      <Text lines={1} size="s">
                        {a.label}
                      </Text>
                    </button>
                  ))}
                </Flow>
              )}
            </Stack>
          </section>
        )}
        {article && (
        <section className="art-body">
          {article.body.map((l, i) =>
            l.value.trim() === "" ? (
              <div key={i} className="blank" />
            ) : (
              <Text key={i} lines="all" size={l.kind === "meta" ? "s" : "m"} tone={l.kind === "meta" ? "muted" : "normal"}>
                {l.value}
              </Text>
            ),
          )}
        </section>
        )}
        {article && onRate && <RatingBar onRate={onRate} />}
        {article && (
        <div className="replies-head">
          <Row>
            <Grow>
              <Text lines={1} size="s" tone="muted" bold>
                推文 {replies.filter((r) => r.kind !== "note" && r.kind !== "meta").length} 則
              </Text>
            </Grow>
          </Row>
        </div>
        )}
        {groups.map((g, i) => (
          <ReplyGroup key={i} g={g} />
        ))}
        {rest > 0 && (
          <button className="more" onClick={() => setShown(shown + SLICE)}>
            <Text lines={1} size="s">
              顯示更多推文（還有 {rest} 則）
            </Text>
          </button>
        )}
      </main>
      {!readOnly && onPush && <Composer room={pushRoom} onSend={onPush} initial={composeInitial} />}
    </div>
  );
}

// 推文欄：選推／噓／→、打字、送出。推文送出後不能收回，所以一定要再按一次「確定送出」。
// 欄數照 PTT 算（中文字 2 欄）；超過、或 PTT 把推／噓改成 → 時，核心會取消並說明原因，這裡照實顯示。
import { useState } from "react";
import { End, Flow, Grow, Row, Stack, Text } from "../ui/layout";
import { errorText } from "../data/errors";

export type PushKind = "push" | "boo" | "arrow";
const KINDS: { kind: PushKind; label: string }[] = [
  { kind: "push", label: "推" },
  { kind: "boo", label: "噓" },
  { kind: "arrow", label: "→" },
];

/** PTT 的欄數：ASCII 1 欄，其他 2 欄 */
export function columns(s: string): number {
  let n = 0;
  for (const c of s) n += c.charCodeAt(0) < 128 ? 1 : 2;
  return n;
}

type Stage = "edit" | "confirm" | "sending";

export default function Composer({
  room,
  onSend,
  initial,
}: {
  /** 一則最多幾欄 */
  room: number;
  /** 送出；失敗時 reject，訊息會顯示在推文欄 */
  onSend: (kind: PushKind, text: string) => Promise<void>;
  /** 爆版檢查用：直接顯示某個狀態 */
  initial?: { stage?: Stage; text?: string; error?: string };
}) {
  const [kind, setKind] = useState<PushKind>("push");
  const [text, setText] = useState(initial?.text ?? "");
  const [stage, setStage] = useState<Stage>(initial?.stage ?? "edit");
  const [error, setError] = useState(initial?.error ?? "");
  const used = columns(text.trim());
  const left = room - used;
  const canSend = text.trim() !== "" && left >= 0;
  const mark = KINDS.find((k) => k.kind === kind)!.label;

  const send = async () => {
    setStage("sending");
    setError("");
    try {
      await onSend(kind, text.trim());
      setText("");
      setStage("edit");
    } catch (e) {
      setError(errorText(e));
      setStage("edit");
    }
  };

  if (stage !== "edit") {
    return (
      <footer className="composer">
        <Stack gap={2}>
          <Text lines="all">
            {mark} {text.trim()}
          </Text>
          <Text lines="all" size="s" tone="muted">
            {stage === "sending" ? "送出中…" : "送出後會出現在 PTT 上，不能收回"}
          </Text>
          {/* 窄螢幕、大字體時按鈕可以換行，不會擠出畫面 */}
          <Flow>
            <button className="pill" onClick={() => setStage("edit")} disabled={stage === "sending"}>
              <Text lines={1} size="s">
                取消
              </Text>
            </button>
            <button className="pill pill-on" onClick={send} disabled={stage === "sending"}>
              <Text lines={1} size="s" bold>
                確定送出
              </Text>
            </button>
          </Flow>
        </Stack>
      </footer>
    );
  }

  return (
    <footer className="composer">
      <Stack gap={2}>
        {/* 種類與剩餘欄數：窄螢幕、大字體時換行 */}
        <Flow>
          {KINDS.map((k) => (
            <button
              key={k.kind}
              className={`pill tag-${k.kind}${kind === k.kind ? " pill-on" : ""}`}
              aria-pressed={kind === k.kind}
              aria-label={k.label}
              onClick={() => setKind(k.kind)}
            >
              <Text lines={1} size="s" bold>
                {k.label}
              </Text>
            </button>
          ))}
          <Text lines={1} size="s" tone={left < 0 ? "accent" : "muted"}>
            {left < 0 ? `超過 ${-left} 欄` : `還可以打 ${left} 欄`}
          </Text>
        </Flow>
        {error && (
          <Text lines="all" size="s" tone="accent">
            {error}
          </Text>
        )}
        <Row gap={2}>
          <Grow>
            <input
              className="push-input"
              value={text}
              placeholder="推文…"
              aria-label="推文內容"
              onChange={(e) => {
                setText(e.target.value);
                setError("");
              }}
              onKeyDown={(e) => e.key === "Enter" && canSend && setStage("confirm")}
            />
          </Grow>
          <End>
            <button className="pill pill-on" onClick={() => setStage("confirm")} disabled={!canSend}>
              <Text lines={1} size="s" bold>
                送出
              </Text>
            </button>
          </End>
        </Row>
      </Stack>
    </footer>
  );
}

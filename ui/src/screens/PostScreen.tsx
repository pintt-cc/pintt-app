// 發文／寫信：（收件人、）標題、內文，按「送出」後還要再按「確定發文」或「確定寄出」。發出後不能收回。
// 分類直接寫在標題裡（例如「[問卦] …」）。內文太長的行會自動換行（每行最多 78 欄，中文字 2 欄）。
// 核心在 PTT 存檔前會核對收件人、標題與內文；不符、或看板有發文範本，就放棄，什麼都不會發出。
import { useEffect, useState } from "react";
import { Flow, Grow, Row, Stack, Text } from "../ui/layout";
import { IconBack } from "../ui/icons";
import { columns } from "./Composer";
import { errorText } from "../data/errors";

type Stage = "edit" | "confirm" | "sending";
export type Limits = { titleCols: number; lineCols: number; maxLines: number };

export default function PostScreen({
  board,
  limits,
  onBack,
  onSend,
  initial,
  replyTo,
  mail,
}: {
  /** 發文的看板（寫信時不用） */
  board?: string;
  /** 寫信：收件人（回信時帶入，可以改） */
  mail?: { to: string };
  /** 回文：原文標題（標題固定用「Re: 原標題」，不能改） */
  replyTo?: string;
  limits: Limits;
  onBack: () => void;
  /** 發文或寄信（to 是收件人，只有寫信才有）；失敗時 reject，訊息顯示在畫面上 */
  onSend: (title: string, body: string, to: string) => Promise<void>;
  /** 爆版檢查用；寫信時 title 是帶入的主題 */
  initial?: { stage?: Stage; title?: string; body?: string; error?: string; to?: string };
}) {
  const [title, setTitle] = useState(initial?.title ?? (replyTo !== undefined ? `Re: ${replyTo.replace(/^Re:\s*/, "")}` : ""));
  const [body, setBody] = useState(initial?.body ?? "");
  const [to, setTo] = useState(initial?.to ?? mail?.to ?? "");
  // PTT 帳號：2～12 個英文字母或數字，英文字母開頭（核心會再檢查一次）
  const toOk = /^[A-Za-z][A-Za-z0-9]{1,11}$/.test(to.trim());
  const [stage, setStage] = useState<Stage>(initial?.stage ?? "edit");
  const [error, setError] = useState(initial?.error ?? "");
  useEffect(() => setError(initial?.error ?? ""), [initial?.error]);

  const titleLeft = limits.titleCols - columns(title.trim());
  const lines = body.split("\n").reduce((n, l) => n + Math.max(1, Math.ceil(columns(l) / limits.lineCols)), 0);
  const canSend =
    title.trim() !== "" && body.trim() !== "" && (replyTo !== undefined || titleLeft >= 0) && lines <= limits.maxLines && (!mail || toOk);

  const send = async () => {
    setStage("sending");
    setError("");
    try {
      await onSend(title.trim(), body, to.trim());
    } catch (e) {
      setError(errorText(e));
      setStage("edit");
    }
  };

  return (
    <div className="screen">
      <header className="top">
        <Row gap={2}>
          <button className="icon-btn" aria-label={mail ? "返回信箱" : "返回文章列表"} onClick={onBack} disabled={stage === "sending"}>
            <IconBack />
          </button>
          <Grow>
            <Text lines={1} bold>
              {mail ? "寫信" : replyTo !== undefined ? `回文到 ${board}` : `發文到 ${board}`}
            </Text>
          </Grow>
        </Row>
      </header>
      <main className="feed form">
        {stage === "edit" ? (
          <Stack gap={3}>
            {error && (
              <Text lines="all" size="s" tone="accent">
                {error}
              </Text>
            )}
            {mail && (
              <label className="field">
                <Flow>
                  <Text lines={1} size="s" tone="muted">
                    收件人（PTT 帳號）
                  </Text>
                  {to.trim() !== "" && !toOk && (
                    <Text lines={1} size="s" tone="accent">
                      不是 PTT 帳號的格式
                    </Text>
                  )}
                </Flow>
                <input value={to} onChange={(e) => setTo(e.target.value)} placeholder="帳號" aria-label="收件人" autoCapitalize="off" autoCorrect="off" spellCheck={false} />
              </label>
            )}
            {replyTo !== undefined ? (
              <Stack gap={1}>
                <Text lines={1} size="s" tone="muted">
                  標題（用原標題，不引用原文）
                </Text>
                <Text lines="all" bold>
                  {title}
                </Text>
              </Stack>
            ) : (
            <label className="field">
              <Flow>
                <Text lines={1} size="s" tone="muted">
                  {mail ? "主題" : "標題（分類寫在前面，例如 [問卦]）"}
                </Text>
                <Text lines={1} size="s" tone={titleLeft < 0 ? "accent" : "muted"}>
                  {titleLeft < 0 ? `超過 ${-titleLeft} 欄` : `還可以打 ${titleLeft} 欄`}
                </Text>
              </Flow>
              <input value={title} onChange={(e) => setTitle(e.target.value)} placeholder={mail ? "主題" : "[閒聊] 標題"} aria-label={mail ? "主題" : "標題"} />
            </label>
            )}
            <label className="field">
              <Flow>
                <Text lines={1} size="s" tone="muted">
                  內文
                </Text>
                <Text lines={1} size="s" tone={lines > limits.maxLines ? "accent" : "muted"}>
                  約 {lines} 行（最多 {limits.maxLines} 行）
                </Text>
              </Flow>
              <textarea className="post-body" value={body} onChange={(e) => setBody(e.target.value)} aria-label="內文" />
            </label>
            <button className="btn" onClick={() => setStage("confirm")} disabled={!canSend}>
              <Text lines={1} bold>
                送出
              </Text>
            </button>
          </Stack>
        ) : (
          <Stack gap={3}>
            {mail && (
              <Text lines={1} size="s" tone="muted">
                寄給 {to.trim()}
              </Text>
            )}
            <Text lines="all" bold>
              {title.trim()}
            </Text>
            <div className="post-preview">
              <Text lines="all">{body}</Text>
            </div>
            <Text lines="all" size="s" tone="muted">
              {mail
                ? stage === "sending"
                  ? "寄信中…（PTT 寄出前會再核對一次收件人、主題與內文）"
                  : "信會寄到對方的 PTT 信箱，寄出後不能收回。超過每天的免費封數要付 Ptt 幣時，App 會取消，不會替你付。"
                : stage === "sending"
                  ? "發文中…（PTT 存檔前會再核對一次標題與內文）"
                  : "文章會出現在 PTT 上，發出後不能收回。"}
            </Text>
            <Flow>
              <button className="pill" onClick={() => setStage("edit")} disabled={stage === "sending"}>
                <Text lines={1} size="s">
                  返回修改
                </Text>
              </button>
              <button className="pill pill-on" onClick={send} disabled={stage === "sending"}>
                <Text lines={1} size="s" bold>
                  {mail ? "確定寄出" : "確定發文"}
                </Text>
              </button>
            </Flow>
          </Stack>
        )}
      </main>
    </div>
  );
}

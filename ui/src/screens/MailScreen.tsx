// 信箱：信件列表，新的在上。每封：寄件人 · 日期（寄件人可縮），下面是最多兩行的標題＋未讀標記。
// 信只在 PTT 上，不存進這台裝置的快取。
import { End, Grow, Row, Stack, Text } from "../ui/layout";
import { IconBack } from "../ui/icons";
import Notice, { type Status } from "../ui/Notice";
import type { MailItem } from "../types";

function Item({ item, onOpen }: { item: MailItem; onOpen: () => void }) {
  const unread = "+MR".includes(item.mark);
  return (
    <article className="item" data-item role="button" tabIndex={0} onClick={onOpen} onKeyDown={(e) => e.key === "Enter" && onOpen()}>
      <Stack gap={1}>
        <Row gap={1}>
          <Grow fill={false}>
            <Text lines={1} size="s" tone="muted">
              {item.author}
            </Text>
          </Grow>
          <Text lines={1} size="s" tone="muted">
            · {item.date}
            {item.kind === "R:" ? " · 回信" : item.kind === "轉" ? " · 轉寄" : ""}
          </Text>
        </Row>
        {/* 未讀標記放在標題這列：窄螢幕時由標題縮，資訊列不會擠爆 */}
        <Row gap={2} top>
          <Grow>
            <Text lines={2} bold={unread}>
              {item.title || "（無標題）"}
            </Text>
          </Grow>
          {unread && (
            <End>
              <span className="chip">未讀</span>
            </End>
          )}
        </Row>
      </Stack>
    </article>
  );
}

export default function MailScreen({
  items,
  status,
  onBack,
  onOpen,
  onRetry,
  onTerminal,
  onWrite,
}: {
  /** null = 還在讀 */
  items: MailItem[] | null;
  status: Status;
  onBack: () => void;
  onOpen: (item: MailItem) => void;
  onRetry?: () => void;
  onTerminal?: () => void;
  /** 寫信；沒給（網頁版、品牌關掉發文）就不顯示 */
  onWrite?: () => void;
}) {
  const sorted = items ? [...items].sort((a, b) => b.number - a.number) : [];
  return (
    <div className="screen">
      <header className="top">
        <Row gap={2}>
          <button className="icon-btn" aria-label="返回看板選擇" onClick={onBack}>
            <IconBack />
          </button>
          <Grow>
            <Text lines={1} size="l" bold>
              信箱
            </Text>
          </Grow>
          {onWrite && (
            <button className="pill" onClick={onWrite}>
              <Text lines={1} size="s" bold>
                寫信
              </Text>
            </button>
          )}
        </Row>
      </header>
      <Notice status={status} onRetry={onRetry} onTerminal={onTerminal} />
      <main className="feed">
        {items && items.length === 0 && (
          <div className="form">
            <Text lines="all" tone="muted">
              信箱是空的。
            </Text>
          </div>
        )}
        {sorted.map((m) => (
          <Item key={m.number} item={m} onOpen={() => onOpen(m)} />
        ))}
      </main>
    </div>
  );
}

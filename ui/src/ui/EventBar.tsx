// 畫面最下方的通知：別人丟來的水球、「你有新信件」。最新的在最下面，每則都可以關掉。
// 水球在核心收到時就已經按鍵關掉（PTT 會等一個鍵），這裡只是給人看。
import { Grow, Row, Stack, Text } from "./layout";

export type EventNotice = { id: number; kind: "ball" | "mail"; from?: string; text: string };

export default function EventBar({
  notices,
  onClose,
  onOpenMail,
}: {
  notices: EventNotice[];
  onClose: (id: number) => void;
  onOpenMail?: () => void;
}) {
  if (notices.length === 0) return null;
  // 最多顯示最近三則
  const shown = notices.slice(-3);
  return (
    <div className="event-bar" role="status" aria-live="polite">
      <Stack gap={2}>
        {shown.map((n) => (
          <div key={n.id} className="event-item">
            <Row gap={2}>
              <Grow>
                {/* 水球最多兩行；新信的字很短，讓它換行不截斷 */}
                <Text lines={n.kind === "ball" ? 2 : "all"} size="s">
                  {n.kind === "ball" ? `★${n.from}：${n.text}` : n.text}
                </Text>
              </Grow>
              {n.kind === "mail" && onOpenMail && (
                <button className="pill" onClick={onOpenMail}>
                  <Text lines={1} size="s" bold>
                    看信
                  </Text>
                </button>
              )}
              <button className="icon-btn" aria-label="關掉這則通知" onClick={() => onClose(n.id)}>
                <Text lines={1} size="s">
                  ✕
                </Text>
              </button>
            </Row>
          </div>
        ))}
      </Stack>
    </div>
  );
}

// 狀態列：載入中、更新中、錯誤（可重試、可看終端機畫面）。放在畫面頂部標題下方。
import { Flow, Stack, Text } from "./layout";

export type Status = { kind: "idle" } | { kind: "loading"; text: string } | { kind: "error"; text: string };

export default function Notice({ status, onRetry, onTerminal }: { status: Status; onRetry?: () => void; onTerminal?: () => void }) {
  if (status.kind === "idle") return null;
  if (status.kind === "loading") {
    return (
      <div className="notice" role="status">
        <Text lines={1} size="s" tone="muted">
          {status.text}
        </Text>
      </div>
    );
  }
  return (
    <div className="notice notice-error" role="alert">
      <Stack gap={2}>
        <Text lines="all" size="s">
          {status.text}
        </Text>
        <Flow>
          {onRetry && (
            <button className="link" onClick={onRetry}>
              <Text lines={1} size="s" tone="accent" bold>
                重試
              </Text>
            </button>
          )}
          {onTerminal && (
            <button className="link" onClick={onTerminal}>
              <Text lines={1} size="s" tone="accent" bold>
                看終端機畫面
              </Text>
            </button>
          )}
        </Flow>
      </Stack>
    </div>
  );
}

// 終端機畫面：直接操作 PTT。App 認不得畫面、或要用 App 還沒有的功能時用。
// 照核心給的格子畫：每列 80 欄，中文固定佔 2 欄（不靠字型寬度），一定對齊；顏色照 PTT。
// 螢幕不夠寬時整塊左右捲動（只有這一塊會捲，整頁不會）。
// 輸入：點一下畫面後可直接用實體鍵盤；中文和手機用下面的輸入框（Enter 連同文字一起送出）與按鍵列。
// 按鍵排隊依序送出（核心兩次送鍵至少間隔 250ms），送出中按的鍵會合併到下一次。
import { useEffect, useRef, useState } from "react";
import { Flow, Grow, Row, Stack, Text } from "../ui/layout";
import { IconBack } from "../ui/icons";
import type { Cell } from "../types";
import { KEY_BAR, keyToBytes } from "../data/keys";
import { errorText } from "../data/errors";

export type TermView = { rows: Cell[][]; cursor: [number, number] };

function cellClass(c: Cell, cur: boolean) {
  const rev = c.r !== cur;
  const fg = rev ? c.bg : c.fg;
  const bg = rev ? c.fg : c.bg;
  return `f${fg}${c.b ? " hi" : ""} b${bg}${c.w === 2 ? " w2" : ""}`;
}

/** 游標在第幾格（寬字佔一格、兩欄） */
function cursorIndex(row: Cell[], col: number) {
  let x = 0;
  for (let i = 0; i < row.length; i++) {
    if (col < x + row[i].w) return i;
    x += row[i].w;
  }
  return -1;
}

export default function TerminalScreen({
  view,
  onKeys,
  onPoll,
  onBack,
  subscribe,
}: {
  view: TermView;
  /** 送鍵，回傳新畫面 */
  onKeys: (keys: string) => Promise<TermView>;
  /** 不送鍵，只取新畫面（PTT 主動送來的，例如水球） */
  onPoll: () => Promise<TermView>;
  onBack: () => void;
  /** App 外殼會主動推新畫面時給：訂閱、回傳取消訂閱。沒給就每 2 秒輪詢一次 */
  subscribe?: (onScreen: (v: TermView) => void) => () => void;
}) {
  const [screen, setScreen] = useState(view);
  const [text, setText] = useState("");
  const [error, setError] = useState("");
  const queue = useRef("");
  const busy = useRef(false);

  const flush = async () => {
    if (busy.current || !queue.current) return;
    busy.current = true;
    const keys = queue.current;
    queue.current = "";
    try {
      setScreen(await onKeys(keys));
      setError("");
    } catch (e) {
      setError(errorText(e));
    } finally {
      busy.current = false;
      if (queue.current) void flush();
    }
  };
  const send = (keys: string) => {
    queue.current += keys;
    void flush();
  };

  // PTT 主動送來的東西（水球、即時推文）：App 外殼會推就用推的，不然每 2 秒輪詢
  useEffect(() => {
    if (subscribe) {
      return subscribe((v) => {
        if (!busy.current) setScreen(v);
      });
    }
    const t = setInterval(() => {
      if (busy.current) return;
      busy.current = true;
      onPoll()
        .then(setScreen, () => {})
        .finally(() => {
          busy.current = false;
          if (queue.current) void flush();
        });
    }, 2000);
    return () => clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const [cr, cc] = screen.cursor;
  return (
    <div className="screen">
      <header className="top">
        <Row gap={2}>
          <button className="icon-btn" aria-label="回到 App" onClick={onBack}>
            <IconBack />
          </button>
          <Grow>
            <Text lines={1} bold>
              終端機
            </Text>
          </Grow>
        </Row>
      </header>
      <main className="feed">
        <div className="term-scroll">
          <div
            className="term"
            tabIndex={0}
            role="application"
            aria-label="PTT 畫面，可直接按鍵操作"
            onKeyDown={(e) => {
              const k = keyToBytes(e);
              if (k === null) return;
              e.preventDefault();
              send(k);
            }}
            onPaste={(e) => {
              e.preventDefault();
              send(e.clipboardData.getData("text").replace(/\r?\n/g, "\r"));
            }}
          >
            {screen.rows.map((row, i) => {
              const at = i === cr ? cursorIndex(row, cc) : -1;
              return (
                <div className="term-row" key={i}>
                  {row.map((c, j) => (
                    <span key={j} className={cellClass(c, j === at)}>
                      {c.c}
                    </span>
                  ))}
                </div>
              );
            })}
          </div>
        </div>
        <div className="form">
          <Stack gap={3}>
            {error && (
              <Text lines="all" size="s" tone="accent">
                {error}
              </Text>
            )}
            <Flow>
              {KEY_BAR.map((k) => (
                <button key={k.label} className="pill" aria-label={k.aria} onClick={() => send(k.keys)}>
                  <Text lines={1} size="s">
                    {k.label}
                  </Text>
                </button>
              ))}
            </Flow>
            <input
              className="push-input"
              value={text}
              placeholder="打字後按 Enter（文字和 Enter 一起送出）"
              aria-label="送給 PTT 的文字"
              onChange={(e) => setText(e.target.value)}
              onKeyDown={(e) => {
                // 輸入法選字中的 Enter 不算
                if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
                e.preventDefault();
                send(text + "\r");
                setText("");
              }}
            />
            <Text lines="all" size="s" tone="muted">
              這裡按的鍵會直接送到 PTT，和用一般終端機一樣（發文、推文也會真的送出）。回到 App 前，請先回到主選單或看板的文章列表。
            </Text>
          </Stack>
        </div>
      </main>
    </div>
  );
}

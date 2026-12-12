// 看板：輸入看板名稱前往，下面是最近看過的看板（存在這台裝置）。
import { useState } from "react";
import { End, Grow, Row, Stack, Text } from "../ui/layout";
import type { BoardRow } from "../types";

const KEY = "recent-boards";

export function recentBoards(): string[] {
  try {
    return JSON.parse(localStorage.getItem(KEY) || "[]");
  } catch {
    return [];
  }
}

export function rememberBoard(board: string) {
  try {
    const list = [board, ...recentBoards().filter((b) => b.toLowerCase() !== board.toLowerCase())].slice(0, 20);
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch {
    /* 無法存就算了：只是方便用 */
  }
}

export type Favorites = { rows: BoardRow[]; loading: boolean; error: string };

export default function BoardsScreen({
  site,
  onOpen,
  onLogout,
  favorites,
  onRefreshFavorites,
  onMail,
  onTermPtt,
}: {
  /** 網頁版（唯讀）：要推文、發文時改用 PTT 官方網頁版 */
  onTermPtt?: () => void;
  /** 打開信箱；網頁版（沒登入）沒有 */
  onMail?: () => void;
  site: string;
  onOpen: (board: string) => void;
  onLogout: () => void;
  /** 我的最愛；網頁版（沒登入）沒有 */
  favorites?: Favorites;
  onRefreshFavorites?: () => void;
}) {
  const [name, setName] = useState("");
  const recent = recentBoards();
  const go = () => {
    const b = name.trim();
    if (/^[A-Za-z0-9_-]+$/.test(b)) onOpen(b);
  };
  return (
    <div className="screen">
      <header className="top">
        <Row gap={2}>
          <Grow>
            <Text lines={1} size="l" bold>
              看板
            </Text>
          </Grow>
          {onMail && (
            <button className="link" onClick={onMail}>
              <Text lines={1} size="s" tone="muted">
                信箱
              </Text>
            </button>
          )}
          <button className="link" onClick={onLogout}>
            <Text lines={1} size="s" tone="muted">
              {site === "web" ? "返回登入" : `登出 ${site}`}
            </Text>
          </button>
        </Row>
      </header>
      <main className="feed form">
        <Stack gap={4}>
          <label className="field">
            <Text lines={1} size="s" tone="muted">
              看板名稱（英文）
            </Text>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && go()}
              placeholder="例如 Test"
              autoCapitalize="off"
              spellCheck={false}
            />
          </label>
          <button className="btn" onClick={go} disabled={!/^[A-Za-z0-9_-]+$/.test(name.trim())}>
            <Text lines={1} bold>
              前往
            </Text>
          </button>
          {onTermPtt && (
            <button className="link" onClick={onTermPtt}>
              <Text lines="all" size="s" tone="muted">
                這裡只能閱讀。要推文、發文，請用 PTT 官方網頁版 term.ptt.cc
              </Text>
            </button>
          )}
          {favorites && (
            <Stack gap={1}>
              <Row gap={2}>
                <Grow>
                  <Text lines={1} size="s" tone="muted" bold>
                    我的最愛
                  </Text>
                </Grow>
                <End>
                  <button className="link" onClick={onRefreshFavorites} disabled={favorites.loading}>
                    <Text lines={1} size="s" tone="muted">
                      {favorites.loading ? "更新中…" : "重新整理"}
                    </Text>
                  </button>
                </End>
              </Row>
              {favorites.error && (
                <Text lines="all" size="s" tone="accent">
                  {favorites.error}
                </Text>
              )}
              {favorites.rows.map((b) => (
                <button key={b.name} className="row-btn" onClick={() => onOpen(b.name)}>
                  <Stack gap={0}>
                    <Row gap={2}>
                      <Grow>
                        <Text lines={1} bold>
                          {b.name}
                        </Text>
                      </Grow>
                      {b.unread && (
                        <End>
                          <span className="chip">
                            <Text lines={1} size="s">
                              有新文章
                            </Text>
                          </span>
                        </End>
                      )}
                    </Row>
                    <Text lines={1} size="s" tone="muted">
                      {b.title.replace(/^[◎Σ]/, "")}
                    </Text>
                  </Stack>
                </button>
              ))}
            </Stack>
          )}
          {recent.length > 0 && (
            <Stack gap={1}>
              <Text lines={1} size="s" tone="muted" bold>
                最近看過
              </Text>
              {recent.map((b) => (
                <button key={b} className="row-btn" onClick={() => onOpen(b)}>
                  <Text lines={1}>{b}</Text>
                </button>
              ))}
            </Stack>
          )}
        </Stack>
      </main>
    </div>
  );
}

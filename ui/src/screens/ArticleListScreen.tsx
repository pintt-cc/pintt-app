// 文章列表：單欄動態牆。每則：作者 · 日期（可縮）＋置底／推文數（不縮），下面是最多兩行的標題。
import { End, Grow, Row, Stack, Text } from "../ui/layout";
import { IconBack, IconCompose, IconSearch } from "../ui/icons";
import Notice, { type Status } from "../ui/Notice";
import type { ArticleList, ListItem } from "../types";

/** 最多畫幾則（Telegram Web A 的做法：元件數有上限）；往前翻會一直累加，超過就不再畫更舊的 */
const SLICE = 300;

function Net({ net }: { net: number }) {
  if (net === 0) return null;
  if (net >= 100) return <Text lines={1} size="s" tone="accent" bold>爆</Text>;
  if (net < 0) return <Text lines={1} size="s" tone="down">{net <= -100 ? "XX" : `X${Math.ceil(-net / 10)}`}</Text>;
  return <Text lines={1} size="s" tone="up" bold>{net}</Text>;
}

/** 列表的一篇（搜尋結果也用） */
export function Item({ item, onOpen }: { item: ListItem; onOpen?: () => void }) {
  const reply = item.kind === "R:";
  return (
    <article className="item" data-item role="button" tabIndex={0} onClick={onOpen} onKeyDown={(e) => e.key === "Enter" && onOpen?.()}>
      <Stack gap={1}>
        {/* 只有作者可以縮：ID 很長時日期仍然看得到 */}
        <Row gap={1}>
          <Grow fill={false}>
            <Text lines={1} size="s" tone="muted">
              {item.author}
            </Text>
          </Grow>
          <Text lines={1} size="s" tone="muted">
            · {item.date}
            {reply ? " · 回文" : item.kind === "轉" ? " · 轉錄" : ""}
          </Text>
          <End>
            {item.pinned && <span className="chip">置底</span>}
            <Net net={item.net} />
          </End>
        </Row>
        <Text lines={2} bold>
          {item.title || "（無標題）"}
        </Text>
      </Stack>
    </article>
  );
}

export default function ArticleListScreen({
  list,
  status,
  onBack,
  onOpen,
  onRetry,
  onTerminal,
  onOlder,
  olderBusy = false,
  onPost,
  onSearch,
}: {
  list: ArticleList | null;
  status: Status;
  onBack?: () => void;
  onOpen?: (item: ListItem) => void;
  onRetry?: () => void;
  onTerminal?: () => void;
  /** 發文；網頁版或關掉發文功能時不給 */
  onPost?: () => void;
  /** 看板內搜尋；網頁版不給 */
  onSearch?: () => void;
  /** 載入更早的文章；沒有更早的就不給 */
  onOlder?: () => void;
  olderBusy?: boolean;
}) {
  // 置底文章在最上面，一般文章新的在上
  const items = list
    ? [...list.items.filter((i) => i.pinned), ...list.items.filter((i) => !i.pinned).sort((a, b) => (b.number ?? 0) - (a.number ?? 0))].slice(0, SLICE)
    : [];
  return (
    <div className="screen">
      <header className="top">
        <Row gap={2}>
          <button className="icon-btn" aria-label="返回看板選擇" onClick={onBack}>
            <IconBack />
          </button>
          <Grow>
            <Text lines={1} size="l" bold>
              {list?.board ?? ""}
            </Text>
          </Grow>
          {onSearch && (
            <button className="icon-btn" aria-label="在這個看板搜尋" title="搜尋" onClick={onSearch}>
              <IconSearch />
            </button>
          )}
          {onPost && (
            <button className="icon-btn" aria-label="發文" title="發文" onClick={onPost}>
              <IconCompose />
            </button>
          )}
        </Row>
      </header>
      <Notice status={status} onRetry={onRetry} onTerminal={onTerminal} />
      <main className="feed">
        {items.map((i) => (
          <Item key={i.pinned ? `p-${i.title}` : i.number} item={i} onOpen={() => onOpen?.(i)} />
        ))}
        {onOlder && items.length > 0 && items.length < SLICE && (
          <button className="more" onClick={onOlder} disabled={olderBusy}>
            <Text lines={1} size="s">
              {olderBusy ? "載入中…" : "載入更早的文章"}
            </Text>
          </button>
        )}
      </main>
    </div>
  );
}

// 版面積木。整個介面只用這幾種排法，規則見 docs/ui.md。
import { Children, isValidElement, type CSSProperties, type ReactNode } from "react";

type Gap = 0 | 1 | 2 | 3 | 4 | 6;
const gapVar = (g: Gap) => `var(--s${g})`;

/** 直向排列 */
export function Stack({ gap = 2, children, className }: { gap?: Gap; children: ReactNode; className?: string }) {
  return (
    <div className={`l-stack${className ? " " + className : ""}`} style={{ gap: gapVar(gap) }}>
      {children}
    </div>
  );
}

/**
 * Row 裡唯一可以縮的那格。fill = false：空間不夠時縮，但不撐滿剩餘空間
 * （例如作者 ID 後面緊接著日期）。
 */
export function Grow({ children, fill = true }: { children: ReactNode; fill?: boolean }) {
  return <div className={fill ? "l-grow" : "l-grow l-nofill"}>{children}</div>;
}

/** Row 裡從這格開始靠右（例如推文數、按鈕）；不縮、不換行 */
export function End({ children }: { children: ReactNode }) {
  return <div className="l-end">{children}</div>;
}

/**
 * 橫向排列：一定要有、而且只能有一個 Grow。其他子元件不縮、不換行。
 * 規則不符時在元素上標 data-row-error（爆版檢查會抓到）並在主控台報錯。
 * top = 子元件靠上對齊（例如左邊圖示、右邊多行內容）
 */
export function Row({ gap = 2, top = false, children, className }: { gap?: Gap; top?: boolean; children: ReactNode; className?: string }) {
  const grows = Children.toArray(children).filter((c) => isValidElement(c) && c.type === Grow).length;
  const bad = grows !== 1;
  if (bad && import.meta.env.DEV) {
    console.error(`Row 需要剛好一個 Grow，現在有 ${grows} 個`);
  }
  return (
    <div className={`l-row${top ? " l-top" : ""}${className ? " " + className : ""}`} style={{ gap: gapVar(gap) }} data-row-error={bad ? grows : undefined}>
      {children}
    </div>
  );
}

/**
 * 一排資訊標籤（例如帳號、時間、樓層）：空間不夠時整個標籤換到下一行，不會被切開、不會超出邊界。
 * 每個標籤自己是一行（超過整行寬才截斷）。
 */
export function Flow({ gap = 2, children }: { gap?: Gap; children: ReactNode }) {
  return (
    <div className="l-flow" style={{ columnGap: gapVar(gap) }}>
      {children}
    </div>
  );
}

/** 平分寬度：每格一樣寬，每格都可以縮 */
export function Split({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={`l-split${className ? " " + className : ""}`}>{children}</div>;
}

type Size = "s" | "m" | "l";
type Tone = "normal" | "muted" | "accent" | "up" | "down";

/** 所有文字都用它；lines = 最多幾行，超過截斷。"all" = 不限行數，只用在閱讀內容（內文、推文、文章標題） */
export function Text({
  lines,
  size = "m",
  tone = "normal",
  bold = false,
  children,
  style,
}: {
  lines: 1 | 2 | "all";
  size?: Size;
  tone?: Tone;
  bold?: boolean;
  children: ReactNode;
  style?: CSSProperties;
}) {
  return (
    <span className={`t t-${size} tone-${tone}${bold ? " t-bold" : ""}`} data-lines={lines} style={style}>
      {children}
    </span>
  );
}

// 故意寫壞的畫面：爆版檢查必須在這頁抓到每一種問題，否則代表檢查程式本身失效。
// 只在 ?selftest=1 時出現，不是給使用者看的。
import { Grow, Row, Text } from "../ui/layout";

export default function SelfTest() {
  return (
    <div className="screen" data-item>
      {/* 兩個 Grow → Row 規則錯誤 */}
      <Row>
        <Grow>
          <Text lines={1}>a</Text>
        </Grow>
        <Grow>
          <Text lines={1}>b</Text>
        </Grow>
      </Row>
      {/* 不縮的子元件太長 → 超出邊界、整頁橫向捲軸 */}
      <Row>
        <Grow>
          <Text lines={1}>x</Text>
        </Grow>
        <Text lines={1}>{"很長的固定文字".repeat(20)}</Text>
      </Row>
      {/* Grow 裡放一個不肯縮的寬元素 → 內容被裁切 */}
      <Row>
        <Grow>
          <div style={{ width: "2000px" }}>寬元素</div>
        </Grow>
        <Text lines={1}>y</Text>
      </Row>
      {/* 太小的按鈕 → 點擊目標太小 */}
      <button style={{ width: "12px", height: "12px", padding: 0 }} aria-label="太小的按鈕" />
      {/* 標了一行卻被改成可以換行 → 超過行數 */}
      <Text lines={1} style={{ whiteSpace: "normal" }}>
        {"這段文字會換行".repeat(20)}
      </Text>
    </div>
  );
}

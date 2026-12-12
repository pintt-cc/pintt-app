// App 外殼回傳的錯誤是 { kind, message }：kind 是固定的英文種類（見 Rust 的 ptt_core::session::Error::kind），
// message 是給人看的說明。介面依 kind 決定怎麼顯示，不比對字串。
export type AppError = { kind: string; message: string };

function isAppError(e: unknown): e is AppError {
  return typeof e === "object" && e !== null && "message" in e && typeof (e as { message: unknown }).message === "string";
}

/** 給人看的錯誤說明 */
export function errorText(e: unknown): string {
  return isAppError(e) ? e.message : String(e);
}

/** 錯誤的種類；不是 App 外殼的錯誤就是 "other" */
export function errorKind(e: unknown): string {
  return isAppError(e) && typeof e.kind === "string" ? e.kind : "other";
}

/** 這種錯誤值得給「重試」：網路或 PTT 暫時的狀況，不是內容或權限的問題 */
export function retryable(e: unknown): boolean {
  return ["timeout", "closed", "connect", "unreachable", "overloaded"].includes(errorKind(e));
}

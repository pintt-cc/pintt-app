// 登入：選站台、帳號、密碼；需要時再輸入兩步驟驗證碼。密碼只存在系統鑰匙圈（勾選「記住」時）。
import { useEffect, useState } from "react";
import { Stack, Text } from "../ui/layout";
import { api, type Site } from "../data/source";
import { errorText } from "../data/errors";

export default function LoginScreen({ onDone, allowWeb = true }: { onDone: (site: Site) => void; allowWeb?: boolean }) {
  const [site, setSite] = useState<Site>("ptt2.cc");
  const [user, setUser] = useState("");
  const [pass, setPass] = useState("");
  const [savedUser, setSavedUser] = useState<string | null>(null);
  const [remember, setRemember] = useState(true);
  /** 手機版暫時不能記住密碼（還沒接 Android Keystore／iOS 鑰匙圈） */
  const [canRemember, setCanRemember] = useState(true);
  useEffect(() => {
    void api.canRemember().then((ok) => {
      setCanRemember(ok);
      if (!ok) setRemember(false);
    });
  }, []);
  const [kick, setKick] = useState(false);
  const [otp, setOtp] = useState<string | null>(new URLSearchParams(location.search).get("otp") ? "" : null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    api.savedAccount(site).then((u) => {
      setSavedUser(u);
      if (u) setUser(u);
    });
  }, [site]);

  const submit = async () => {
    setBusy(true);
    setError("");
    try {
      if (otp !== null) {
        await api.submitOtp(otp.trim());
        onDone(site);
        return;
      }
      // 密碼留空：用記住的密碼
      const r = await api.login(site, user.trim(), pass, kick, remember);
      if (r === "need_otp") setOtp("");
      else onDone(site);
    } catch (e) {
      setError(errorText(e));
      setOtp(null);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="screen">
      <header className="top">
        <Text lines={1} size="l" bold>
          登入
        </Text>
      </header>
      <main className="feed form">
        <Stack gap={4}>
          {otp === null ? (
            <>
              <label className="field">
                <Text lines={1} size="s" tone="muted">
                  站台
                </Text>
                <select value={site} onChange={(e) => setSite(e.target.value as Site)} disabled={busy}>
                  <option value="ptt.cc">PTT</option>
                  <option value="ptt2.cc">PTT2</option>
                </select>
              </label>
              <label className="field">
                <Text lines={1} size="s" tone="muted">
                  帳號
                </Text>
                <input value={user} onChange={(e) => setUser(e.target.value)} autoComplete="username" autoCapitalize="off" spellCheck={false} disabled={busy} />
              </label>
              <label className="field">
                <Text lines={1} size="s" tone="muted">
                  {savedUser && savedUser === user ? "密碼（留空使用記住的密碼）" : "密碼"}
                </Text>
                <input type="password" value={pass} onChange={(e) => setPass(e.target.value)} autoComplete="current-password" disabled={busy} />
              </label>
              {canRemember && (
                <label className="check">
                  <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
                  <Text lines="all" size="s">
                    記住帳號密碼（只存在這台裝置的系統鑰匙圈）
                  </Text>
                </label>
              )}
              <label className="check">
                <input type="checkbox" checked={kick} onChange={(e) => setKick(e.target.checked)} />
                <Text lines="all" size="s">
                  如果在別處登入中，踢掉其他連線
                </Text>
              </label>
            </>
          ) : (
            <label className="field">
              <Text lines="all" size="s" tone="muted">
                兩步驟驗證碼
              </Text>
              <input value={otp} onChange={(e) => setOtp(e.target.value)} inputMode="numeric" autoComplete="one-time-code" autoFocus disabled={busy} />
            </label>
          )}
          {error && (
            <div className="notice notice-error" role="alert">
              <Text lines="all" size="s">
                {error}
              </Text>
            </div>
          )}
          <button className="btn" onClick={submit} disabled={busy || (otp === null ? !user.trim() : !otp.trim())}>
            <Text lines={1} bold>
              {busy ? "連線中…" : otp === null ? "登入" : "送出驗證碼"}
            </Text>
          </button>
          <Text lines="all" size="s" tone="muted">
            登入只試一次；密碼錯誤或 PTT 拒絕時會停下來，不會自動重試，避免帳號被鎖。
          </Text>
          {otp === null && (
            <button className="link" onClick={() => void api.openTermPtt()}>
              <Text lines="all" size="s" tone="muted">
                連不上（學校、公司網路常擋 SSH）？改用 PTT 官方網頁版 term.ptt.cc
              </Text>
            </button>
          )}
          {otp === null && allowWeb && (
            <button className="btn btn-quiet" onClick={() => onDone("web")} disabled={busy}>
              <Text lines={1} bold>
                不登入，瀏覽 ptt.cc（唯讀）
              </Text>
            </button>
          )}
        </Stack>
      </main>
    </div>
  );
}

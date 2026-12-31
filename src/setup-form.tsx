// The setup card of a new installation (spec/20 §4.1.1, R-20.43 to R-20.53; docs/BUGS.md B-no-way-to-enter-the-platform-key):
// shown in Lumi's panel when Lumi is not ready, and by `/setup`. Every word on it is fixed here: there is no AI until the key is
// stored, so nothing before it is produced by a model. The key is pasted into a password box, never into the chat; the box goes
// straight to the Rust side (`lumi_platform_setup`, `src-tauri/src/platform_setup.rs`), which checks it with the platform (no model,
// no charge) and stores it in the Windows Credential Manager only when the platform accepts it. The box is emptied after every try.
// The text follows Sounding's card (`ui/src/LumiChat.tsx`), which the operator pointed to on 2026-12-11.
import { useEffect, useRef, useState, type ReactElement } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { hostLocale } from "./host-texts";
import { cardOpens, useOneCard } from "./one-card";
import { SETUP } from "./setup-texts";

const OPEN = "casement-setup-form";
/** Sent when the key is stored, so the panel is mounted again and reads its new status. */
export const READY = "casement-lumi-ready";

type Result = "stored" | "rejected" | "malformed" | "unreachable" | "store_failed";

/** Opens the card; called by `/setup`. */
export function openPlatformSetup(): void {
  window.dispatchEvent(new Event(OPEN));
}

export function PlatformSetup() {
  const t = SETUP[hostLocale()];
  const [open, setOpen] = useState(false);
  const [missing, setMissing] = useState<("absent" | "unreadable" | "noRoute" | "statusUnread")[]>([]);
  const [info, setInfo] = useState("");
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLInputElement>(null);

  const readStatus = async (): Promise<typeof missing> => {
    const s = await invoke<{ credential: "present" | "absent" | "unreadable"; route: string | null }>("lumi_platform_status");
    return [
      ...(s.credential === "present" ? [] : [s.credential]),
      ...(s.route ? [] : s.credential === "present" ? ["noRoute" as const] : []),
    ];
  };

  useOneCard("setup", () => { if (box.current) box.current.value = ""; setOpen(false); });

  // At start: the card opens by itself while Lumi is not ready.
  useEffect(() => {
    void readStatus().then((m) => { setMissing(m); if (m.length > 0) { cardOpens("setup"); setOpen(true); } }, () => undefined);
    const on = () => { cardOpens("setup"); setInfo(""); setOpen(true); void readStatus().then(setMissing, () => undefined); };
    window.addEventListener(OPEN, on);
    return () => window.removeEventListener(OPEN, on);
  }, []);
  useEffect(() => { if (open) box.current?.focus(); }, [open]);
  // A message must not push the buttons out of sight (seen on 2026-12-11 on another machine): the whole card is brought into view.
  const card = useRef<HTMLFormElement>(null);
  useEffect(() => { card.current?.scrollIntoView({ block: "end" }); }, [info, open]);

  const list = document.querySelector(".lumi-messages");
  const place = (node: ReactElement) => (list ? createPortal(node, list) : node);
  if (!open) return null;

  const submit = async () => {
    const field = box.current;
    if (!field || busy) return;
    const key = field.value;
    field.value = "";
    setBusy(true);
    setInfo(t.checkingLong);
    try {
      const result = await invoke<Result>("lumi_platform_setup", { key });
      if (result === "stored") {
        const left = await readStatus().catch((): typeof missing => ["statusUnread"]);
        setMissing(left);
        if (left.length === 0) {
          setInfo("");
          setOpen(false);
          window.dispatchEvent(new Event(READY));
        } else {
          setInfo(t.saved);
        }
      } else {
        setInfo(t.said[result]);
      }
    } catch {
      setInfo(t.said.unreachable);
    } finally {
      field.value = "";
      setBusy(false);
    }
  };

  return place(
    <form ref={card} className="lumi-msg lumi-msg--lumi vault-login" autoComplete="off" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
      <span className="lumi-local__mark">{t.mark}</span>
      <div className="vault-login__title">{missing.length > 0 ? t.needs : t.title}</div>
      {missing.length > 0 && <ul className="vault-login__note">{missing.map((m) => <li key={m}>{t[m]}</li>)}</ul>}
      <div className="vault-login__note">{t.whence}</div>
      <div className="vault-login__note">{t.check}</div>
      <label>{t.title} <input ref={box} className="vault-login__field" type="password" autoComplete="off" autoCapitalize="none" spellCheck={false} disabled={busy} /></label>
      <div className="vault-login__buttons">
        <button type="button" className="lumi-btn" onClick={() => { if (box.current) box.current.value = ""; setOpen(false); }} disabled={busy}>{t.close}</button>
        <button type="submit" className="lumi-btn lumi-btn--accent" disabled={busy}>{busy ? t.checking : t.save}</button>
      </div>
      {info && <div className="vault-login__info" role="status">{info}</div>}
    </form>,
  );
}

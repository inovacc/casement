// The setup card of a new installation (spec/20 §4.1.1, R-20.43 to R-20.53; docs/BUGS.md B-no-way-to-enter-the-platform-key):
// shown in Lumi's panel when Lumi is not ready, and by `/setup`. Every word on it is fixed here: there is no AI until the key is
// stored, so nothing before it is produced by a model. The key is pasted into a password box, never into the chat; the box goes
// straight to the Rust side (`lumi_platform_setup`, `src-tauri/src/platform_setup.rs`), which checks it with the platform (no model,
// no charge) and stores it in the Windows Credential Manager only when the platform accepts it. The box is emptied after every try.
// The text follows Sounding's card (`ui/src/LumiChat.tsx`), which the operator pointed to on 2026-12-11.
import { useEffect, useRef, useState, type ReactElement } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";

const OPEN = "casement-setup-form";
/** Sent when the key is stored, so the panel is mounted again and reads its new status. */
export const READY = "casement-lumi-ready";

type Result = "stored" | "rejected" | "malformed" | "unreachable" | "store_failed";

const SAID: Record<Exclude<Result, "stored">, string> = {
  rejected: "The platform refused this key. Check that you copied all of it, or create a new one, and paste it again.",
  malformed: "This is not a key: it is empty, too long, or has a space inside. Copy it again and paste it here.",
  unreachable: "The platform could not be reached, so the key was not checked and was not saved. Check the network and try again.",
  store_failed: "The platform accepted the key, but Windows did not save it in the Credential Manager. Try again.",
};

/** Opens the card; called by `/setup`. */
export function openPlatformSetup(): void {
  window.dispatchEvent(new Event(OPEN));
}

export function PlatformSetup() {
  const [open, setOpen] = useState(false);
  const [missing, setMissing] = useState<string[]>([]);
  const [info, setInfo] = useState("");
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLInputElement>(null);

  const readStatus = async (): Promise<string[]> => {
    const s = await invoke<{ credential: "present" | "absent" | "unreadable"; route: string | null }>("lumi_platform_status");
    return [
      ...(s.credential === "present" ? [] : [s.credential === "unreadable" ? "The platform key stored on this computer cannot be read." : "No platform key is stored on this computer."]),
      ...(s.route ? [] : s.credential === "present" ? ["The platform lists no route this key may use."] : []),
    ];
  };

  // At start: the card opens by itself while Lumi is not ready.
  useEffect(() => {
    void readStatus().then((m) => { setMissing(m); if (m.length > 0) setOpen(true); }, () => undefined);
    const on = () => { setInfo(""); setOpen(true); void readStatus().then(setMissing, () => undefined); };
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
    setInfo("Checking the key with the platform…");
    try {
      const result = await invoke<Result>("lumi_platform_setup", { key });
      if (result === "stored") {
        const left = await readStatus().catch(() => ["The status could not be read."]);
        setMissing(left);
        if (left.length === 0) {
          setInfo("");
          setOpen(false);
          window.dispatchEvent(new Event(READY));
        } else {
          setInfo("The key was saved.");
        }
      } else {
        setInfo(SAID[result]);
      }
    } catch {
      setInfo(SAID.unreachable);
    } finally {
      field.value = "";
      setBusy(false);
    }
  };

  return place(
    <form ref={card} className="lumi-msg lumi-msg--lumi vault-login" autoComplete="off" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
      <span className="lumi-local__mark">From the app, not from the AI</span>
      <div className="vault-login__title">{missing.length > 0 ? "Lumi needs a platform key" : "Platform key"}</div>
      {missing.length > 0 && <ul className="vault-login__note">{missing.map((m) => <li key={m}>{m}</li>)}</ul>}
      <div className="vault-login__note">
        The key comes from the InovaCC platform console, under “AI services”: create a service (or open yours), turn on “Chat” and
        “Knowledge”, and copy the key when it is shown; it is shown only once. Then paste it below with Ctrl+V.
      </div>
      <div className="vault-login__note">
        Checking it sends one request with no model and no message. The key is saved in the Windows Credential Manager only when the
        platform accepts it, and it is never sent to Lumi, the chat or a log.
      </div>
      <label>Platform key <input ref={box} className="vault-login__field" type="password" autoComplete="off" autoCapitalize="none" spellCheck={false} disabled={busy} /></label>
      <div className="vault-login__buttons">
        <button type="button" className="lumi-btn" onClick={() => { if (box.current) box.current.value = ""; setOpen(false); }} disabled={busy}>Close</button>
        <button type="submit" className="lumi-btn lumi-btn--accent" disabled={busy}>{busy ? "Checking…" : "Check and save"}</button>
      </div>
      {info && <div className="vault-login__info" role="status">{info}</div>}
    </form>,
  );
}

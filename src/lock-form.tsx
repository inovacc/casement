// The PIN forms inside Lumi's panel (docs/BACKLOG.md B-111, slice S3; operator, 2026-12-04: forms are inline in the chat). A PIN is
// never part of a Lumi command's text, which the conversation and the command history would keep: `/lock pin`, `/lock pin off`,
// `/lock off <app>` and `/lock unlock <app>` open this card, the person types the PIN in password boxes, and the boxes go straight
// to the Rust side (`lock_set_pin`, `lock_clear_pin`, `lock_off`, `lock_unlock` in `src-tauri/src/lock.rs`). The card answers only
// "Done: …" or the error words, empties its boxes after every try, and is the same shape as the vault's form (`vault-login.tsx`).
import { useEffect, useRef, useState, type ReactElement } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { inWords } from "./errors";
import { cardOpens, useOneCard } from "./one-card";

const OPEN = "casement-lock-form";

/** What the card is asked for: the PIN of the lock, or the PIN that takes one account's lock off or opens it. */
export type LockAsk =
  | { mode: "pin" }
  | { mode: "clear" }
  | { mode: "off" | "unlock"; application: string; label: string; account?: string };

/** Opens the card; called by the `/lock` command. */
export function openLockForm(ask: LockAsk): void {
  window.dispatchEvent(new CustomEvent<LockAsk>(OPEN, { detail: ask }));
}

const TITLES: Record<LockAsk["mode"], string> = {
  pin: "Lock: set or change the PIN",
  clear: "Lock: remove the PIN",
  off: "Lock: take the lock off",
  unlock: "Lock: unlock for this run",
};

export function LockForm() {
  const [asked, setAsked] = useState<LockAsk | null>(null);
  const [info, setInfo] = useState("");
  const [busy, setBusy] = useState(false);
  const [hasPin, setHasPin] = useState(false);
  const current = useRef<HTMLInputElement>(null);
  const fresh = useRef<HTMLInputElement>(null);
  const again = useRef<HTMLInputElement>(null);
  const pin = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const on = (e: Event) => { cardOpens("lock"); setAsked((e as CustomEvent<LockAsk>).detail); setInfo(""); };
    window.addEventListener(OPEN, on);
    return () => window.removeEventListener(OPEN, on);
  }, []);
  useOneCard("lock", () => {
    for (const box of [current, fresh, again, pin]) if (box.current) box.current.value = "";
    setAsked(null);
  });
  // Whether a PIN exists decides whether the card asks for the current one.
  useEffect(() => {
    if (asked?.mode !== "pin") return;
    void invoke<{ has_pin: boolean }>("lock_status").then((s) => setHasPin(s.has_pin)).catch(() => setHasPin(false));
  }, [asked]);
  useEffect(() => {
    if (asked === null) return;
    (asked.mode === "pin" ? (hasPin ? current : fresh) : pin).current?.focus();
    // Keep the card in view while the command's own answer is added to the list (as the vault's form does).
    const form = (asked.mode === "pin" ? fresh : pin).current?.closest("form");
    const list = document.querySelector(".lumi-messages");
    if (!form || !list) return;
    const show = () => form.scrollIntoView({ block: "end" });
    show();
    const watch = new MutationObserver(show);
    watch.observe(list, { childList: true, subtree: true });
    const stop = window.setTimeout(() => watch.disconnect(), 2000);
    return () => { watch.disconnect(); window.clearTimeout(stop); };
  }, [asked, hasPin]);

  const list = document.querySelector(".lumi-messages");
  const place = (node: ReactElement) => (list ? createPortal(node, list) : node);
  const note = (text: string) => place(<div className="lumi-msg lumi-msg--lumi vault-login"><span className="lumi-local__mark">From the app, not from the AI</span><p className="lumi-local__text">{text}</p></div>);
  if (asked === null) return info ? note(info) : null;

  const boxes = [current, fresh, again, pin];
  const empty = () => { for (const box of boxes) if (box.current) box.current.value = ""; };
  const close = () => { empty(); setAsked(null); };
  const send = async (command: string, args: Record<string, unknown>) => {
    setBusy(true);
    try {
      const said = await invoke<string>(command, args);
      close();
      setInfo(said);
      window.setTimeout(() => setInfo(""), 6000);
    } catch (error) {
      empty();
      setInfo(inWords(error));
    } finally {
      setBusy(false);
    }
  };
  const submit = async () => {
    if (asked.mode === "pin") {
      const next = fresh.current?.value ?? "";
      if (next !== (again.current?.value ?? "")) { empty(); setInfo("The two new PINs are not the same."); return; }
      await send("lock_set_pin", { current: hasPin ? (current.current?.value ?? "") : null, newPin: next });
      return;
    }
    const typed = pin.current?.value ?? "";
    if (!typed) { setInfo("Type the PIN."); return; }
    if (asked.mode === "clear") await send("lock_clear_pin", { pin: typed });
    else await send(asked.mode === "off" ? "lock_off" : "lock_unlock", { application: asked.application, account: asked.account, pin: typed });
  };

  const what = asked.mode === "off" || asked.mode === "unlock" ? `${asked.label}${asked.account ? ` · ${asked.account}` : ""}` : null;
  return (
    place(<form className="lumi-msg lumi-msg--lumi vault-login" autoComplete="off" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
      <span className="lumi-local__mark">From the app, not from the AI</span>
      <div className="vault-login__title">{TITLES[asked.mode]}{what ? `: ${what}` : ""}</div>
      <div className="vault-login__note">Typed here, checked by Casement: never sent to Lumi, the model, the chat or a log. A new PIN is 6 to 12 digits. It opens what you locked and approves the changes Lumi proposes; one set earlier only opens, until you set it again.</div>
      {asked.mode === "pin" ? (<>
        {hasPin && <label>Current PIN <input ref={current} className="vault-login__field" type="password" inputMode="numeric" autoComplete="off" /></label>}
        <label>New PIN <input ref={fresh} className="vault-login__field" type="password" inputMode="numeric" autoComplete="new-password" /></label>
        <label>New PIN again <input ref={again} className="vault-login__field" type="password" inputMode="numeric" autoComplete="new-password" /></label>
      </>) : (
        <label>PIN <input ref={pin} className="vault-login__field" type="password" inputMode="numeric" autoComplete="off" /></label>
      )}
      {info && <div className="vault-login__info">{info}</div>}
      <div className="vault-login__buttons">
        <button type="button" className="lumi-btn" onClick={close} disabled={busy}>Cancel</button>
        <button type="submit" className="lumi-btn lumi-btn--accent" disabled={busy}>{asked.mode === "unlock" ? "Unlock" : "Done"}</button>
      </div>
    </form>)
  );
}

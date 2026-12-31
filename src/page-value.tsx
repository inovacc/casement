// One value of a page's form that the person writes here and nobody else sees (docs/BACKLOG.md B-159): `/tab ask password|code <selector>`
// (`src-tauri/src/page_value.rs`). First a line with one press, then the box, so nothing typed for the chat falls in it. The words are
// Casement's and the only text of the page is its host: who asks has no way to put a word here. The value goes straight to the Rust side
// (`page_value_put`), and the box is emptied after every try. The same shape as the PIN's card (`lock-form.tsx`).
import { useEffect, useRef, useState, type ReactElement } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { CARDS } from "./card-texts";
import { inWords } from "./errors";
import { hostLocale } from "./host-texts";
import { cardOpens, useOneCard } from "./one-card";

const ASKED = "casement-page-value";
const ENDED = "casement-page-value-ended";

/** What Casement asks the person for: the kind, the page's host and how long it waits. `id` names the request. */
export type ValueAsk = { id: string; kind: "password" | "one_time_code"; site: string; seconds: number };

/** Opens the card, and the panel when it is folded. */
export async function openPageValue(ask: ValueAsk): Promise<void> {
  document.querySelector<HTMLButtonElement>(".lumi-edge-tab")?.click();
  for (let tries = 0; tries < 40 && !document.querySelector(".lumi-messages"); tries += 1) await new Promise((resolve) => setTimeout(resolve, 50));
  window.dispatchEvent(new CustomEvent<ValueAsk>(ASKED, { detail: ask }));
}

/** The request `id` ended on the Rust side: used, or its page was left. */
export function endPageValue(id: string): void {
  window.dispatchEvent(new CustomEvent<string>(ENDED, { detail: id }));
}

export function PageValue() {
  const c = CARDS[hostLocale()];
  const t = c.value;
  const [asked, setAsked] = useState<ValueAsk | null>(null);
  const [writing, setWriting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [info, setInfo] = useState("");
  const box = useRef<HTMLInputElement>(null);
  const form = useRef<HTMLFormElement>(null);

  const close = () => {
    if (box.current) box.current.value = "";
    setAsked(null);
    setWriting(false);
  };
  const drop = () => {
    if (asked) void invoke("page_value_drop", { id: asked.id });
    close();
  };

  useEffect(() => {
    const on = (e: Event) => {
      cardOpens("page-value");
      setInfo("");
      setWriting(false);
      setAsked((e as CustomEvent<ValueAsk>).detail);
    };
    const off = (e: Event) => {
      const id = (e as CustomEvent<string>).detail;
      setAsked((now) => {
        if (now?.id !== id) return now;
        if (box.current) box.current.value = "";
        return null;
      });
    };
    window.addEventListener(ASKED, on);
    window.addEventListener(ENDED, off);
    return () => {
      window.removeEventListener(ASKED, on);
      window.removeEventListener(ENDED, off);
    };
  }, []);
  useOneCard("page-value", drop);
  useEffect(() => {
    if (asked === null) return;
    const late = window.setTimeout(drop, asked.seconds * 1000);
    return () => window.clearTimeout(late);
  }, [asked]);
  useEffect(() => {
    if (writing) box.current?.focus();
    const list = document.querySelector(".lumi-messages");
    if (asked === null || !list) return;
    // Kept in view while the answer of the line that asked is added to the list (as the PIN's card does).
    const show = () => form.current?.scrollIntoView({ block: "end" });
    show();
    const watch = new MutationObserver(show);
    watch.observe(list, { childList: true, subtree: true });
    const stop = window.setTimeout(() => watch.disconnect(), 2000);
    return () => { watch.disconnect(); window.clearTimeout(stop); };
  }, [asked, writing]);

  const list = document.querySelector(".lumi-messages");
  const place = (node: ReactElement) => (list ? createPortal(node, list) : node);
  if (asked === null) {
    return info ? place(<div className="lumi-msg lumi-msg--lumi vault-login"><span className="lumi-local__mark">{c.mark}</span><p className="lumi-local__text">{info}</p></div>) : null;
  }

  const put = async () => {
    const value = box.current?.value ?? "";
    if (box.current) box.current.value = "";
    if (!value) return;
    setBusy(true);
    try {
      await invoke("page_value_put", { id: asked.id, value });
      close();
    } catch (error) {
      const code = typeof error === "string" ? error : "";
      // The request is over once the page was tried; a value refused before that leaves the card as it is.
      if (t.ended[code]) close();
      setInfo(t.ended[code] ?? inWords(error));
      window.setTimeout(() => setInfo(""), 8000);
    } finally {
      setBusy(false);
    }
  };

  return place(
    <form ref={form} className="lumi-msg lumi-msg--lumi vault-login" autoComplete="off" onSubmit={(e) => { e.preventDefault(); void put(); }}>
      <span className="lumi-local__mark">{c.mark}</span>
      <div className="vault-login__title">{t.asks[asked.kind]}: {asked.site}</div>
      <div className="vault-login__note">{t.kept}</div>
      {writing && <input ref={box} aria-label={t.asks[asked.kind]} className="vault-login__field" type="password" autoComplete="off" maxLength={1024} />}
      {info && <div className="vault-login__info">{info}</div>}
      <div className="vault-login__buttons">
        <button type="button" className="lumi-btn" onClick={drop} disabled={busy}>{c.cancel}</button>
        {writing
          ? <button key="put" type="submit" className="lumi-btn lumi-btn--accent" disabled={busy}>{t.put}</button>
          : <button key="write" type="button" className="lumi-btn lumi-btn--accent" onClick={() => setWriting(true)}>{t.write}</button>}
      </div>
    </form>,
  );
}

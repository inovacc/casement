// The card of `/action <period>` (specs lumi/spec/26 section 26.2 step 2, H-202): one box per source, none ticked; a source
// that cannot be swept now is listed with its reason and no box. Start resolves the command's wait with the ticked sources,
// Cancel with none. Unanswered for ten minutes, it cancels itself, so a command waiting on it never holds the lines that come
// after it (`agent.ts` runs them one after another).
//
// Inline in the chat, as the vault form is (operator, 2026-12-04: "que sea inline en el chat", after a floating version). The
// card is not appended to the end of `.lumi-messages`: the list's last child is the panel's end anchor (shared/specs
// lumi/core/web/panel/src/LumiPanel.tsx, `<div ref={endRef} />`), the panel scrolls that anchor into view whenever its
// messages change (same file, the `endRef.current?.scrollIntoView` effect), and while `/action` waits its "Working on" note
// changes every second (`working.ts`). A card after the anchor was pushed below the visible part every second: mounted by
// the app's own log, never seen in two desktop-hand captures (2026-12-04). So the card's holder goes right before the anchor; the
// panel's new messages go before the anchor too, so they land below the card, as a later message would. `.vault-login` (`styles.css`)
// keeps the card at the bottom of what is seen while they arrive; for that the holder has no box of its own.
import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { CARDS } from "./card-texts";
import { hostLocale } from "./host-texts";
import { cardOpens, useOneCard } from "./one-card";

const OPEN = "casement-action-pick";
const WAIT_MS = 10 * 60 * 1000;

export type SourceRow = { source: string; name: string; ready: boolean; reason: string | null };
export type Offer = { label: string; from: string; to: string; sources: SourceRow[] };
type Asked = Offer & { answer: (ticked: string[] | null) => void };

/** Shows the card and waits for Start (the ticked sources) or Cancel, or ten minutes with no answer (null). */
export function pickSources(offer: Offer): Promise<string[] | null> {
  return new Promise((answer) => window.dispatchEvent(new CustomEvent<Asked>(OPEN, { detail: { ...offer, answer } })));
}

export function ActionPicker() {
  const c = CARDS[hostLocale()];
  const [asked, setAsked] = useState<Asked | null>(null);
  const [ticked, setTicked] = useState<string[]>([]);
  const holder = useMemo(() => {
    const made = document.createElement("div");
    made.style.display = "contents";
    return made;
  }, []);
  useEffect(() => {
    const on = (e: Event) => {
      cardOpens("action");
      setTicked([]);
      setAsked((e as CustomEvent<Asked>).detail);
    };
    window.addEventListener(OPEN, on);
    return () => window.removeEventListener(OPEN, on);
  }, []);
  // Another card in its place is a Cancel: the command that waits goes on.
  useOneCard("action", () => {
    asked?.answer(null);
    setAsked(null);
  });
  useEffect(() => {
    if (asked === null) return;
    const list = document.querySelector(".lumi-messages");
    if (list) {
      list.insertBefore(holder, list.lastElementChild);
      holder.firstElementChild?.scrollIntoView({ block: "end" });
    }
    const late = window.setTimeout(() => {
      asked.answer(null);
      setAsked(null);
    }, WAIT_MS);
    return () => {
      window.clearTimeout(late);
      holder.remove();
    };
  }, [asked, holder]);
  if (asked === null) return null;
  const end = (value: string[] | null) => {
    asked.answer(value);
    setAsked(null);
  };
  const flip = (source: string) => setTicked((t) => (t.includes(source) ? t.filter((s) => s !== source) : [...t, source]));
  return createPortal(
    <form className="lumi-msg lumi-msg--lumi vault-login" onSubmit={(e) => { e.preventDefault(); end(ticked); }}>
      <span className="lumi-local__mark">{c.mark}</span>
      <div className="vault-login__title">/action {asked.label}</div>
      <div className="vault-login__note">{asked.from} → {asked.to}. {c.action.pick}</div>
      {asked.sources.map((s) => (
        <label key={s.source} className="action-pick__row">
          <span>
            <input type="checkbox" disabled={!s.ready} checked={ticked.includes(s.source)} onChange={() => flip(s.source)} /> {s.name}{" "}
            <code>{s.source}</code>
          </span>
          {s.reason ? <span className="vault-login__note">{s.reason}</span> : null}
        </label>
      ))}
      <div className="vault-login__buttons">
        <button type="button" className="lumi-btn" onClick={() => end(null)}>{c.cancel}</button>
        <button type="submit" className="lumi-btn lumi-btn--accent" disabled={ticked.length === 0}>{c.action.start}</button>
      </div>
    </form>,
    holder,
  );
}

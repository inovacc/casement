// One card at a time in Lumi's panel: a card that opens closes the one that was open. Two of them stood one over the other, each with
// its own scroll, and the key's was cut (seen in a clean machine, 2026-12-30; docs/BUGS.md B-two-cards-one-over-the-other).
import { useEffect } from "react";

const OPENED = "casement-card-opened";

/** Tells the other cards that `card` opens now. */
export function cardOpens(card: string): void {
  window.dispatchEvent(new CustomEvent<string>(OPENED, { detail: card }));
}

/** Closes `card` when another one opens. `close` empties its boxes. */
export function useOneCard(card: string, close: () => void): void {
  useEffect(() => {
    const on = (e: Event) => { if ((e as CustomEvent<string>).detail !== card) close(); };
    window.addEventListener(OPENED, on);
    return () => window.removeEventListener(OPENED, on);
  });
}

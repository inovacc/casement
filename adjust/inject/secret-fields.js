// The first piece Casement puts in every page to help control it (BACKLOG B-157). It tells Casement that a field for a password or a code
// holds something, and never what: "1" while one does, once a second, and "0" when none does or the page goes. While it says "1" Casement
// keeps nothing of what the page sends (`src-tauri/src/calls.rs`). It changes nothing in the page.
(() => {
  const NAME = "__casementTold";
  const SECRET = ["current-password", "new-password", "one-time-code"]
    .map((word) => `input[autocomplete~="${word}"]`)
    .concat('input[type="password"]')
    .join(",");
  // The page's own scripts run after this one and may replace these.
  const every = window.setInterval.bind(window);
  const stop = window.clearInterval.bind(window);
  // A field that once was one stays one: "show password" makes it a field like any other.
  const known = new WeakSet();
  const filled = new Set();
  let timer = 0;
  let casement;

  const tell = (word) => {
    // In the first page of a tab the way to Casement can come after this script.
    casement ??= window[NAME];
    casement?.(word);
  };
  const look = () => {
    for (const field of filled) if (!field.isConnected || field.value === "") filled.delete(field);
    if (filled.size > 0) return tell("1");
    stop(timer);
    timer = 0;
    tell("0");
  };

  window.addEventListener(
    "input",
    (event) => {
      const field = event.composedPath()[0];
      if (!(field instanceof HTMLInputElement) || !(known.has(field) || field.matches(SECRET))) return;
      known.add(field);
      if (field.value === "" || filled.has(field)) return;
      filled.add(field);
      if (timer !== 0) return;
      timer = every(look, 1000);
      tell("1");
    },
    true,
  );
  window.addEventListener("pagehide", () => {
    if (timer !== 0) tell("0");
  });
})();

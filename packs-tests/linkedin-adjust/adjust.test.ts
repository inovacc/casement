/**
 * @vitest-environment jsdom
 * @vitest-environment-options {"url": "https://www.linkedin.com/feed/"}
 */
// Brought from an earlier application of the same author (its ui/src/adjust.test.ts at 6210583) with the script. The per-site page adjustments (`adjust/linkedin/adjust.js`, data in `adjust.json`), run in jsdom over hand-made pages: the red
// payment-failure banner is hidden, and what only looks like it is not.
import { afterEach, describe, expect, it, vi } from "vitest";
import config from "../../adjust/linkedin/adjust.json";
import source from "../../adjust/linkedin/adjust.js?raw";

type Api = { scan: () => void; status: () => { name: string; hidden: number }[] };
const api = new Function(`${source}\nreturn casementAdjust;`)()(config) as Api;

const EN = "There was a problem processing your payment. Please update your payment method(s).";
const PT = "Ocorreu um problema ao processar seu pagamento. Atualize sua(s) forma(s) de pagamento.";
const ES = "Hubo un problema al procesar tu pago. Actualiza tu(s) método(s) de pago.";
const hidden = (el: Element | null) => el!.hasAttribute("data-casement-hidden");
const shown = (el: Element | null) => getComputedStyle(el!).display !== "none";
const later = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => {
  document.body.innerHTML = "";
});

describe("the payment-failure banner", () => {
  it("is hidden by its container, with the page's other content left alone", () => {
    document.body.innerHTML =
      `<header id="nav">LinkedIn</header><main id="m"><div id="banner" class="red"><span>There was a problem processing your payment.</span> <a id="fix" href="/billing">Please update your payment method(s).</a></div>` +
      `<section id="feed"><p id="post">A post about payments and about feed things.</p></section></main>`;
    api.scan();
    expect(hidden(document.getElementById("banner"))).toBe(true);
    expect(shown(document.getElementById("banner"))).toBe(false);
    for (const id of ["m", "nav", "feed", "post"]) expect(hidden(document.getElementById(id)), id).toBe(false);
    expect(document.body.hasAttribute("data-casement-hidden")).toBe(false);
    expect(api.status()).toEqual([{ name: "payment_banner", hidden: 1, by: ["text"] }]);
  });

  it("the crimson bar above the nav, phrase split across a normal and a bold element, is hidden alone and says how it was matched", () => {
    // Seen on the desktop, 2026-11-15: a full-width bar above LinkedIn's global nav, outside main: stop icon, the text in two weights, an X, no Update button.
    const bar = (attrs: string) =>
      `<div id="bar" ${attrs}><svg id="stop"></svg><div id="msg"><span>There was a problem processing your payment.</span> <b>Please update your payment method(s).</b></div><button id="x" aria-label="Dismiss">X</button></div>`;
    const page = (attrs: string) => `<div id="top">${bar(attrs)}<header id="global-nav"><nav>Home My Network Jobs</nav></header><main id="m"><p>feed</p></main></div>`;
    for (const [attrs, by] of [["", "text"], ['role="alert"', "role"], ['class="global-alert-queue"', "attr"], ['aria-live="polite"', "role"]] as const) {
      document.body.innerHTML = page(attrs);
      api.scan();
      expect(hidden(document.getElementById("bar")), attrs).toBe(true);
      for (const id of ["top", "msg", "stop", "x", "global-nav", "m"]) expect(hidden(document.getElementById(id)), `${attrs} ${id}`).toBe(false);
      expect(api.status(), attrs).toEqual([{ name: "payment_banner", hidden: 1, by: [by] }]);
    }
  });

  it("an element that also holds the nav bar or main is never hidden, even when the page is only the banner and the nav", () => {
    document.body.innerHTML = `<div id="all"><div id="bar" role="alert">${EN}</div><header id="global-nav">Jobs</header></div>`;
    api.scan();
    expect(hidden(document.getElementById("bar"))).toBe(true);
    expect(hidden(document.getElementById("all"))).toBe(false);
    document.body.innerHTML = `<div role="alert" id="wrapper"><span>${EN}</span><header>Jobs</header></div>`;
    api.scan();
    expect(hidden(document.getElementById("wrapper"))).toBe(false);
  });

  it("is hidden in Portuguese and in Spanish (the innermost block that is the banner, not its wrapper)", () => {
    document.body.innerHTML = `<div id="pt"><p id="ptp">${PT}</p></div><div id="es"><p id="esp">${ES}</p></div>`;
    api.scan();
    expect(hidden(document.getElementById("ptp"))).toBe(true);
    expect(hidden(document.getElementById("esp"))).toBe(true);
    expect(hidden(document.getElementById("pt"))).toBe(false);
    expect(hidden(document.getElementById("es"))).toBe(false);
  });

  it("a wrapper that held only the banner at injection is not hidden, so the feed rendered into it later shows", async () => {
    document.body.innerHTML = `<div id="outer"><div id="wrap"><div id="banner"><span>${EN}</span></div></div></div>`;
    api.scan();
    const feed = document.createElement("div");
    feed.id = "feed";
    feed.setAttribute("data-view-name", "feed-for-you-feed");
    feed.innerHTML = '<div data-view-name="feed-full-update"><p>a post</p></div>';
    document.getElementById("wrap")!.appendChild(feed);
    await later();
    expect(hidden(document.getElementById("banner"))).toBe(true);
    for (const id of ["outer", "wrap", "feed"]) expect(hidden(document.getElementById(id)), id).toBe(false);
  });

  it("an element hidden for the banner is shown again at once when its text grows past the banner", async () => {
    document.body.innerHTML = `<div id="b">${EN}</div>`;
    api.scan();
    expect(hidden(document.getElementById("b"))).toBe(true);
    const more = document.createElement("section");
    more.innerHTML = "<p>the feed rendered into the same element, with posts and the profile card of the person</p>";
    document.getElementById("b")!.appendChild(more);
    await later();
    expect(hidden(document.getElementById("b"))).toBe(false);
    expect(api.status()).toEqual([{ name: "payment_banner", hidden: 0, by: [] }]);
  });

  it("prefers the closest ancestor that holds the dismiss button or is an alert, and never hides what contains main or a data-view-name", () => {
    document.body.innerHTML =
      `<div id="a"><div id="alert" role="alert"><p>${EN}</p><button id="x">Dismiss</button></div></div>` +
      `<div id="w"><span data-view-name="feed-actor">${EN}</span></div>` +
      `<div id="m"><main>${EN}</main></div>`;
    api.scan();
    expect(hidden(document.getElementById("alert"))).toBe(true);
    expect(hidden(document.getElementById("a"))).toBe(false);
    expect(hidden(document.getElementById("w"))).toBe(false);
    expect(hidden(document.getElementById("m"))).toBe(false);
  });

  it("is hidden when it is inserted later", async () => {
    document.body.innerHTML = '<main id="m"><p>content</p></main>';
    api.scan();
    expect(api.status()[0].hidden).toBe(0);
    const late = document.createElement("div");
    late.id = "late";
    late.innerHTML = `<span>${EN}</span>`;
    document.getElementById("m")!.prepend(late);
    await later();
    expect(hidden(document.getElementById("late"))).toBe(true);
    expect(hidden(document.getElementById("m"))).toBe(false);
  });

  it("never hides main or body, even when the banner is all they hold", () => {
    document.body.innerHTML = `<main id="m"><div id="b">${EN}</div></main>`;
    api.scan();
    expect(hidden(document.getElementById("b"))).toBe(true);
    expect(hidden(document.getElementById("m"))).toBe(false);
    document.body.innerHTML = `<main id="m">${EN}</main>`;
    api.scan();
    expect(hidden(document.getElementById("m"))).toBe(false);
    expect(hidden(document.body)).toBe(false);
  });

  it("leaves what only looks like it: the phrase inside longer text, quoted, or another sentence", () => {
    const long = "x".repeat(200);
    document.body.innerHTML =
      `<article id="post">${EN} ${long}</article>` +
      `<p id="quoted">Someone wrote: ${EN}</p>` +
      `<p id="other">There was a problem processing your order. Please update your shipping address.</p>` +
      `<p id="part">There was a problem processing your payment.</p>` +
      `<div id="wrap"><p id="inner">${EN} ${long}</p><p>more</p></div>`;
    api.scan();
    for (const id of ["post", "quoted", "other", "part", "wrap", "inner"]) expect(hidden(document.getElementById(id)), id).toBe(false);
    expect(api.status()).toEqual([{ name: "payment_banner", hidden: 0, by: [] }]);
  });

  it("never clicks anything", () => {
    document.body.innerHTML = `<div id="b"><a id="fix" href="/billing">${EN}</a></div>`;
    const clicked = vi.fn((e: Event) => e.preventDefault());
    document.getElementById("fix")!.addEventListener("click", clicked);
    api.scan();
    expect(hidden(document.getElementById("b"))).toBe(true);
    expect(clicked).not.toHaveBeenCalled();
  });
});

describe("the data", () => {
  // The earlier application's test of its reader's debug() reporting this status is left out: that reader is not in
  // Casement yet.
  it("declares the payment banner under its setting, in three languages", () => {
    const a = config.adjustments[0];
    expect(a).toMatchObject({ name: "payment_banner", setting: "hide_payment_banner" });
    expect(a.phrases).toHaveLength(3);
  });
});

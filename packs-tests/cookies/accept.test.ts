/**
 * @vitest-environment jsdom
 * @vitest-environment-options {"url": "https://www.example.com/"}
 */
// The cookie banner accepted on any page (`adjust/cookies/accept.js`), run in jsdom over hand-made pages: a known consent
// manager's button, a banner found by its phrase, and what must never be clicked.
import { afterEach, describe, expect, it } from "vitest";
import source from "../../adjust/cookies/accept.js?raw";

type Api = {
  scan: () => void;
  status: { clicked: { how: string; label: string }[] };
  candidate: () => { text: string; buttons: string[] } | null;
  press: (i: number) => boolean;
  pressPhrase: () => boolean;
};
const run = () => new Function(`${source}\nreturn casementCookies;`)()(window) as Api;

const clicks = (id: string) => {
  const seen: string[] = [];
  document.getElementById(id)!.addEventListener("click", () => seen.push(id));
  return seen;
};

afterEach(() => {
  document.body.innerHTML = "";
  window.sessionStorage.clear();
});

describe("the cookie banner", () => {
  it("offers a banner whose named block holds only the controls and whose parent holds the sentence (Vagas.com)", () => {
    document.body.innerHTML = `<main><p>${"Vagas de emprego. ".repeat(400)}</p></main><div id="consent-modal" class="consent-modal-base type-floating position-bottom" style="position:fixed"><div class="consent-container align-center"><p>Clicando em "Aceitar", você concorda com o armazenamento de cookies no seu dispositivo para melhorar a experiência e navegação no site.</p><div class="consent-actions align-center"><button id="manage-cookies" class="consent-button">Gerenciar</button><button id="accept-cookies" class="consent-button button_accept">Aceitar</button></div></div></div>`;
    const accepted = clicks("accept-cookies");
    const managed = clicks("manage-cookies");
    const api = run();
    const offered = api.candidate();
    expect(offered?.text).toMatch(/armazenamento de cookies/);
    expect(offered?.buttons).toEqual(["gerenciar", "aceitar"]);
    expect(api.pressPhrase()).toBe(true);
    expect(accepted).toEqual(["accept-cookies"]);
    expect(managed).toEqual([]);
  });

  it("is pressed once per site and tab: a document that comes back with the same banner is left alone", () => {
    const banner = `<div class="cc-window"><p>Usamos cookies.</p><a class="cc-btn cc-allow" id="allow" role="button">Aceitar</a></div>`;
    document.body.innerHTML = banner;
    const first = clicks("allow");
    const api = run();
    api.scan();
    expect(first).toEqual(["allow"]);
    // the page loaded again (as portal.gupy.io does after the press): a new document, a new script, the same tab
    document.body.innerHTML = banner;
    const second = clicks("allow");
    const again = run();
    again.scan();
    expect(second).toEqual([]);
    expect(again.status.clicked).toEqual([]);
    expect((again.status as unknown as { skipped: { label: string }[] }).skipped[0]).toMatchObject({ label: "aceitar" });
    // another tab (a fresh session) presses it
    window.sessionStorage.clear();
    document.body.innerHTML = banner;
    const third = clicks("allow");
    run().scan();
    expect(third).toEqual(["allow"]);
  });

  it("is accepted by a known consent manager's button, not by its reject button", () => {
    document.body.innerHTML = `<div id="onetrust-banner-sdk"><p>We use cookies.</p><button id="onetrust-reject-all-handler">Reject All</button><button id="onetrust-accept-btn-handler">Accept All Cookies</button></div><main>page</main>`;
    const accepted = clicks("onetrust-accept-btn-handler");
    const rejected = clicks("onetrust-reject-all-handler");
    const api = run();
    api.scan();
    expect(accepted).toEqual(["onetrust-accept-btn-handler"]);
    expect(rejected).toEqual([]);
    expect(api.status.clicked[0]).toMatchObject({ how: "known" });
  });

  it("by its phrase in Portuguese and Spanish when the model cannot be asked (the fallback)", () => {
    for (const [text, button] of [
      ["Usamos cookies para melhorar sua experiência.", "Aceitar todos"],
      ["Utilizamos cookies propias y de terceros.", "Aceptar todas las cookies"],
    ]) {
      document.body.innerHTML = `<section class="lgpd-bar"><span>${text}</span><button id="cfg">Configurações</button><button id="ok">${button}</button></section><main>conteúdo</main>`;
      const ok = clicks("ok");
      const cfg = clicks("cfg");
      const api = run();
      api.scan();
      expect(ok, "a scan clicks known managers only").toEqual([]);
      api.pressPhrase();
      expect(ok, button).toEqual(["ok"]);
      expect(cfg).toEqual([]);
    }
  });

  it("does not click an accept-looking button outside a cookie banner, nor a link to another page", () => {
    document.body.innerHTML =
      `<main><h1>Terms of the offer</h1><p>${"Long article text. ".repeat(10)}</p><button id="offer">Accept</button></main>` +
      `<div class="cookie-notice">We use cookies. <a id="away" href="/policy">Accept</a></div>`;
    const offer = clicks("offer");
    const away = clicks("away");
    const api = run();
    api.scan();
    api.pressPhrase();
    expect(offer).toEqual([]);
    expect(away).toEqual([]);
    expect(api.status.clicked).toEqual([]);
  });

  it("offers the model a banner's text and controls, and presses the one it chose, never a reject", () => {
    document.body.innerHTML = `<main><p>${"Article. ".repeat(20)}</p><button>Subscribe</button></main><div class="consent-layer"><p>Wir verwenden Cookies, um Inhalte zu personalisieren.</p><button id="no">Ablehnen</button><button id="yes">Alles klar</button></div>`;
    const yes = clicks("yes");
    const no = clicks("no");
    const api = run();
    const c = api.candidate();
    expect(c).toEqual({ text: "wir verwenden cookies, um inhalte zu personalisieren. ablehnen alles klar", buttons: ["ablehnen", "alles klar"] });
    expect(api.press(0)).toBe(false);
    expect(no).toEqual([]);
    expect(api.press(1)).toBe(true);
    expect(yes).toEqual(["yes"]);
    expect(api.status.clicked[api.status.clicked.length - 1]).toMatchObject({ how: "model" });
    document.body.innerHTML = `<main><h1>No banner here</h1><button>Accept</button></main>`;
    expect(api.candidate()).toBeNull();
    // A footer that names privacy is not offered (sumup.com and theguardian.com, 2026-11-25), nor a block in the page's
    // flow that speaks of cookies; the same text in a fixed layer is.
    document.body.innerHTML = `<main><p>${"Article. ".repeat(20)}</p></main><footer><a href="/privacy">Privacy policy</a><button>Back to top</button></footer>`;
    expect(api.candidate()).toBeNull();
    document.body.innerHTML = `<main><section><p>How we use cookies in our product, explained.</p><button>Read more</button></section></main>`;
    expect(api.candidate()).toBeNull();
    document.body.innerHTML = `<div style="position: fixed; bottom: 0"><p>We use cookies to improve the site.</p><button>OK</button></div>`;
    expect(api.candidate()).toEqual({ text: "we use cookies to improve the site. ok", buttons: ["ok"] });
  });

  it("clicks each control once and finds a banner inside an open shadow root", () => {
    document.body.innerHTML = `<div id="usercentrics-root"></div>`;
    const root = document.getElementById("usercentrics-root")!.attachShadow({ mode: "open" });
    root.innerHTML = `<div><p>We use cookies</p><button data-testid="uc-accept-all-button">Accept All</button></div>`;
    let n = 0;
    root.querySelector("button")!.addEventListener("click", () => n++);
    const api = run();
    api.scan();
    api.scan();
    expect(n).toBe(1);
  });
});

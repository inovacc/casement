// Accepts a page's cookie banner at once, on every site (operator, 2026-11-25: "algún tipo de script que acepte las cookies
// inmediatamente de cualquier página"). Injected by the host when a document is created, in every frame: some consent
// managers draw their banner in a frame of their own (Sourcepoint, Google's consent page).
//
// What it clicks by itself: the accept-all control of a known consent manager, by its stable id or attribute (KNOWN),
// shadow roots included. It looks again whenever the page changes, for WATCH_MS after the document starts.
//
// Everything else is the decision model's (operator, 2026-11-25: "el modelo de decisión que se encargue de identificar y
// aceptar"; `consent.rs`): `candidate()` answers the block that may be a banner (an ancestor of a control, at most LEVELS
// up, whose id, class, role, label or text speaks of cookies or consent, with little text) as its text and its controls'
// labels; the host asks the model and calls `press(i)` on the control it chose. `pressPhrase()` is the host's fallback
// when the model cannot be asked: a control whose whole label is an accept phrase in six languages (PHRASES) in such a block.
// Never a control that rejects, manages or configures; never a link that leads to another page; each control once.
function casementCookies(window) {
  'use strict';
  var document = window.document;
  var CLICKED = 'data-casement-cookies';
  var WATCH_MS = 30000;
  var LEVELS = 10;
  var BANNER_TEXT = 4000;

  var KNOWN = [
    '#onetrust-accept-btn-handler',
    '#accept-recommended-btn-handler',
    '#CybotCookiebotDialogBodyLevelButtonLevelOptinAllowAll',
    '#CybotCookiebotDialogBodyButtonAccept',
    '#didomi-notice-agree-button',
    '#truste-consent-button',
    '.qc-cmp2-summary-buttons button[mode="primary"]',
    '[data-testid="uc-accept-all-button"]',
    '#uc-btn-accept-banner',
    '.cmplz-btn.cmplz-accept',
    '.cky-btn-accept',
    '.osano-cm-accept-all',
    '.iubenda-cs-accept-btn',
    '.cm-btn-accept-all',
    '[data-tid="banner-accept"]',
    '[data-cookiebanner="accept_button"]',
    'button[action-type="ACCEPT"]',
    '.sp_choice_type_11',
    '#L2AGLb',
    '.cc-btn.cc-allow',
    '.cc-btn.cc-dismiss',
    'a[data-cookie-accept-all]',
    '#cookie-accept-all',
    '#acceptAllCookies',
    '.js-accept-cookies'
  ];

  var PHRASES = [
    // English
    'accept all', 'accept all cookies', 'accept cookies', 'accept', 'i accept', 'allow all', 'allow all cookies', 'allow cookies',
    'agree', 'i agree', 'agree and continue', 'accept and continue', 'accept and close', 'agree and close', 'got it', 'ok, got it',
    // Portuguese
    'aceitar', 'aceitar todos', 'aceitar tudo', 'aceitar todos os cookies', 'aceitar cookies', 'aceito', 'concordo',
    'permitir todos', 'permitir todos os cookies', 'aceitar e continuar', 'aceitar e fechar', 'entendi', 'ok, entendi',
    // Spanish
    'aceptar', 'aceptar todo', 'aceptar todas', 'aceptar todas las cookies', 'aceptar cookies', 'acepto', 'permitir todas',
    'permitir todas las cookies', 'aceptar y continuar', 'aceptar y cerrar', 'de acuerdo', 'entendido',
    // French
    'accepter', 'tout accepter', 'accepter tout', 'accepter les cookies', "j'accepte", 'autoriser tous les cookies',
    'accepter et continuer', 'accepter et fermer',
    // German
    'akzeptieren', 'alle akzeptieren', 'alle cookies akzeptieren', 'zustimmen', 'alle zulassen', 'einverstanden',
    'akzeptieren und schließen',
    // Italian
    'accetta', 'accetta tutto', 'accetta tutti', 'accetta tutti i cookie', 'accetto', 'consenti tutti'
  ];

  var NEVER = /reject|decline|refuse|deny|manage|settings|preferences|customi[sz]e|options|necessary only|only necessary|rejeitar|recusar|gerenciar|configura|personaliza|preferências|preferencias|rechazar|gestionar|refuser|paramétrer|ablehnen|einstellungen|rifiuta|gestisci|impostazioni/i;
  var BANNER = /cookie|consent|gdpr|lgpd|rgpd|privacy|privacidad|privacidade|datenschutz|cmp|onetrust|didomi|cookiebot|usercentrics|truste|osano|iubenda|sp_message/i;

  function norm(text) {
    return String(text || '').replace(/\s+/g, ' ').trim().toLowerCase().replace(/[.!]+$/, '');
  }

  function label(el) {
    return norm(el.innerText || el.textContent || el.getAttribute('aria-label') || el.getAttribute('value') || '');
  }

  // A control that may be clicked: a button, an input button, or a link that stays on the page.
  function clickable(el) {
    if (!el || el.hasAttribute(CLICKED) || el.disabled) return false;
    if (NEVER.test(label(el))) return false;
    if (el.tagName === 'A') {
      var href = el.getAttribute('href');
      if (href && href !== '#' && href.indexOf('javascript:') !== 0 && !el.hasAttribute('role') && !el.hasAttribute('data-cookie-accept-all')) return false;
    }
    return true;
  }

  function signature(el) {
    return [el.id, typeof el.className === 'string' ? el.className : '', el.getAttribute('role'), el.getAttribute('aria-label'),
      el.getAttribute('aria-labelledby'), el.getAttribute('data-testid')].join(' ');
  }

  // The block of a cookie banner `el` sits in: an ancestor that names cookies or consent and holds little text; null.
  function bannerOf(el) {
    var at = el.parentElement;
    for (var level = 0; at && level < LEVELS; level++) {
      if (at === document.body || at === document.documentElement) break;
      var text = at.textContent || '';
      if (text.length > BANNER_TEXT) break;
      if (BANNER.test(signature(at)) || BANNER.test(text)) return at;
      at = at.parentElement || (at.getRootNode && at.getRootNode().host) || null;
    }
    return null;
  }

  function inBanner(el) {
    return !!bannerOf(el);
  }

  // The controls already pressed on this site in this tab, kept in the tab's session storage so a new document knows them.
  // Found 2026-12-03 on portal.gupy.io (`/tab look`, six samples: every document 0.7 to 1.4 s old, reached by reload; with this
  // script left out, one document 9 s old): the press of its banner's control loads the page again, the banner comes back, and
  // a script that only remembers inside one document presses again, for ever. A control is pressed once per site and tab.
  var STORE = 'casement.cookies.pressed';
  function pressed() {
    try {
      return (window.sessionStorage.getItem(STORE) || '').split('\n');
    } catch (e) {
      return [];
    }
  }
  function remember(key) {
    try {
      window.sessionStorage.setItem(STORE, pressed().concat([key]).filter(Boolean).slice(-40).join('\n'));
    } catch (e) {}
  }

  function click(el, how) {
    var key = label(el).slice(0, 60) || how;
    if (pressed().indexOf(key) >= 0) {
      el.setAttribute(CLICKED, 'before');
      status.skipped.push({ how: how, label: key });
      return;
    }
    // remembered before the press: the press may end this document
    remember(key);
    el.setAttribute(CLICKED, how);
    try {
      el.click();
    } catch (e) {}
    status.clicked.push({ how: how, label: label(el).slice(0, 60) });
  }

  // Every root to look in: the document and the open shadow roots under it.
  function roots() {
    var out = [document];
    var all = document.querySelectorAll('*');
    for (var i = 0; i < all.length; i++) if (all[i].shadowRoot) out.push(all[i].shadowRoot);
    return out;
  }

  function scan() {
    if (!document.documentElement) return;
    var list = roots();
    known(list);
  }

  // The fallback: an accept phrase in a banner.
  function pressPhrase() {
    var list = roots();
    for (var s = 0; s < list.length; s++) {
      var controls = list[s].querySelectorAll(CONTROLS);
      for (var c = 0; c < controls.length; c++) {
        var el = controls[c];
        if (PHRASES.indexOf(label(el)) >= 0 && clickable(el) && inBanner(el)) {
          click(el, 'phrase');
          return true;
        }
      }
    }
    return false;
  }

  var CONTROLS = 'button, [role="button"], input[type="button"], input[type="submit"], a';
  var MAX_CONTROLS = 12;
  var offered = [];

  // What a banner's own text speaks of: cookies or consent, not only privacy (a footer's "Privacy policy" link is not one).
  var CONSENT_TEXT = /cookie|consent|consentement|consentimiento|consentimento|einwilligung|zustimm|tracking|traceurs|rastreamento|seguimiento/i;
  var CONSENT_NAME = /cookie|consent|gdpr|lgpd|rgpd|cmp|onetrust|didomi|cookiebot|usercentrics|truste|osano|iubenda|sp_message/i;

  // Whether a block stands over the page as a banner does: it or an ancestor is fixed or sticky, a dialog, or named for
  // cookies or consent. Found 2026-11-25: sumup.com and theguardian.com offered a footer, and a call was spent on each.
  function overlay(block) {
    var at = block;
    for (var level = 0; at && at.nodeType === 1 && level < LEVELS; level++) {
      if (CONSENT_NAME.test(signature(at))) return true;
      var role = at.getAttribute('role');
      if (role === 'dialog' || role === 'alertdialog' || at.getAttribute('aria-modal') === 'true' || at.tagName === 'DIALOG') return true;
      var style = window.getComputedStyle ? window.getComputedStyle(at) : null;
      if (style && (style.position === 'fixed' || style.position === 'sticky')) return true;
      at = at.parentElement || (at.getRootNode && at.getRootNode().host) || null;
    }
    return false;
  }

  // The block that may be a banner: the first banner block around a control that stands over the page and speaks of
  // cookies or consent, with its text and its controls.
  function candidate() {
    var list = roots();
    for (var s = 0; s < list.length; s++) {
      var controls = list[s].querySelectorAll(CONTROLS);
      for (var c = 0; c < controls.length; c++) {
        var block = bannerOf(controls[c]);
        // The block named for consent may hold only the controls (Vagas.com, 2026-12-03: `div.consent-actions` holds "Gerenciar"
        // and "Aceitar", its parent `div.consent-container` the sentence about cookies): climb while the text stays a banner's.
        for (var up = 0; block && up < LEVELS && !CONSENT_TEXT.test(textOf(block)); up++) {
          var next = block.parentElement;
          if (!next || next === document.body || next === document.documentElement || (next.textContent || '').length > BANNER_TEXT) break;
          block = next;
        }
        if (!block || !overlay(block) || !CONSENT_TEXT.test(textOf(block))) continue;
        var inner = block.querySelectorAll(CONTROLS);
        var labels = [];
        offered = [];
        for (var i = 0; i < inner.length && offered.length < MAX_CONTROLS; i++) {
          var l = label(inner[i]);
          if (!l || inner[i].hasAttribute(CLICKED)) continue;
          offered.push(inner[i]);
          labels.push(l.slice(0, 80));
        }
        if (!labels.length) continue;
        return { text: textOf(block).slice(0, 600), buttons: labels };
      }
    }
    return null;
  }

  // A block's text, its text nodes joined by a space (two blocks' words never run together).
  function textOf(el) {
    var parts = [];
    var walker = document.createTreeWalker(el, 4 /* NodeFilter.SHOW_TEXT */);
    var node;
    while ((node = walker.nextNode())) parts.push(node.data);
    return norm(parts.join(' '));
  }

  // Clicks the control `i` of the last candidate, when it may be clicked.
  function press(i) {
    var el = offered[i];
    if (!el || !clickable(el)) return false;
    click(el, 'model');
    return true;
  }

  function known(list) {
    for (var r = 0; r < list.length; r++) {
      for (var k = 0; k < KNOWN.length; k++) {
        var found;
        try {
          found = list[r].querySelectorAll(KNOWN[k]);
        } catch (e) {
          continue;
        }
        for (var f = 0; f < found.length; f++) if (clickable(found[f])) {
          click(found[f], 'known');
          return;
        }
      }
    }
  }

  var status = { clicked: [], skipped: [] };
  var started = Date.now();
  var pending = false;
  function look() {
    if (pending) return;
    pending = true;
    setTimeout(function () {
      pending = false;
      scan();
    }, 300);
  }

  function start() {
    if (!document.documentElement) return false;
    var observer = new MutationObserver(function () {
      if (Date.now() - started > WATCH_MS) {
        observer.disconnect();
        return;
      }
      look();
    });
    observer.observe(document.documentElement, { childList: true, subtree: true });
    look();
    setTimeout(function () { observer.disconnect(); }, WATCH_MS);
    return true;
  }

  try {
    Object.defineProperty(window, '__casementCookies', { value: { scan: scan, status: status, candidate: candidate, press: press, pressPhrase: pressPhrase }, enumerable: false, configurable: false });
  } catch (e) {}
  if (!start()) {
    var waiting = new MutationObserver(function () {
      if (start()) waiting.disconnect();
    });
    waiting.observe(document, { childList: true });
  }
  return { scan: scan, status: status, candidate: candidate, press: press, pressPhrase: pressPhrase };
}

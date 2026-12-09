// Copied from an earlier application of the same author (its sites/linkedin/extract/inbox.js at 6210583; operator, 2026-11-25: "analizar todos los mensajes de LinkedIn"). One deviation, marked on its line: SCROLL_BUDGET_MS.
// linkedin inbox -- the signed-in member's LinkedIn message list.
//
// One expression: an immediately-invoked function whose value is the result (a promise: it waits for
// the list itself). No network, no storage, no writes to the page, no clicks, no dynamic code (the
// host's static guard refuses all of those). Returns an object that must satisfy
// sites/outputs/social.inbox.schema.json.
//
// Readiness. The manifest declares no `ready`, so the runner never refuses the page as not_ready: the
// extractor polls (pack.sleep) until a conversation row is on screen, the page is a sign-in page, or
// READY_MS passes (state not_rendered). An inbox with no conversations shows LinkedIn's list container
// and no rows: that is state ok with no items.
//
// A row (an <li> with class msg-conversation-listitem) as LinkedIn drew it on 2026-10-21:
//   class msg-conversation-listitem__participant-names  the name(s)
//   class msg-conversation-listitem__time-stamp          "Oct 15", "3:41 PM", ...
//   class msg-conversation-card__message-snippet         the last message's preview
//   class notification-badge__count                      the unread count, only on an unread row
//   class visually-hidden, text "1 new notification"     the same mark for screen readers
// A row is unread when it has the badge count or that accessible text. Nothing here opens a row: rows
// carry no link (LinkedIn opens them from a handler), and this extractor never presses anything.
//
// The page is read by walking elements and comparing class names, not through selectors, so the same
// code runs on the live page and on the tests' minimal parser.
(function () {
    "use strict";

    var READY_MS = 6000;
    var READY_POLL_MS = 300;
    var SCROLL_SETTLE_MS = 120;
    // The walk stops here (from the extractor's start) so the reply fits the manifest's 10 s max_runtime_ms.
    var SCROLL_BUDGET_MS = 90000; // Casement: 8500 in the earlier application (its runner's 10 s cap); Casement has none and reads a grown list.
    var MAX_ITEMS = 2000;
    var NEW_NOTE = /\b\d+\s+new\s+(notification|message)s?\b|\bunread\b|\bn[aã]o\s+lid[ao]s?\b|\bno\s+le[ií]d[ao]s?\b|\bnova[s]?\s+notifica/i;
    var LOAD_MORE = /^(load more conversations|carregar mais conversas|cargar m[aá]s conversaciones)$/i;
    var SIGN_IN_PATH = /^\/(login|checkpoint|authwall|uas\/login)/;

    function clean(s, max) {
        var t = String(s || "").replace(/\s+/g, " ").trim();
        if (max && t.length > max) t = Array.from(t).slice(0, max).join("");
        return t;
    }

    function hasClass(el, name) {
        var c = el.getAttribute ? el.getAttribute("class") : null;
        if (!c) return false;
        return (" " + String(c).replace(/\s+/g, " ") + " ").indexOf(" " + name + " ") !== -1;
    }

    // Every element under `root`, in document order.
    function elementsOf(root) {
        var out = [];
        var stack = [root];
        while (stack.length) {
            var node = stack.pop();
            var kids = node.childNodes || [];
            for (var i = kids.length - 1; i >= 0; i--) {
                if (kids[i].nodeType === 1) stack.push(kids[i]);
            }
            if (node !== root) out.push(node);
        }
        return out;
    }

    function textOf(node) {
        if (node.nodeType === 3) return node.nodeValue || "";
        var kids = node.childNodes || [];
        var s = "";
        for (var i = 0; i < kids.length; i++) {
            var k = kids[i];
            if (k.nodeType === 3) s += k.nodeValue || "";
            else if (k.nodeType === 1) {
                var tag = String(k.tagName || "").toUpperCase();
                if (tag === "SCRIPT" || tag === "STYLE") continue;
                s += " " + textOf(k) + " ";
            }
        }
        return s;
    }

    function firstWithClass(els, name) {
        for (var i = 0; i < els.length; i++) if (hasClass(els[i], name)) return els[i];
        return null;
    }

    function rowOf(li, rank) {
        var els = elementsOf(li);
        var namesEl = firstWithClass(els, "msg-conversation-listitem__participant-names");
        var participants = namesEl ? clean(textOf(namesEl), 300) : "";
        if (!participants) return null;
        var row = {rank: rank, participants: participants, unread: false};
        var timeEl = firstWithClass(els, "msg-conversation-listitem__time-stamp");
        var time = timeEl ? clean(textOf(timeEl), 40) : "";
        if (time) row.time = time;
        var snipEl = firstWithClass(els, "msg-conversation-card__message-snippet");
        var snippet = snipEl ? clean(textOf(snipEl), 300) : "";
        if (snippet) row.snippet = snippet;
        var badge = firstWithClass(els, "notification-badge__count");
        if (badge) {
            row.unread = true;
            var count = parseInt(clean(textOf(badge)), 10);
            if (isFinite(count) && count >= 1) row.unread_count = count;
        }
        for (var i = 0; i < els.length; i++) {
            if ((hasClass(els[i], "visually-hidden") || hasClass(els[i], "a11y-text")) && NEW_NOTE.test(clean(textOf(els[i])))) {
                row.unread = true;
            }
        }
        var pill = firstWithClass(els, "msg-conversation-card__pill") || firstWithClass(els, "msg-conversation-card__sponsored-label");
        var label = pill ? clean(textOf(pill), 60) : "";
        if (label) row.label = label;
        return row;
    }

    function snapshot() {
        var all = elementsOf(document.documentElement);
        var page = {rows: [], list: false, listEl: null, loadMore: false, thread: false, signIn: false};
        for (var i = 0; i < all.length; i++) {
            var el = all[i];
            var tag = String(el.tagName || "").toUpperCase();
            if (tag === "LI" && hasClass(el, "msg-conversation-listitem")) page.rows.push(el);
            else if (hasClass(el, "msg-conversations-container__conversations-list")) {
                page.list = true;
                page.listEl = el;
            }
            else if (hasClass(el, "msg-s-message-list")) page.thread = true;
            else if (tag === "BUTTON" && LOAD_MORE.test(clean(textOf(el)))) page.loadMore = true;
            else if (tag === "INPUT" && (el.getAttribute("name") === "session_key" || el.getAttribute("id") === "username")) page.signIn = true;
        }
        if (SIGN_IN_PATH.test(String(location.pathname || ""))) page.signIn = true;
        return page;
    }

    function base(state, page, detail) {
        var out = {
            url: String(location.href),
            state: state,
            items: [],
            unread_total: 0,
            more_available: false,
            conversation_open: !!page.thread,
            truncated: false
        };
        if (detail) out.state_detail = detail;
        return out;
    }

    // Collect every drawn row by its position, into `seen` (index -> row). Returns how many rows the list has.
    function collect(page, seen) {
        for (var i = 0; i < page.rows.length; i++) {
            if (seen[i]) continue;
            var row = rowOf(page.rows[i], 0);
            if (row) seen[i] = row;
        }
        return page.rows.length;
    }

    function countOf(seen) {
        var n = 0;
        for (var k in seen) if (Object.prototype.hasOwnProperty.call(seen, k)) n++;
        return n;
    }

    function scrollable(el) {
        return !!el && typeof el.scrollTop === "number" && typeof el.clientHeight === "number" &&
            typeof el.scrollHeight === "number" && el.scrollHeight > el.clientHeight + 2;
    }

    // LinkedIn keeps an empty <li> for every row it has not drawn: it draws only the rows on screen, and a
    // tab in the background draws none past the first screen. So the list is walked from the top in steps of
    // about one screen, collecting each row by its position as it is drawn, until the bottom or the time
    // budget; the list's own scroll position is put back afterwards. A row never drawn is counted in
    // rows_not_drawn, never invented.
    async function readAll(page, start) {
        var seen = {};
        var total = collect(page, seen);
        var list = page.listEl;
        if (total > countOf(seen) && scrollable(list)) {
            var home = list.scrollTop;
            list.scrollTop = 0;
            for (;;) {
                await pack.sleep(SCROLL_SETTLE_MS);
                page = snapshot();
                total = collect(page, seen);
                if (countOf(seen) >= total) break;
                if (list.scrollTop + list.clientHeight >= list.scrollHeight - 2) break;
                if (Date.now() - start >= SCROLL_BUDGET_MS) break;
                list.scrollTop = list.scrollTop + Math.max(1, Math.floor(list.clientHeight * 0.9));
            }
            list.scrollTop = home;
        }
        var out = base("ok", page);
        var rank = 0;
        for (var i = 0; i < total; i++) {
            var row = seen[i];
            if (!row) continue;
            if (out.items.length >= MAX_ITEMS) {
                out.truncated = true;
                break;
            }
            rank++;
            row.rank = rank;
            out.items.push(row);
            if (row.unread) out.unread_total++;
        }
        var undrawn = total - countOf(seen);
        if (undrawn > 0) out.rows_not_drawn = undrawn;
        out.more_available = page.loadMore;
        return out;
    }

    function hasNamedRow(page) {
        for (var i = 0; i < page.rows.length; i++) {
            if (firstWithClass(elementsOf(page.rows[i]), "msg-conversation-listitem__participant-names")) return true;
        }
        return false;
    }

    return (async function () {
        var start = Date.now();
        for (;;) {
            var page = snapshot();
            if (page.signIn) return base("login_required", page, "LinkedIn shows a sign-in page instead of the inbox.");
            if (hasNamedRow(page)) return readAll(page, start);
            if (Date.now() - start >= READY_MS) {
                if (page.list) return readAll(page, start);
                return base("not_rendered", page, "No conversation list was on screen after " + READY_MS + " ms.");
            }
            await pack.sleep(READY_POLL_MS);
        }
    })();
})()

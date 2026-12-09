// Copied from an earlier application of the same author (its sites/linkedin/lib/dom.js at 6210583; operator, 2026-11-25: the hunter reads a LinkedIn profile's experience and current company). Unchanged below this line.
// linkedin lib/dom.js -- reading a LinkedIn page by hand. Plain function declarations: the loader
// prepends this file to the extractor that lists it. DOM reads only; the page is walked with childNodes,
// getAttribute and tagName (no selectors), so the same code runs in a browser and in the fixture parser.
//
// The page becomes TOKENS, in document order:
//   {t:"h", level, text}      a heading (h1-h6, or role=heading with its aria-level)
//   {t:"li", d}               a list item, d = how many list items enclose it (0 = top level). The current pages
//                             mark an entry with no <li>: a <div componentkey="entity-collection-item-..."> (a
//                             company with several roles nests a <ul><li> per role), or, on details pages for
//                             education and certifications, a child of a container whose entries are separated
//                             by <hr role="presentation">. Those are items too.
//   {t:"x", text}             one line of text (inline elements join, block elements and <br> break). LinkedIn
//                             renders each line twice, visible and screen-reader copy: a visually-hidden sibling
//                             after an aria-hidden copy is skipped, and equal consecutive lines collapse.
//   {t:"a", href, text}       a link (text is the link's own plain text)
//   {t:"id", id}              an element whose id names a known profile section (language-independent anchors)
//   {t:"tab", sel}            a role=tab element (its label is dropped; sel = aria-selected)

// ASIDE, FOOTER and NAV sit INSIDE <main> on the current pages (the "Profile language" card, the site footer):
// they are never part of a section, and read as lines they would be appended to the last entry.
var LI_SKIP_TAGS = {SCRIPT: 1, STYLE: 1, NOSCRIPT: 1, TEMPLATE: 1, SVG: 1, BUTTON: 1, HEAD: 1, ASIDE: 1, FOOTER: 1, NAV: 1};
var LI_INLINE = {A: 1, SPAN: 1, B: 1, I: 1, EM: 1, STRONG: 1, TIME: 1, BDI: 1, SMALL: 1, U: 1, ABBR: 1, LABEL: 1, CODE: 1};
var LI_HIDDEN_COPY = ["visually-hidden", "sr-only", "a11y-text", "visually-hidden-text"];

function liTag(el) { return String(el.tagName || "").toUpperCase(); }
function liAttr(el, name) { var v = el.getAttribute ? el.getAttribute(name) : null; return v === null || v === undefined ? "" : String(v); }
function liHasClass(el, name) { return (" " + liAttr(el, "class").replace(/\s+/g, " ") + " ").indexOf(" " + name + " ") !== -1; }
function liKids(el) {
    var out = [];
    var kids = el.childNodes || [];
    for (var i = 0; i < kids.length; i++) if (kids[i].nodeType === 1) out.push(kids[i]);
    return out;
}
function liFind(root, test) {
    var kids = liKids(root);
    for (var i = 0; i < kids.length; i++) {
        if (test(kids[i])) return kids[i];
        var deeper = liFind(kids[i], test);
        if (deeper) return deeper;
    }
    return null;
}
// One entry of a profile list on the server-driven pages.
function liIsEntityItem(el) { return liAttr(el, "componentkey").indexOf("entity-collection-item") === 0; }
// A link to the page that edits one entry (/details/<section>/edit/forms/<id>/): the entry's own text, not navigation.
function liIsEditLink(href) { return /\/details\/[a-z0-9-]+\/edit\//i.test(String(href)); }
// The separator between entries on the details pages: <hr role="presentation">.
function liIsSeparator(el) { return liTag(el) === "HR" && (liAttr(el, "role") === "presentation" || liAttr(el, "role") === "separator" || liAttr(el, "role") === ""); }
// A list with no <li> and no entity marker (education, certifications): entries and separators strictly alternate.
function liSeparatedList(el) {
    var kids = liKids(el);
    var seps = 0;
    var entries = 0;
    for (var i = 0; i < kids.length; i++) {
        if (liIsSeparator(kids[i])) seps++;
        else if (LI_SKIP_TAGS[liTag(kids[i])] !== 1) entries++;
    }
    return seps > 0 && entries === seps + 1;
}
function liClean(s) { return String(s).replace(/\s+/g, " ").trim(); }
function liIsHiddenCopy(el, kids, index) {
    var hidden = false;
    for (var h = 0; h < LI_HIDDEN_COPY.length; h++) if (liHasClass(el, LI_HIDDEN_COPY[h])) hidden = true;
    if (!hidden) return false;
    for (var j = 0; j < index; j++) if (liAttr(kids[j], "aria-hidden") === "true") return true;
    return false;
}
// The plain text of a subtree (a link's label), without the screen-reader copy.
function liPlainText(el) {
    var out = "";
    var all = el.childNodes || [];
    var kids = liKids(el);
    for (var i = 0; i < all.length; i++) {
        var k = all[i];
        if (k.nodeType === 3) { out += k.nodeValue; continue; }
        if (k.nodeType !== 1 || LI_SKIP_TAGS[liTag(k)] === 1) continue;
        if (liIsHiddenCopy(k, kids, kids.indexOf(k))) continue;
        out += " " + liPlainText(k) + " ";
    }
    return liClean(out);
}
function liHeadingLevel(el) {
    var t = liTag(el);
    if (/^H[1-6]$/.test(t)) return parseInt(t.charAt(1), 10);
    if (liAttr(el, "role") === "heading") {
        var lv = parseInt(liAttr(el, "aria-level"), 10);
        return lv >= 1 && lv <= 6 ? lv : 2;
    }
    return 0;
}
function liWhole(s) { var n = parseInt(String(s).replace(/[.,\s]/g, ""), 10); return isFinite(n) && n >= 0 ? n : undefined; }

function liTokenize(root, opts) {
    var separated = !!(opts && opts.separated);
    var tokens = [];
    var line = "";
    function flush() {
        var t = liClean(line);
        line = "";
        if (!t) return;
        var last = tokens[tokens.length - 1];
        if (last && last.t === "x" && last.text === t) return; // the doubled screen-reader copy
        tokens.push({t: "x", text: t});
    }
    function textOf(el) {
        var saved = tokens.length;
        var savedLine = line;
        line = "";
        walk(el, 0, true);
        flush();
        var parts = [];
        for (var i = saved; i < tokens.length; i++) if (tokens[i].t === "x") parts.push(tokens[i].text);
        tokens.length = saved;
        line = savedLine;
        return liClean(parts.join(" "));
    }
    function walk(node, depth, plain) {
        var kids = liKids(node);
        var all = node.childNodes || [];
        for (var i = 0; i < all.length; i++) {
            var k = all[i];
            if (k.nodeType === 3) { line += k.nodeValue; continue; }
            if (k.nodeType !== 1) continue;
            var t = liTag(k);
            // A tab is a button on the real page, so it is told apart before buttons are skipped.
            if (!plain && liAttr(k, "role") === "tab") {
                flush();
                tokens.push({t: "tab", sel: liAttr(k, "aria-selected") === "true"});
                continue;
            }
            if (LI_SKIP_TAGS[t] === 1) continue;
            if (liIsHiddenCopy(k, kids, kids.indexOf(k))) continue;
            if (t === "BR") { flush(); continue; }
            if (!plain) {
                var anchorId = liAttr(k, "id");
                if (anchorId && sectionFromId(anchorId)) { flush(); tokens.push({t: "id", id: anchorId}); }
                var level = liHeadingLevel(k);
                if (level) {
                    flush();
                    var htext = textOf(k);
                    if (htext) tokens.push({t: "h", level: level, text: htext});
                    continue;
                }
                if (t === "LI" || liIsEntityItem(k)) {
                    flush();
                    tokens.push({t: "li", d: depth});
                    walk(k, depth + 1, plain);
                    flush();
                    continue;
                }
                if (t === "A") {
                    var href = liAttr(k, "href");
                    if (href) tokens.push({t: "a", href: href, text: liPlainText(k)});
                    // A "Show all N ..." footer (outside any list item) only navigates: its text is not
                    // part of the section's last entry.
                    if (href && depth === 0 && href.indexOf("/details/") !== -1 && !liIsEditLink(href)) { flush(); continue; }
                }
            }
            // Separated list (details pages, outside any item): each non-separator child is an entry.
            if (!plain && separated && depth === 0 && !LI_INLINE[t] && liSeparatedList(k)) {
                flush();
                var parts = liKids(k);
                for (var q = 0; q < parts.length; q++) {
                    if (liIsSeparator(parts[q]) || LI_SKIP_TAGS[liTag(parts[q])] === 1) continue;
                    tokens.push({t: "li", d: 0});
                    walk({childNodes: [parts[q]]}, 1, plain);
                    flush();
                }
                continue;
            }
            var inline = LI_INLINE[t] === 1;
            if (!inline) flush();
            walk(k, depth, plain);
            if (!inline) flush();
        }
    }
    walk(root, 0, false);
    flush();
    return tokens;
}

function liFindMain(rootEl) {
    return liFind(rootEl, function (el) { return liTag(el) === "MAIN" || liAttr(el, "role") === "main"; }) || rootEl;
}
// LinkedIn puts its unread-notification count at the front of the document title, "(4) Name | LinkedIn": the count
// is not part of any name. Removes it (and the same count from a name read elsewhere).
function liStripCount(s) {
    return String(s === null || s === undefined ? "" : s).replace(/^\s*\(\d+\+?\)\s*/, "");
}
// canonical / og:url / title, wherever they sit outside main.
function liHeadMeta(rootEl, main) {
    var meta = {canonical: "", ogUrl: "", title: ""};
    (function scan(el) {
        var kids = liKids(el);
        for (var i = 0; i < kids.length; i++) {
            var t = liTag(kids[i]);
            if (t === "LINK" && liAttr(kids[i], "rel") === "canonical" && !meta.canonical) meta.canonical = liAttr(kids[i], "href");
            else if (t === "META" && liAttr(kids[i], "property") === "og:url" && !meta.ogUrl) meta.ogUrl = liAttr(kids[i], "content");
            else if (t === "TITLE" && !meta.title) meta.title = liStripCount(liPlainText(kids[i]));
            else if (kids[i] !== main) scan(kids[i]);
        }
    })(rootEl);
    return meta;
}
function liCountItems(main) {
    var n = 0;
    (function walk(el) {
        var kids = liKids(el);
        for (var i = 0; i < kids.length; i++) {
            if (liTag(kids[i]) === "LI" || liIsEntityItem(kids[i]) || liIsSeparator(kids[i])) n++;
            walk(kids[i]);
        }
    })(main);
    return n;
}

// Call arguments: the frozen __packArgs object (strings), else the address fragment
// "#a.name=value&a.other=value" for a bare run.
function liArgs() {
    if (typeof __packArgs === "object" && __packArgs) return __packArgs;
    var out = {};
    if (typeof location !== "undefined" && location && location.hash) {
        var parts = String(location.hash).replace(/^#/, "").split("&");
        for (var i = 0; i < parts.length; i++) {
            var m = /^a\.([a-z_]+)=(.*)$/.exec(parts[i]);
            if (m) out[m[1]] = decodeURIComponent(m[2]);
        }
    }
    return out;
}
function liIntArg(args, name, dflt, lo, hi) {
    var raw = args[name];
    if (raw === undefined || raw === "") return dflt;
    var n = parseInt(raw, 10);
    if (!isFinite(n) || String(n) !== String(raw).trim()) return dflt;
    return Math.max(lo, Math.min(hi, n));
}

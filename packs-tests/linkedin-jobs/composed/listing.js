(function () {
"use strict";
try {
{
const o = window.location.origin;
const p = window.location.pathname;
let here = false;
if (typeof o === "string" && typeof p === "string") {
if (o === "https://www.linkedin.com" && p === "/jobs/") {
here = true;
}
if (o === "https://www.linkedin.com" && p.length >= 13) {
const w = "/jobs/search/";
let i = 0;
while (i < 13 && p[i] === w[i]) {
i += 1;
}
if (i === 13) {
here = true;
}
}
if (o === "https://www.linkedin.com" && p.length >= 18) {
const w = "/jobs/collections/";
let i = 0;
while (i < 18 && p[i] === w[i]) {
i += 1;
}
if (i === 18) {
here = true;
}
}
if (o === "https://www.linkedin.com" && p === "/jobs/search-results") {
here = true;
}
if (o === "https://www.linkedin.com" && p.length >= 21) {
const w = "/jobs/search-results/";
let i = 0;
while (i < 21 && p[i] === w[i]) {
i += 1;
}
if (i === 21) {
here = true;
}
}
}
if (!here) {
return {"elsewhere": true};
}
}
// The postings listed on a jobs page, found by the link to each posting.
// Reads only what the page draws. The guard of crates/packs scans this text, comments included.

// The canonical address of the posting an anchor points to, or "" when it points elsewhere.
// A posting is named in one of two ways: by the path, /jobs/view/<id>, or under /jobs/ by the key currentJobId
// of the query. Only the digits of the id are taken; the address returned is built here and holds nothing else
// of the anchor's own.
function posting(link) {
  let parsed;
  try {
    parsed = new URL(link.href);
  } catch (e) {
    return "";
  }
  if (parsed.protocol !== "https:" || parsed.hostname !== "www.linkedin.com" || parsed.port !== "" || parsed.username !== "") {
    return "";
  }
  const path = parsed.pathname;
  const viewed = /^\/jobs\/view\/([0-9]{1,20})(?:\/|$)/.exec(path);
  if (viewed !== null) {
    return "https://www.linkedin.com/jobs/view/" + viewed[1] + "/";
  }
  if (path.indexOf("/jobs/") !== 0) {
    return "";
  }
  const keyed = parsed.searchParams.get("currentJobId");
  return keyed !== null && /^[0-9]{1,20}$/.test(keyed) ? "https://www.linkedin.com/jobs/view/" + keyed + "/" : "";
}

// An element whose text is never text of the page.
function dropped(el) {
  const tag = el.tagName;
  return tag === "SCRIPT" || tag === "STYLE" || tag === "NOSCRIPT" || tag === "TEMPLATE" || tag === "svg" || tag === "SVG";
}

function tiny(size) {
  return typeof size === "string" && size.endsWith("px") && parseFloat(size) <= 1;
}

// An element the page does not render: its whole subtree is left out.
function unseen(el) {
  if (el.getAttribute("hidden") !== null) {
    return true;
  }
  const drawn = getComputedStyle(el);
  if (drawn.display === "none") {
    return true;
  }
  if (drawn.visibility === "hidden" || drawn.visibility === "collapse") {
    return true;
  }
  return (drawn.position === "absolute" || drawn.position === "fixed") && (tiny(drawn.width) || tiny(drawn.height));
}

function holdsText(node) {
  const kids = node.childNodes;
  for (let i = 0; i < kids.length; i += 1) {
    const kid = kids[i];
    if (kid.nodeType === 3) {
      if (kid.nodeValue.trim() !== "") {
        return true;
      }
    } else if (kid.nodeType === 1 && holdsText(kid)) {
      return true;
    }
  }
  return false;
}

// What one element shows: its rendered lines, the postings it links to, its first heading,
// and how many subtrees holding text were left out because the page does not render them.
function survey(root) {
  const out = { lines: [], links: [], anchors: [], unseen: 0, chars: 0, heading: null };
  const walk = function (el) {
    const kids = el.childNodes;
    for (let i = 0; i < kids.length; i += 1) {
      const kid = kids[i];
      if (kid.nodeType === 3) {
        const text = kid.nodeValue.replace(/\s+/g, " ").trim();
        if (text !== "") {
          out.lines.push(text);
          out.chars += text.length;
        }
      } else if (kid.nodeType === 1) {
        if (dropped(kid)) {
          continue;
        }
        if (unseen(kid)) {
          if (holdsText(kid)) {
            out.unseen += 1;
          }
          continue;
        }
        if (out.heading === null && /^H[1-6]$/.test(kid.tagName)) {
          out.heading = kid;
        }
        if (kid.tagName === "A") {
          const at = posting(kid);
          if (at !== "") {
            out.anchors.push(kid);
            if (out.links.indexOf(at) < 0) {
              out.links.push(at);
            }
          }
        }
        walk(kid);
      }
    }
  };
  walk(root);
  return out;
}

// The text cut to a number of UTF-8 bytes, at a character boundary.
function cut(text, most) {
  const encoder = new TextEncoder();
  let kept = "";
  let used = 0;
  for (const ch of text) {
    const size = encoder.encode(ch).length;
    if (used + size > most) {
      break;
    }
    kept += ch;
    used += size;
  }
  return kept;
}

// The path of an address as a shape. Its first segments, `named` of them, are kept as lower-case letters when
// short: they are the site's own words (jobs, view, collections). Every later segment is a slug or an id, which
// can be a person's or a posting's words, so it is only "#" when all digits and "*" otherwise.
function shape(pathname, named) {
  const parts = pathname.toLowerCase().split("/");
  for (let i = 1; i < parts.length; i += 1) {
    const part = parts[i];
    if (part === "") {
      continue;
    }
    if (i <= named) {
      parts[i] = part.length > 24 ? "*" : part.replace(/[0-9]+/g, "#").replace(/[^a-z_#-]/g, "?");
    } else {
      parts[i] = /^[0-9]+$/.test(part) ? "#" : "*";
    }
  }
  return parts.join("/").slice(0, 60);
}

// Why no posting link was seen: counts, path shapes and attribute names only. Never a text of the page,
// never what a query or an attribute holds. It walks every element, rendered or not, and enters no shadow root.
function probe(body, walked) {
  const counts = { "walked": walked, "visited": 0, "anchors": 0, "jobs": 0, "current": 0, "posting": 0, "jobid": 0, "iframes": 0, "shadows": 0, "buttons": 0 };
  const shapes = [];
  const current = [];
  const others = [];
  const attrs = [];
  const keep = function (list, most, item) {
    if (list.length < most && list.indexOf(item) < 0) {
      list.push(item);
    }
  };
  const stack = [body];
  while (stack.length > 0 && counts.visited < 6000) {
    const el = stack.pop();
    counts.visited += 1;
    const tag = el.tagName;
    if (tag === "A") {
      counts.anchors += 1;
      let parsed = null;
      try {
        parsed = new URL(el.href);
      } catch (e) {
        parsed = null;
      }
      if (parsed !== null) {
        const keyed = parsed.searchParams.has("currentJobId");
        if (keyed) {
          counts.current += 1;
        }
        if (posting(el) !== "") {
          counts.posting += 1;
        }
        const path = parsed.pathname;
        if (parsed.hostname === "www.linkedin.com" && (path === "/jobs" || path.indexOf("/jobs/") === 0)) {
          counts.jobs += 1;
          keep(keyed ? current : shapes, 8, shape(path, 2));
        } else {
          keep(others, 4, shape(path, 1));
        }
      }
    } else if (tag === "IFRAME") {
      counts.iframes += 1;
    }
    if (tag === "BUTTON" || el.getAttribute("role") === "button") {
      counts.buttons += 1;
    }
    if (el.shadowRoot) {
      counts.shadows += 1;
    }
    const names = el.getAttributeNames();
    let ided = false;
    for (let i = 0; i < names.length; i += 1) {
      const attr = names[i].toLowerCase();
      if (attr.indexOf("job") >= 0) {
        keep(attrs, 8, attr.replace(/[^a-z0-9_-]/g, "?").slice(0, 40));
        if (attr.indexOf("job-id") >= 0) {
          ided = true;
        }
      }
    }
    if (ided) {
      counts.jobid += 1;
    }
    const kids = el.children;
    for (let i = kids.length - 1; i >= 0; i -= 1) {
      stack.push(kids[i]);
    }
  }
  return { "counts": counts, "shapes": shapes, "current": current, "others": counts.jobs === 0 ? others : [], "attrs": attrs };
}

// The card of one anchor: the largest element around it that links to that one posting and no other, at most six
// levels up and seven hundred characters. `beside` says the climb ended at an element holding a second posting,
// which is how a card of a list ends; a link of a menu or of a detail pane ends at a bound instead.
function card(el, body) {
  let read = null;
  let beside = false;
  let up = el.parentElement;
  for (let level = 0; level < 6 && up !== null && up !== body && up.tagName !== "MAIN"; level += 1) {
    const got = survey(up);
    if (got.links.length !== 1) {
      beside = true;
      break;
    }
    if (got.chars > 700) {
      break;
    }
    read = got;
    up = up.parentElement;
  }
  if (read === null) {
    read = survey(el);
  }
  return { read: read, beside: beside };
}

// Whether a line of a card says where the work is: it holds a comma ("Lisbon, Portugal"), or one of the words a
// workplace is named by, in English, Portuguese or Spanish ("Brazil (Remote)", "Remoto"). A badge, a count of
// connections or the age of the posting holds neither; a pay line holds a comma and digits, so a comma counts only
// in a line with no digit.
function placed(line) {
  if (line.length > 120) {
    return false;
  }
  return (line.indexOf(",") >= 0 && !/[0-9]/.test(line)) || /(^|[^a-z])(remote|hybrid|on-site|onsite|remoto|remota|hibrido|híbrido|presencial|a distancia)($|[^a-z])/i.test(line);
}

// Whether the line right under the company can stand for the place when no line of the card names one by a comma
// or a workplace word ("United States", "San Francisco Bay Area"): at most 60 bytes, with no digit, and not one of
// the words that mark a card as an advertisement (the list of the older product's reader of posts).
function plain(line) {
  if (/[0-9]/.test(line) || cut(line, 60) !== line) {
    return false;
  }
  return !/^(promoted|promovido|patrocinado|promocionado|anuncio)$/i.test(line);
}

function listing(body) {
  // One entry for each posting, in the order its first rendered anchor is met; several anchors can name one posting.
  const found = [];
  const met = [];
  const stack = [body];
  let visited = 0;
  while (stack.length > 0 && visited < 6000) {
    const el = stack.pop();
    visited += 1;
    if (el.tagName === "A") {
      const at = posting(el);
      if (at !== "") {
        const known = met.indexOf(at);
        if (known < 0) {
          met.push(at);
          found.push({ at: at, els: [el], order: [visited] });
        } else if (found[known].els.length < 6) {
          found[known].els.push(el);
          found[known].order.push(visited);
        }
      }
    }
    const kids = el.children;
    for (let i = kids.length - 1; i >= 0; i -= 1) {
      const kid = kids[i];
      if (dropped(kid) || unseen(kid)) {
        continue;
      }
      stack.push(kid);
    }
  }

  if (met.length === 0) {
    return { "rows": [], "seen": 0, "hidden": 0, "probe": probe(body, visited) };
  }

  // For each posting, the anchor that stands in a list: the first whose card ends beside another posting, else the
  // first. A page can repeat one posting in the links of a menu or of a pane; those do not make the card.
  const picked = [];
  for (let n = 0; n < found.length && n < 40; n += 1) {
    const entry = found[n];
    let best = null;
    for (let i = 0; i < entry.els.length; i += 1) {
      const got = card(entry.els[i], body);
      if (best === null || got.beside) {
        best = { at: entry.at, el: entry.els[i], read: got.read, order: entry.order[i] };
      }
      if (got.beside) {
        break;
      }
    }
    picked.push(best);
  }
  picked.sort(function (a, b) {
    return a.order - b.order;
  });

  const rows = [];
  let unseenInCards = 0;
  for (let n = 0; n < picked.length && rows.length < 20; n += 1) {
    const link = picked[n];
    const read = link.read;
    // The title: the card's heading; without one, the first line of the first anchor to the posting that shows
    // text (a logo's anchor shows none, and an anchor can wrap the whole card).
    let heading = read.heading !== null ? survey(read.heading).lines : [];
    if (heading.length === 0) {
      const named = read.anchors.concat([link.el]);
      for (let i = 0; i < named.length && heading.length === 0; i += 1) {
        const lines = survey(named[i]).lines;
        if (lines.length > 0) {
          heading = [lines[0]];
        }
      }
    }
    const title = heading.join(" ");
    if (title === "") {
      continue;
    }
    let company = "";
    let place = "";
    let under = null;
    for (let i = 0; i < read.lines.length; i += 1) {
      const line = read.lines[i];
      if (line === title || heading.indexOf(line) >= 0) {
        continue;
      }
      if (company === "") {
        if (line.length >= 2 && line.length <= 120) {
          company = line;
        }
      } else {
        if (under === null) {
          under = line;
        }
        if (placed(line)) {
          // The first line after the company that names a place; a line between them that names none is passed over.
          place = line;
          break;
        }
      }
    }
    if (place === "" && under !== null && plain(under)) {
      // No line names a place by a comma or a workplace word: the line right under the company stands for it.
      place = under;
    }
    unseenInCards += read.unseen;
    rows.push({ "title": cut(title, 160), "company": cut(company, 100), "place": cut(place, 100), "url": link.at });
  }
  return { "rows": rows, "seen": met.length, "hidden": unseenInCards };
}
return (
listing(document.body)
);
} catch (e) {
return {"failed": true};
}
})()

// Copied from an earlier application of the same author (its sites/linkedin/lib/entries.js at 6210583; operator, 2026-11-25: the hunter reads a LinkedIn profile's experience and current company). Unchanged below this line.
// social/linkedin lib/entries.js -- turning the tokens of one section into entries. Plain function
// declarations; liClean, liWhole and the token shapes come from lib/dom.js.
//
// An ENTRY is {d, lines, links}: one list item, its lines of text in order and the links inside it. The readers
// below map lines to fields BY POSITION and by the SHAPE of a line (a year and a dash is a date range; a comma or
// "Remote" is a place), never by an English label, so Portuguese and Spanish pages read the same way. Where a
// label is the only signal (endorsements, credential id) the English, Portuguese and Spanish forms are listed.
// Nothing is guessed: a field the page does not show is absent.

function liCollectEntries(tokens, keepOrphans) {
    var entries = [];
    for (var i = 0; i < tokens.length; i++) {
        var tk = tokens[i];
        if (tk.t === "li") entries.push({d: tk.d, lines: [], links: []});
        else if (tk.t === "x") {
            if (!entries.length) {
                if (!keepOrphans) continue;
                entries.push({d: 0, lines: [], links: []});
            }
            entries[entries.length - 1].lines.push(tk.text);
        } else if (tk.t === "a" && entries.length) entries[entries.length - 1].links.push(tk);
    }
    // A line that is only the label of a link to another site ("Show credential") is navigation, not content.
    for (var j = 0; j < entries.length; j++) {
        var labels = [];
        for (var l = 0; l < entries[j].links.length; l++) {
            var lk = entries[j].links[l];
            if ((liIsExternal(lk.href) || liUnwrapRedirect(lk.href) || liIsSkillLink(lk.href)) && lk.text) labels.push(lk.text);
        }
        if (labels.length) entries[j].lines = entries[j].lines.filter(function (line) { return labels.indexOf(line) === -1; });
    }
    return entries.filter(function (e) { return e.lines.length > 0; });
}
function liIsExternal(href) { return /^https:\/\//i.test(href) && !/^https:\/\/([a-z0-9-]+\.)*linkedin\.com\//i.test(href); }
// The address behind /safety/go/?url=<encoded>, or "".
function liUnwrapRedirect(href) {
    var m = /^(?:https:\/\/www\.linkedin\.com)?\/safety\/go\/?\?(?:[^#]*&)?url=([^&#]+)/i.exec(String(href));
    if (!m) return "";
    var target = "";
    try { target = decodeURIComponent(m[1]); } catch (e) { return ""; }
    return /^https:\/\//i.test(target) ? target : "";
}
// The "Skills: A, B, +3 skills" line links to an overlay: a summary, not a field.
function liIsSkillLink(href) { return /\/overlay\/[^/]+\/skill-associations/i.test(String(href)); }

// ---- dates and places -------------------------------------------------------------------------
var LI_TYPES = ["full-time", "part-time", "self-employed", "freelance", "contract", "internship", "apprenticeship", "seasonal", "temporary",
    "tempo integral", "meio periodo", "autonomo", "estagio", "temporario", "trainee", "aprendiz",
    "jornada completa", "media jornada", "autonomo", "practicas", "temporal", "contrato", "freelancer"];
function liIsType(s) { return LI_TYPES.indexOf(liFold(s)) !== -1; }
var LI_ONGOING = /(^|[^a-z])(present|presente|atual|atualmente|o momento|actualidad|actualmente|la actualidad)($|[^a-z])/;
function liIsOngoing(s) { return LI_ONGOING.test(liFold(s)); }
function liIsDates(line) {
    if (line.length > 80) return false;
    var yearOrNow = /\d{4}/.test(line) || liIsOngoing(line);
    if (!yearOrNow) return false;
    return /\s+-\s+|[–—]/.test(line) || /^([A-Za-zÀ-ÿ.]+\s+){0,2}\d{4}$/.test(line.trim());
}
function liSplitDates(line) {
    var out = {};
    var parts = line.split(" · ");
    var range = parts[0];
    if (parts.length > 1 && parts[1].trim()) out.duration = parts[1].trim();
    var m = /\s+-\s+|\s*[–—]\s*/.exec(range);
    if (m) {
        var a = range.slice(0, m.index).trim();
        var b = range.slice(m.index + m[0].length).trim();
        if (a) out.start = a;
        if (b) out.end = b;
    } else if (range.trim()) {
        out.start = range.trim();
    }
    return out;
}
function liLooksLikePlace(line) {
    if (line.length > 80 || /\.$/.test(line)) return false;
    return line.indexOf(",") !== -1 || /\b(remote|hybrid|on-site|onsite|remoto|hibrido|híbrido|presencial|a distancia)\b/i.test(line);
}
function liPut(obj, k, v, max) {
    if (v === undefined || v === null || v === "") return;
    var s = String(v);
    if (s.length > max) { liTruncated.flag = true; s = s.slice(0, max); }
    obj[k] = s;
}
// The reader's own "something was cut" flag, shared by every reader below.
var liTruncated = {flag: false};
function liCap(s, n) {
    if (s.length > n) { liTruncated.flag = true; return s.slice(0, n); }
    return s;
}
function liFirstLink(links, pattern) {
    for (var i = 0; i < links.length; i++) {
        var h = links[i].href;
        if (h.charAt(0) === "/") h = "https://www.linkedin.com" + h;
        var base = h.split("?")[0].split("#")[0];
        if (pattern.test(base) && base.indexOf("https://") === 0) return base;
    }
    return "";
}
// An address outside LinkedIn (a project, a publication or a credential link).
function liExternalLink(links) {
    for (var i = 0; i < links.length; i++) {
        var h = links[i].href;
        var wrapped = liUnwrapRedirect(h);
        if (wrapped) return wrapped.split("#")[0];
        if (liIsExternal(h)) return h.split("#")[0];
    }
    return "";
}
var LI_ASSOCIATED = /^(associated with|associado (a|ao|à)|asociado (con|a))\s+/i;

// ---- experience -------------------------------------------------------------------------------
function liParseRole(lines, ctx) {
    var e = {};
    var rest = lines.slice(1);
    var dateAt = -1;
    for (var d = 0; d < rest.length; d++) if (liIsDates(rest[d])) { dateAt = d; break; }
    liPut(e, "title", lines[0], 300);
    // The line right after the title, unless it is the dates: "Company · Type", "Company" or "Type".
    if (rest.length && dateAt !== 0) {
        var parts = rest[0].split(" · ");
        if (liIsType(parts[0])) liPut(e, "employment_type", parts[0].trim(), 80);
        else {
            liPut(e, "company", parts[0].trim(), 300);
            if (parts.length > 1 && liIsType(parts[1])) liPut(e, "employment_type", parts[1].trim(), 80);
        }
    }
    if (!e.company && ctx && ctx.company) e.company = ctx.company;
    var from = 1;
    if (dateAt >= 0) {
        var dt = liSplitDates(rest[dateAt]);
        liPut(e, "start", dt.start, 80);
        liPut(e, "end", dt.end, 80);
        liPut(e, "duration", dt.duration, 80);
        from = dateAt + 1;
        if (from < rest.length && liLooksLikePlace(rest[from])) { liPut(e, "location", rest[from], 200); from++; }
    } else {
        from = rest.length && (e.company || e.employment_type) ? 1 : 0;
    }
    var more = rest.slice(from);
    if (more.length) liPut(e, "description", more.join("\n"), 10000);
    return e;
}
// A depth-0 item followed by deeper items is an employer header (one company, several roles): its company
// is carried onto its roles and it is not an entry itself.
function liReadExperience(entries) {
    var out = [];
    var ctx = null;
    for (var i = 0; i < entries.length; i++) {
        var en = entries[i];
        var nextDeeper = i + 1 < entries.length && entries[i + 1].d > en.d;
        if (en.d === 0) ctx = null;
        if (nextDeeper) {
            ctx = {company: en.lines[0], url: liFirstLink(en.links, /\/company\/|\/school\/|\/showcase\//)};
            continue;
        }
        var grouped = en.d > 0 && ctx;
        var role = liParseRole(en.lines, grouped ? ctx : null);
        var own = liFirstLink(en.links, /\/company\/|\/school\/|\/showcase\//);
        if (own) role.company_url = own;
        else if (grouped && ctx.url) role.company_url = ctx.url;
        if (grouped) role.grouped = true;
        if (role.title || role.company) out.push(role);
    }
    return out;
}

// ---- the other lists --------------------------------------------------------------------------
function liReadEducation(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var ed = entries[i].lines;
        var school = {};
        liPut(school, "school", ed[0], 300);
        var url = liFirstLink(entries[i].links, /\/school\/|\/company\//);
        if (url) school.school_url = url;
        var rest = ed.slice(1);
        var used = {};
        for (var r = 0; r < rest.length && r < 3; r++) {
            if (liIsDates(rest[r])) {
                var dd = liSplitDates(rest[r]);
                liPut(school, "start", dd.start, 80);
                liPut(school, "end", dd.end, 80);
                used[r] = 1;
            } else if (r === 0) {
                var comma = rest[r].split(", ");
                if (comma.length === 2) { liPut(school, "degree", comma[0], 300); liPut(school, "field", comma[1], 300); }
                else liPut(school, "degree", rest[r], 300);
                used[r] = 1;
            }
        }
        var more = [];
        for (var m = 0; m < rest.length; m++) if (!used[m]) more.push(rest[m]);
        if (more.length) liPut(school, "description", more.join("\n"), 10000);
        if (school.school) out.push(school);
    }
    return out;
}
var LI_ENDORSE = /(endorsement|endorse|recomenda|avalia|valida|apoyo|apoio)/i;
// The skills details page draws its rows in a lazy column with no <li>, no entity marker and no usable separator: the
// collector then hands over ONE entry holding every line. A skill is a name line followed by attribute lines
// (endorsements, "Associated with ...", "N experiences at ..."); the tab labels above the list ("All", "Industry
// knowledge", ...) are not skills. Splitting the lines by what each one IS keeps the page's own order.
var LI_SKILL_TABS = ["all", "industry knowledge", "tools & technologies", "tools and technologies", "interpersonal skills", "languages",
    "todas", "todos", "todo", "conhecimento do setor", "ferramentas e tecnologias", "habilidades interpessoais", "idiomas",
    "conocimientos del sector", "herramientas y tecnologias", "herramientas y tecnologías", "habilidades interpersonales"];
var LI_SKILL_ATTR = /^(\d[\d.,]*\s|\+\s*\d|endorsed by|endorsement|endorsements|recomendad|avaliad|validad|apoyad|apoiad|passed |show all|show more|ver todas|mostrar|associated with|associado |asociado )/i;
function liSkillLinesToEntries(lines) {
    var out = [];
    var started = false;
    for (var i = 0; i < lines.length; i++) {
        var line = lines[i];
        var folded = liFold(line);
        if (!started && LI_SKILL_TABS.indexOf(folded) !== -1) continue;
        var attr = LI_SKILL_ATTR.test(line) || LI_ASSOCIATED.test(line) || /^\d+\s+\S+\s+(at|em|en)\s/i.test(line);
        if (attr) { if (out.length) out[out.length - 1].lines.push(line); continue; }
        started = true;
        out.push({d: 0, lines: [line], links: []});
    }
    return out;
}
function liReadSkills(entries) {
    if (entries.length === 1 && entries[0].lines.length > 1) entries = liSkillLinesToEntries(entries[0].lines);
    var names = [];
    var detail = [];
    for (var i = 0; i < entries.length; i++) {
        var lines = entries[i].lines;
        var name = liCap(lines[0], 200);
        var item = {name: name};
        for (var j = 1; j < lines.length; j++) {
            var m = /^(\d[\d.,]*)\s/.exec(lines[j]);
            if (m && LI_ENDORSE.test(lines[j]) && liWhole(m[1]) !== undefined) { item.endorsements = liWhole(m[1]); break; }
        }
        if (names.indexOf(name) === -1) { names.push(name); detail.push(item); }
    }
    return {names: names, detail: detail};
}
var LI_CRED_ID = /^(credential id|id da credencial|id de (la )?credencial|número da credencial)\s*:?\s*(.+)$/i;
function liReadCertifications(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var cl = entries[i].lines;
        var cert = {name: liCap(cl[0], 300)};
        var issuedAt = -1;
        for (var q = 1; q < cl.length; q++) if (/\d{4}/.test(cl[q]) && cl[q].length <= 120 && !LI_CRED_ID.test(cl[q])) { issuedAt = q; break; }
        if (cl.length > 1 && issuedAt !== 1 && !LI_CRED_ID.test(cl[1])) liPut(cert, "issuer", cl[1], 300);
        if (issuedAt > 0) {
            liPut(cert, "issued", cl[issuedAt], 120);
            var parts = cl[issuedAt].split(" · ");
            if (parts.length > 1 && /\d{4}|\bnever\b|sem expira|no caduca/i.test(parts[1])) liPut(cert, "expires", parts[1].trim(), 120);
        }
        for (var c = 1; c < cl.length; c++) {
            var cm = LI_CRED_ID.exec(cl[c]);
            if (cm) { liPut(cert, "credential_id", cm[3], 200); break; }
        }
        var link = liExternalLink(entries[i].links);
        if (link) cert.credential_url = link;
        out.push(cert);
    }
    return out;
}
function liReadLanguages(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var ll = entries[i].lines;
        var lang = {name: liCap(ll[0], 100)};
        if (ll.length > 1) liPut(lang, "proficiency", ll[1], 200);
        out.push(lang);
    }
    return out;
}
function liReadProjects(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var lines = entries[i].lines;
        var p = {name: liCap(lines[0], 300)};
        var desc = [];
        for (var j = 1; j < lines.length; j++) {
            if (!p.start && liIsDates(lines[j])) { var dt = liSplitDates(lines[j]); liPut(p, "start", dt.start, 80); liPut(p, "end", dt.end, 80); }
            else if (LI_ASSOCIATED.test(lines[j]) && !p.associated_with) liPut(p, "associated_with", lines[j].replace(LI_ASSOCIATED, ""), 300);
            else desc.push(lines[j]);
        }
        if (desc.length) liPut(p, "description", desc.join("\n"), 10000);
        var url = liExternalLink(entries[i].links);
        if (url) p.url = url;
        out.push(p);
    }
    return out;
}
function liReadVolunteering(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var lines = entries[i].lines;
        var v = {};
        liPut(v, "role", lines[0], 300);
        var dateAt = -1;
        for (var d = 1; d < lines.length; d++) if (liIsDates(lines[d])) { dateAt = d; break; }
        if (lines.length > 1 && dateAt !== 1) liPut(v, "organization", lines[1].split(" · ")[0], 300);
        if (dateAt > 0) {
            var dt = liSplitDates(lines[dateAt]);
            liPut(v, "start", dt.start, 80);
            liPut(v, "end", dt.end, 80);
            liPut(v, "duration", dt.duration, 80);
        }
        var from = dateAt > 0 ? dateAt + 1 : (v.organization ? 2 : 1);
        if (lines.length > from) liPut(v, "description", lines.slice(from).join("\n"), 10000);
        if (v.role) out.push(v);
    }
    return out;
}
// "Issued by Acme · Jan 2022" / "Acme · Jan 2022": the part with a year is the date, the other the issuer.
function liIssuerAndDate(line) {
    var res = {};
    var parts = line.split(" · ");
    for (var i = 0; i < parts.length; i++) {
        var p = parts[i].trim();
        if (/\d{4}/.test(p) && !res.date) res.date = p;
        else if (!res.issuer) res.issuer = p.replace(/^(issued by|emitido por|expedido por|emitido por la)\s+/i, "");
    }
    return res;
}
function liReadHonors(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var lines = entries[i].lines;
        var h = {title: liCap(lines[0], 300)};
        var from = 1;
        if (lines.length > 1 && lines[1].length <= 200) {
            var id = liIssuerAndDate(lines[1]);
            liPut(h, "issuer", id.issuer, 300);
            liPut(h, "date", id.date, 120);
            from = 2;
        }
        if (lines.length > from) liPut(h, "description", lines.slice(from).join("\n"), 10000);
        out.push(h);
    }
    return out;
}
function liReadCourses(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var lines = entries[i].lines;
        var c = {name: liCap(lines[0], 300)};
        for (var j = 1; j < lines.length; j++) {
            var nm = /^(course number|número do curso|número del curso)\s*:?\s*(.+)$/i.exec(lines[j]);
            if (nm) liPut(c, "number", nm[2], 120);
            else if (LI_ASSOCIATED.test(lines[j])) liPut(c, "associated_with", lines[j].replace(LI_ASSOCIATED, ""), 300);
        }
        out.push(c);
    }
    return out;
}
function liReadPublications(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var lines = entries[i].lines;
        var p = {title: liCap(lines[0], 300)};
        var from = 1;
        if (lines.length > 1 && lines[1].length <= 200) {
            var id = liIssuerAndDate(lines[1]);
            liPut(p, "publisher", id.issuer, 300);
            liPut(p, "date", id.date, 120);
            from = 2;
        }
        if (lines.length > from) liPut(p, "description", lines.slice(from).join("\n"), 10000);
        var url = liExternalLink(entries[i].links);
        if (url) p.url = url;
        out.push(p);
    }
    return out;
}
// One recommendation: the author (name, headline, profile link), the line that says when and how they
// worked together (the first short line with a year), then the text.
function liReadRecommendations(entries) {
    var out = [];
    for (var i = 0; i < entries.length; i++) {
        var lines = entries[i].lines;
        var r = {};
        liPut(r, "author_name", lines[0], 300);
        var author = liFirstLink(entries[i].links, /\/in\/[^/]+\/?$/);
        if (author) r.author_url = author;
        var from = 1;
        if (lines.length > 1 && !/\d{4}/.test(lines[1])) { liPut(r, "author_headline", lines[1], 500); from = 2; }
        if (lines.length > from && lines[from].length <= 240 && /\d{4}/.test(lines[from])) { liPut(r, "context", lines[from], 240); from++; }
        if (lines.length > from) liPut(r, "text", lines.slice(from).join("\n"), 10000);
        if (r.author_name) out.push(r);
    }
    return out;
}

// Copied from an earlier application of the same author (its sites/linkedin/lib/sections.js at 6210583; operator, 2026-11-25: the hunter reads a LinkedIn profile's experience and current company). Unchanged below this line.
// social/linkedin lib/sections.js -- which profile section is this? Plain function declarations.
//
// A section is recognised by STRUCTURE first (language-independent): the card's anchor id, then its own
// /details/<segment>/ link, only then the heading text (English, Portuguese, Spanish). On a details page the URL
// segment alone names it.

var LI_SECTIONS = [
    {key: "about", ids: ["about"], heads: ["about", "sobre", "acerca de", "informacion"]},
    {key: "experience", seg: ["experience"], ids: ["experience"], heads: ["experience", "experiencia", "experience professionnelle"]},
    {key: "education", seg: ["education"], ids: ["education"], heads: ["education", "formacao academica", "formacao", "educacao", "educacion", "formacion"]},
    {key: "skills", seg: ["skills"], ids: ["skills"], heads: ["skills", "competencias", "habilidades", "aptitudes"]},
    {key: "certifications", seg: ["certifications", "licenses-and-certifications", "licenses", "certificates"], ids: ["licenses_and_certifications", "certifications", "licenses"],
        heads: ["licenses & certifications", "licenses and certifications", "certifications", "licencas e certificados", "licencas e certificacoes", "certificacoes", "certificados", "licencias y certificaciones", "certificaciones", "licencias y certificados"]},
    {key: "languages", seg: ["languages"], ids: ["languages"], heads: ["languages", "idiomas"]},
    {key: "projects", seg: ["projects"], ids: ["projects"], heads: ["projects", "projetos", "proyectos"]},
    {key: "volunteering", seg: ["volunteering-experiences", "volunteering-experience", "volunteer-experiences", "volunteering"], ids: ["volunteering_experience", "volunteer_experience", "volunteering_experiences", "volunteering"],
        heads: ["volunteer experience", "volunteering", "volunteering experience", "volunteer work", "experiencia de voluntariado", "voluntariado", "trabalho voluntario"]},
    {key: "honors", seg: ["honors", "honors-and-awards", "awards"], ids: ["honors_and_awards", "honors", "awards"],
        heads: ["honors & awards", "honors and awards", "honors", "awards", "premios e reconhecimentos", "premios e honrarias", "honras e premios", "honores y premios", "premios y reconocimientos", "reconhecimentos"]},
    {key: "courses", seg: ["courses"], ids: ["courses"], heads: ["courses", "cursos"]},
    {key: "publications", seg: ["publications"], ids: ["publications"], heads: ["publications", "publicacoes", "publicaciones"]},
    {key: "recommendations", seg: ["recommendations"], ids: ["recommendations"], heads: ["recommendations", "recomendacoes", "recomendaciones"]}
];
// The sections that have a /details/ page and a list of entries, in the order a profile shows them.
var LI_DETAIL_KEYS = ["experience", "education", "skills", "certifications", "languages", "projects", "volunteering", "honors", "courses", "publications", "recommendations"];

function liFold(text) {
    var s = String(text).toLowerCase().replace(/[‘’]/g, "'");
    return (s.normalize ? s.normalize("NFD") : s).replace(/[̀-ͯ]/g, "").replace(/\s+/g, " ").trim();
}
function liInList(list, value) {
    for (var i = 0; list && i < list.length; i++) if (list[i] === value) return true;
    return false;
}
function sectionFromId(id) {
    var v = String(id).toLowerCase();
    for (var i = 0; i < LI_SECTIONS.length; i++) if (liInList(LI_SECTIONS[i].ids, v)) return LI_SECTIONS[i].key;
    return "";
}
function sectionFromSegment(seg) {
    var v = String(seg).toLowerCase();
    for (var i = 0; i < LI_SECTIONS.length; i++) if (liInList(LI_SECTIONS[i].seg, v)) return LI_SECTIONS[i].key;
    return "";
}
function liSectionSegments(key) {
    for (var i = 0; i < LI_SECTIONS.length; i++) if (LI_SECTIONS[i].key === key) return LI_SECTIONS[i].seg || [];
    return [];
}
function sectionFromHeading(text) {
    var v = liFold(text);
    for (var i = 0; i < LI_SECTIONS.length; i++) if (liInList(LI_SECTIONS[i].heads, v)) return LI_SECTIONS[i].key;
    return "";
}
// The /details/ segment of a link, or "".
function detailsSegment(href) {
    var m = /\/details\/([a-z0-9-]+)/i.exec(String(href));
    return m ? m[1].toLowerCase() : "";
}
// The https address of a link under /in/ without query or fragment (the recommendations tab index is kept), else "".
function liProfileLink(href) {
    var h = String(href);
    if (h.charAt(0) === "/") h = "https://www.linkedin.com" + h;
    var m = /^(https:\/\/www\.linkedin\.com\/in\/[^?#]*)(\?[^#]*)?/.exec(h);
    if (!m) return "";
    var tab = m[2] ? /[?&]detailScreenTabIndex=(\d)/.exec(m[2]) : null;
    return m[1] + (tab ? "?detailScreenTabIndex=" + tab[1] : "");
}

// The cards the server-driven pages PROMISE and have not drawn: a lazy column leaves each container empty until it is
// scrolled near, so a section absent from the markup is not a section the member lacks. Structural markers:
//   componentkey="profile_top_card_<section>_lazy_anchor_<slug>"  a named section
//   id="profileCards<Section>Only<slug>"                           the same card's container
//   id="profileCardsBelowActivity..."                              an unnamed container for the rest
// Returns {named: [section keys], anonymous: N (unnamed, still empty), pending: M (every container still empty)}.
function liLazyCards(main) {
    var named = [];
    var anonymous = 0;
    var pending = 0;
    function note(key) { if (key && named.indexOf(key) === -1) named.push(key); }
    (function walk(el) {
        var kids = liKids(el);
        for (var i = 0; i < kids.length; i++) {
            var k = kids[i];
            var ck = liAttr(k, "componentkey");
            var id = liAttr(k, "id");
            var m = /^profile_top_card_([a-z]+)_lazy_anchor/.exec(ck);
            if (m) note(sectionFromSegment(m[1]));
            var cm = /^profileCards([A-Z][a-z]+)Only/.exec(id);
            if (cm) {
                note(sectionFromSegment(cm[1].toLowerCase()));
                if (liPlainText(k) === "") pending++;
            } else if (/^profileCardsBelowActivity/.test(id) && liPlainText(k) === "") {
                anonymous++;
                pending++;
            }
            walk(k);
        }
    })(main);
    return {named: named, anonymous: anonymous, pending: pending};
}

// Empty lazy mounts (data-lazy-mount-id): promised, not drawn.
function liLazyMounts(main) {
    var pending = 0;
    (function walk(el) {
        var kids = liKids(el);
        for (var i = 0; i < kids.length; i++) {
            if (liAttr(kids[i], "data-lazy-mount-id") && liPlainText(kids[i]) === "") pending++;
            walk(kids[i]);
        }
    })(main);
    return pending;
}
// LinkedIn's empty state: a heading inside the content (a populated page has none), in any language.
function liHasEmptyState(tokens) {
    for (var i = 0; i < tokens.length; i++) if (tokens[i].t === "h" && tokens[i].level >= 2 && tokens[i].level <= 3) return true;
    return false;
}

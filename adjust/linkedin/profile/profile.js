// Copied from an earlier application of the same author (its sites/linkedin/extract/profile.js at 6210583; operator, 2026-11-25: the hunter reads a LinkedIn profile's experience and current company). Unchanged below this line.
// linkedin profile -- a member profile (/in/<slug>/) or one of its /details/<section>/ pages as structured data.
//
// One expression: an immediately-invoked function whose value is the result, or a Promise of it. DOM reads
// only: no network, no storage, no writes to the page, no dynamic code (the service's static guard refuses
// all of those). It is delivered with lib/dom.js, lib/sections.js, lib/entries.js and lib/state.js in front
// of it, in that order; the page is walked by hand so the same code runs in a browser and in the fixture
// parser.
//
// Output satisfies sites/outputs/social.profile.schema.json (1.1.0). Three kinds of
// page, told apart by the ADDRESS the tab is on (not by any text):
//   profile   /in/<slug>/            the top card and whatever sections the page lists inline. This is the
//                                    0.1.0 reading, unchanged: name, headline, location, about, counts and
//                                    the sections allow-listed in lib/sections.js. Synchronous.
//   full      the same page with  mode=full  (intents profile_full / me_full): the page is first scrolled in
//                                    bounded steps (pack.scrollStep + pack.sleep) so lazily loaded
//                                    sections render, then read; the output also carries `details_pages`,
//                                    the "Show all" pages to read next, and sections_missing says why each
//                                    section is not complete. Asynchronous.
//   details   /in/<slug>/details/<segment>/   ONE section's own page: the same scroll, then every list item
//                                    of that section. The section comes from the URL segment, so the page
//                                    language does not matter. Asynchronous.
// A page that is not a profile at all is reported by `state` (auth_required, rate_limited, not_found,
// not_rendered), never guessed into a profile; `limited` marks a profile the viewer sees in part.
//
// Arguments (strings, from the route): mode (full), steps (0-20, scroll steps; default 0 for profile, 5 for
// full and details; the run is also bounded by max_runtime_ms), max_items (1-100, per list), max_sections (1-12, details pages named), section (the
// details segment, for a bare run), tab (recommendations: 0 received, 1 given).
//
// Reading rules for a profile page are the 0.1.0 rules: the main area is tokenised; the name is the first named
// level-1 heading in main, else the first level-2 heading; the top card is the lines between the name and the first
// level-2 heading; the headline is its first non-noise line; the location is the nearest non-noise line before
// "Contact info", else the first line after the headline with a comma; a section runs to the next level-2 heading;
// every heading is in sections_seen and every unmapped one in omitted. Not read, on purpose: contact info, the
// viewer's own activity, other people's cards. Nothing is guessed.
(function () {
    "use strict";

    var ARGS = liArgs();
    var rootEl = document.documentElement || document;
    var hasLoc = typeof location === "object" && location;
    var canScroll = typeof pack === "object" && pack && typeof pack.sleep === "function" && typeof pack.scrollStep === "function";
    var WANT_FULL = ARGS.mode === "full";
    var MAX_ITEMS = liIntArg(ARGS, "max_items", 100, 1, 100);
    var MAX_SECTIONS = liIntArg(ARGS, "max_sections", 12, 1, 12);
    var SCHEMA_MAX = {experience: 100, education: 50, skills: 100, certifications: 50, languages: 50, projects: 100,
        volunteering: 100, honors: 100, courses: 100, publications: 100, recommendations: 100};

    // ---- the scroll that loads lazy lists ----------------------------------------------------------
    // Promised and not drawn: lazy cards, and on a details page empty lazy mounts.
    // A details page with no entry yet and no empty state is a page whose list has not been drawn (the host starts the run as soon as
    // the page's frame is there, and the list mounts a moment later): that is "promised, not drawn" too, so the run waits for it.
    function pendingNow() {
        var m = liFindMain(rootEl);
        var undrawn = 0;
        if (isDetailsPage) {
            undrawn = liLazyMounts(m);
            if (liCountItems(m) === 0 && !liHasEmptyState(liTokenize(m, {separated: true}))) undrawn++;
        }
        return liLazyCards(m).pending + undrawn;
    }
    // Stops when the list stops growing for two quiet steps (four while something is undrawn) or at the budget.
    function settle(limit) {
        var used = 0;
        var stable = 0;
        var growing = false;
        var last = liCountItems(liFindMain(rootEl));
        var lastPending = pendingNow();
        function quiet() { return lastPending === 0 ? 2 : 4; }
        function step() {
            if (used >= limit || stable >= quiet()) return Promise.resolve({used: used, growing: growing && stable < quiet()});
            used++;
            return pack.scrollStep().then(function () {
                return pack.sleep(1000 + Math.floor(Math.random() * 500));
            }).then(function () {
                var now = liCountItems(liFindMain(rootEl));
                var pend = pendingNow();
                if (now === last && pend === lastPending) { stable++; growing = false; } else { stable = 0; growing = true; }
                last = now;
                lastPending = pend;
                return step();
            });
        }
        return step().catch(function () { return {used: used, growing: true}; });
    }

    function locPath(meta) {
        if (hasLoc && location.pathname) return String(location.pathname);
        var m = /^https:\/\/[^/]+(\/[^?#]*)/.exec(meta.canonical || meta.ogUrl || "");
        return m ? m[1] : "";
    }
    function stripAddress(u) { return String(u).split("?")[0].split("#")[0]; }

    // ---- an output for a page that is not a profile -------------------------------------------------
    function blank(st, meta, pageKind, slug) {
        var here = hasLoc && String(location.href).indexOf("https://") === 0 ? stripAddress(location.href) : (stripAddress(meta.canonical || meta.ogUrl || "") || "https://www.linkedin.com/");
        var out = {url: here};
        if (slug) out.slug = slug;
        out.state = st.state;
        if (st.reason) out.reason = st.reason;
        if (st.retry_after_ms) out.retry_after_ms = st.retry_after_ms;
        out.page = pageKind;
        out.experience = []; out.education = []; out.skills = []; out.certifications = []; out.languages = [];
        out.counts = {}; out.sections_seen = []; out.truncated = false; out.omitted = [];
        out.sections_missing = []; out.pages_visited = [here];
        return out;
    }

    // ---- one reading of the page as it is now -------------------------------------------------------
    function build(scroll) {
        liTruncated.flag = false;
        var main = liFindMain(rootEl);
        var meta = liHeadMeta(rootEl, main);
        var path = locPath(meta);
        var dm = /^\/in\/([^/]+)\/details\/([^/?#]+)/.exec(path);
        var tokens = liTokenize(main, {separated: !!dm});
        var kind = dm ? "details" : (WANT_FULL ? "full" : "profile");
        var detailsKey = dm ? sectionFromSegment(dm[2]) : "";
        var pageKind = dm ? "details:" + (detailsKey || dm[2]) : kind;
        var i;

        // The name.
        var nameAt = -1;
        var name = "";
        if (!dm) {
            for (i = 0; i < tokens.length && nameAt < 0; i++) if (tokens[i].t === "h" && tokens[i].level === 1) nameAt = i;
            for (i = 0; i < tokens.length && nameAt < 0; i++) if (tokens[i].t === "h" && tokens[i].level === 2) nameAt = i;
            if (nameAt >= 0) name = liCap(tokens[nameAt].text, 300);
        } else {
            name = detailsName(main, meta, dm[1]);
        }

        var st = liDetectState({path: path, title: meta.title, rootEl: rootEl, tokens: tokens, name: name});
        if (st.state === "auth_required" || st.state === "rate_limited" || st.state === "not_found") {
            return blank(st, meta, pageKind, dm ? dm[1] : "");
        }

        // The address and the slug.
        var url;
        var slug;
        var visited;
        if (dm) {
            slug = dm[1];
            var canon = /\/in\/([^/]+)/.exec(stripAddress(meta.canonical || meta.ogUrl || ""));
            if (slug === "me" && canon) slug = canon[1];
            url = "https://www.linkedin.com/in/" + slug + "/";
            visited = (hasLoc && liProfileLink(location.href)) || url;
        } else {
            url = stripAddress(meta.canonical || meta.ogUrl || (hasLoc ? String(location.href) : ""));
            var sm = /\/in\/([^/]+)/.exec(url);
            if (nameAt < 0 || !sm || url.indexOf("https://") !== 0) {
                if (kind === "profile") return null; // the 0.1.0 answer for a page that is not a profile
                return blank({state: "not_rendered", reason: nameAt < 0 ? "no profile heading rendered" : "the page is not a profile address"}, meta, pageKind, "");
            }
            slug = sm[1];
            visited = url;
        }

        var out = {url: url, slug: slug};
        var seen = [];
        var omitted = [];
        function addUnique(list, value, max) {
            if (list.indexOf(value) !== -1) return;
            if (list.length >= max) { liTruncated.flag = true; return; }
            list.push(value);
        }

        // ---- top card (profile and full) ----
        var counts = {};
        var countsShown = {};
        var headline = "";
        var place = "";
        var contactLink = false;
        var firstSection = tokens.length;
        if (!dm) {
            for (i = nameAt + 1; i < tokens.length; i++) {
                if (tokens[i].t === "h" && tokens[i].level === 2) { firstSection = i; break; }
            }
            var CONNECTIONS = /^([\d.,]+\+?)\s+(connections|conex[oõ]es|contactos)$/i;
            var FOLLOWERS = /^([\d.,]+\+?)\s+(followers|seguidores)$/i;
            var noise = function (line) {
                var l = line.replace(/^·\s*/, "").trim().toLowerCase();
                return l === name.toLowerCase() || /^(1st|2nd|3rd\+?|[123][º°]\+?)$/.test(l) ||
                    l === "contact info" || l === "informações de contato" || l === "información de contacto" ||
                    /connections$/.test(l) || /followers$/.test(l) || /conexões$/.test(l) || /seguidores$/.test(l) || /contactos$/.test(l);
            };
            var isContact = function (line) {
                var l = line.trim().toLowerCase();
                return l === "contact info" || l === "informações de contato" || l === "información de contacto";
            };
            var rawTop = [];
            for (i = nameAt + 1; i < firstSection; i++) {
                if (tokens[i].t !== "x") continue;
                var tl = tokens[i].text.replace(/^·\s*/, "");
                rawTop.push(tokens[i].text);
                var cm = CONNECTIONS.exec(tl);
                if (cm && liWhole(cm[1]) !== undefined) { counts.connections = liWhole(cm[1]); countsShown.connections = cm[1]; }
                var fm = FOLLOWERS.exec(tl);
                if (fm && liWhole(fm[1]) !== undefined) { counts.followers = liWhole(fm[1]); countsShown.followers = fm[1]; }
            }
            var topCard = rawTop.filter(function (l) { return !noise(l); });
            headline = topCard.length ? topCard[0] : "";
            var contactAt = -1;
            for (i = 0; i < rawTop.length; i++) if (isContact(rawTop[i])) { contactAt = i; break; }
            if (contactAt >= 0) {
                for (i = contactAt - 1; i >= 0 && i >= contactAt - 4; i--) {
                    var cand = rawTop[i];
                    var letters = cand.replace(/[^A-Za-zÀ-ÿ]/g, "").length;
                    if (letters >= 2 && !noise(cand) && cand !== headline) { place = cand; break; }
                }
            }
            if (!place) {
                for (i = 1; i < topCard.length; i++) if (topCard[i].indexOf(",") !== -1) { place = topCard[i]; break; }
            }
        }

        // ---- the sections: cut the tokens into blocks ----
        var blocks = [];
        if (!dm) {
            var cur = null;
            var pending = "";
            if (firstSection > 0 && tokens[firstSection - 1] && tokens[firstSection - 1].t === "id") pending = sectionFromId(tokens[firstSection - 1].id);
            for (i = firstSection; i < tokens.length; i++) {
                var tk = tokens[i];
                if (tk.t === "id") {
                    var idKey = sectionFromId(tk.id);
                    var nx = tokens[i + 1];
                    if (nx && nx.t === "h" && nx.level === 2) pending = idKey;
                    else if (cur && !cur.key && cur.tokens.length === 0) cur.key = idKey;
                    else { cur = {key: idKey, heading: "", tokens: []}; blocks.push(cur); }
                    continue;
                }
                if (tk.t === "h") {
                    if (tk.level !== 2) continue; // a deeper heading inside a section is part of it
                    cur = {key: pending, heading: tk.text, tokens: []};
                    pending = "";
                    blocks.push(cur);
                    continue;
                }
                if (cur) cur.tokens.push(tk);
            }
        } else {
            blocks.push({key: detailsKey, heading: "", tokens: tokens});
        }

        // Which section is each block? Anchor id, else its own /details/ link, else its heading.
        var byKey = {};
        var plan = [];
        var planSeen = {};
        function noteDetails(tk) {
            var seg = detailsSegment(tk.href);
            if (!seg) return;
            var link = liProfileLink(tk.href);
            if (!link) return;
            if (liIsEditLink(tk.href)) return; // the pencil on one entry, not the section's page
            var key = sectionFromSegment(seg) || seg;
            omitted.push(seg + ":details");
            // The count a "Show all N ..." label prints: a short label with exactly one number. A long link text with
            // dates in it is an entry that happens to link to the section, and its year is not a count.
            var label = tk.text || "";
            var numbers = label.length <= 60 ? label.match(/\d[\d.,]*/g) : null;
            var claimed = numbers && numbers.length === 1 ? liWhole(numbers[0]) : undefined;
            if (!planSeen[link]) {
                var item = {section: key, url: link};
                if (claimed !== undefined) item.claimed = claimed;
                planSeen[link] = item;
                plan.push(item);
            } else if (claimed !== undefined && planSeen[link].claimed === undefined) {
                planSeen[link].claimed = claimed;
            }
        }
        for (i = 0; i < blocks.length; i++) {
            var b = blocks[i];
            var k = b.key;
            // A heading the allow-list knows names its own section: a "Show all" link that lands in the block
            // (the footer of the section above, or a sibling) must not re-file the block as another section,
            // or an About paragraph would be read as experience entries.
            if (!k && b.heading) k = sectionFromHeading(b.heading);
            if (!k && !dm) {
                for (var t = 0; t < b.tokens.length && !k; t++) {
                    if (b.tokens[t].t === "a") { var sg = detailsSegment(b.tokens[t].href); if (sg) k = sectionFromSegment(sg); }
                }
            }
            if (!k && b.heading) k = sectionFromHeading(b.heading);
            b.key = k;
            if (!dm && b.heading) {
                addUnique(seen, liCap(b.heading, 300), 60);
                if (!k) addUnique(omitted, liCap(b.heading, 300), 60);
            }
            if (k) {
                if (!byKey[k]) byKey[k] = {tokens: []};
                byKey[k].tokens = byKey[k].tokens.concat(b.tokens);
            }
        }
        // Links to details pages: the top card's too, and every block's, in page order.
        for (i = nameAt + 1; i < tokens.length && !dm; i++) {
            if (tokens[i].t !== "a") continue;
            if (detailsSegment(tokens[i].href)) noteDetails(tokens[i]);
            else if (/\/overlay\/contact-info/.test(tokens[i].href)) contactLink = true;
        }
        // Dedupe the omitted details names, keeping order.
        var seenOm = [];
        for (i = 0; i < omitted.length; i++) if (seenOm.indexOf(omitted[i]) === -1) seenOm.push(omitted[i]);
        omitted = seenOm;
        if (contactLink) addUnique(omitted, "contact-info:overlay", 60);

        if (dm) {
            for (i = 0; i < tokens.length; i++) {
                if (tokens[i].t === "h" && tokens[i].level <= 2) addUnique(seen, liCap(tokens[i].text, 300), 60);
            }
        }

        // ---- read each section ----
        var lists = {experience: [], education: [], skills: [], skills_detail: [], certifications: [], languages: [],
            projects: [], volunteering: [], honors: [], courses: [], publications: []};
        var recs = {received: [], given: []};
        var recsRead = "";
        var about = [];
        var present = {};
        var keys = ["about", "experience", "education", "skills", "certifications", "languages", "projects", "volunteering", "honors", "courses", "publications", "recommendations"];
        for (i = 0; i < keys.length; i++) {
            var sec = byKey[keys[i]];
            if (!sec) continue;
            present[keys[i]] = true;
            if (keys[i] === "about") {
                for (var a = 0; a < sec.tokens.length; a++) if (sec.tokens[a].t === "x") about.push(sec.tokens[a].text);
                continue;
            }
            var entries = liCollectEntries(sec.tokens, !dm);
            // One entry has no separator: with none found and no empty state, the lines after the title are that entry.
            if (dm && !entries.length && !liHasEmptyState(sec.tokens)) {
                var titleAt = -1;
                for (var ti = 0; ti < sec.tokens.length && titleAt < 0; ti++) if (sec.tokens[ti].t === "x") titleAt = ti;
                if (titleAt >= 0) entries = liCollectEntries([{t: "li", d: 0}].concat(sec.tokens.slice(titleAt + 1)), false);
            }
            if (keys[i] === "experience") lists.experience = liReadExperience(entries);
            else if (keys[i] === "education") lists.education = liReadEducation(entries);
            else if (keys[i] === "skills") { var sk = liReadSkills(entries); lists.skills = sk.names; lists.skills_detail = sk.detail; }
            else if (keys[i] === "certifications") lists.certifications = liReadCertifications(entries);
            else if (keys[i] === "languages") lists.languages = liReadLanguages(entries);
            else if (keys[i] === "projects") lists.projects = liReadProjects(entries);
            else if (keys[i] === "volunteering") lists.volunteering = liReadVolunteering(entries);
            else if (keys[i] === "honors") lists.honors = liReadHonors(entries);
            else if (keys[i] === "courses") lists.courses = liReadCourses(entries);
            else if (keys[i] === "publications") lists.publications = liReadPublications(entries);
            else if (keys[i] === "recommendations") {
                var tab = liRecTab(sec.tokens);
                recsRead = tab === 1 ? "given" : "received";
                recs[recsRead] = liReadRecommendations(entries);
            }
        }
        // Caps, flagged and never silent.
        function capList(list, key) {
            var max = Math.min(SCHEMA_MAX[key] || 100, MAX_ITEMS);
            if (list.length > max) { list.length = max; liTruncated.flag = true; }
        }
        capList(lists.experience, "experience"); capList(lists.education, "education"); capList(lists.skills, "skills");
        capList(lists.skills_detail, "skills"); capList(lists.certifications, "certifications"); capList(lists.languages, "languages");
        capList(lists.projects, "projects"); capList(lists.volunteering, "volunteering"); capList(lists.honors, "honors");
        capList(lists.courses, "courses"); capList(lists.publications, "publications");
        capList(recs.received, "recommendations"); capList(recs.given, "recommendations");

        // ---- what is missing and why ----
        var counted = {
            experience: lists.experience.length, education: lists.education.length, skills: lists.skills.length,
            certifications: lists.certifications.length, languages: lists.languages.length, projects: lists.projects.length,
            volunteering: lists.volunteering.length, honors: lists.honors.length, courses: lists.courses.length,
            publications: lists.publications.length, recommendations: recs.received.length + recs.given.length
        };
        var missing = [];
        var notRendered = [];
        var planned = {};
        var constructedOnly = {};
        for (i = 0; i < plan.length; i++) planned[plan[i].section] = plan[i];
        if (dm) {
            if (!detailsKey) missing.push({section: liCap(dm[2], 100), reason: "unknown_section"});
            else if (counted[detailsKey] === 0) {
                // Empty only when LinkedIn's empty state is on the page; otherwise not_rendered.
                missing.push({section: detailsKey, reason: liHasEmptyState(tokens) ? "empty_section" : "not_rendered"});
            }
            if (detailsKey === "recommendations") missing.push({section: "recommendations-" + (recsRead === "given" ? "received" : "given"), reason: "not_visited"});
        } else {
            var lazy = liLazyCards(main);
            for (i = 0; i < LI_DETAIL_KEYS.length; i++) {
                var dk = LI_DETAIL_KEYS[i];
                var link = planned[dk];
                var read = counted[dk];
                // A card named and never drawn, or any section while cards are undrawn: list its page, built from the slug.
                if (!link && !present[dk] && read === 0 && (lazy.named.indexOf(dk) !== -1 || lazy.pending > 0)) {
                    var segs = liSectionSegments(dk);
                    if (segs.length && slug) {
                        link = {section: dk, url: "https://www.linkedin.com/in/" + slug + "/details/" + segs[0] + "/", constructed: true};
                        planned[dk] = link;
                        plan.push(link);
                        constructedOnly[dk] = lazy.named.indexOf(dk) === -1;
                    }
                }
                if (link && link.claimed !== undefined && link.claimed > read) notRendered.push({section: dk, claimed: link.claimed, read: read});
                if (link && link.constructed && constructedOnly[dk]) missing.push({section: dk, reason: st.state === "limited" ? "limited_view" : "not_rendered"});
                else if (link && (link.claimed === undefined || link.claimed > read)) missing.push({section: dk, reason: "not_visited"});
                else if (present[dk] && read === 0 && !link) missing.push({section: dk, reason: st.state === "limited" ? "limited_view" : "empty_section"});
                else if (!present[dk] && !link) missing.push({section: dk, reason: st.state === "limited" ? "limited_view" : (lazy.pending > 0 ? "not_rendered" : "absent_on_page")});
            }
            if (present.recommendations && !planned.recommendations) missing.push({section: "recommendations-" + (recsRead === "given" ? "received" : "given"), reason: "not_visited"});
        }
        if (scroll && scroll.growing) liTruncated.flag = true;

        // ---- the details pages to read next ----
        var detailPages = [];
        if (!dm) {
            for (i = 0; i < plan.length; i++) {
                if (detailPages.length >= MAX_SECTIONS) { liTruncated.flag = true; break; }
                detailPages.push(plan[i]);
                if (plan[i].section === "recommendations" && detailPages.length < MAX_SECTIONS && plan[i].url.indexOf("detailScreenTabIndex") === -1) {
                    detailPages.push({section: "recommendations", url: plan[i].url + "?detailScreenTabIndex=1"});
                }
            }
        }

        // ---- assemble ----
        if (name) out.name = name;
        out.state = !name ? "partial" : st.state;
        if (st.reason) out.reason = st.reason;
        out.page = pageKind;
        if (headline) out.headline = liCap(headline, 500);
        liPut(out, "location", place, 300);
        if (about.length) out.about = liCap(about.join("\n"), 20000);
        var currentRole = null;
        for (i = 0; i < lists.experience.length; i++) if (lists.experience[i].end && liIsOngoing(lists.experience[i].end)) { currentRole = lists.experience[i]; break; }
        if (currentRole) {
            out.current = {};
            if (currentRole.title) out.current.title = currentRole.title;
            if (currentRole.company) out.current.company = currentRole.company;
        }
        out.experience = lists.experience;
        out.education = lists.education;
        out.skills = lists.skills;
        out.skills_detail = lists.skills_detail;
        out.certifications = lists.certifications;
        out.languages = lists.languages;
        out.projects = lists.projects;
        out.volunteering = lists.volunteering;
        out.honors = lists.honors;
        out.courses = lists.courses;
        out.publications = lists.publications;
        out.recommendations = recs;
        out.counts = counts;
        if (countsShown.connections || countsShown.followers) out.counts_shown = countsShown;
        out.sections_seen = seen;
        out.sections_missing = missing;
        out.not_rendered = notRendered;
        if (!dm) out.details_pages = detailPages;
        out.pages_visited = [visited];
        out.truncated = liTruncated.flag;
        out.omitted = omitted;
        return out;
    }

    // The member's name on a details page: the link back to the profile root, else the page title with the
    // site and the section label removed, else a first heading that is not a section name.
    function detailsName(main, meta, slug) {
        var root = "/in/" + slug + "/";
        var link = liFind(main, function (el) {
            if (liTag(el) !== "A") return false;
            var h = liProfileLink(liAttr(el, "href"));
            return h !== "" && h.split("?")[0].replace("https://www.linkedin.com", "") === root && liPlainText(el) !== "";
        });
        if (link && !/^(back|voltar|volver)$/i.test(liPlainText(link))) return liCap(liStripCount(liPlainText(link)), 300);
        var parts = liStripCount(meta.title).split(/\s+[|·–-]\s+/);
        for (var i = 0; i < parts.length; i++) {
            var p = liClean(liStripCount(parts[i]));
            if (p && !/linkedin/i.test(p) && !sectionFromHeading(p) && !/^(back|voltar|volver)$/i.test(p)) return liCap(p, 300);
        }
        return "";
    }
    // 0 = received, 1 = given: the selected tab among the section's tabs, else the address, else the argument.
    function liRecTab(sectionTokens) {
        // The address is what the page was asked for; the selected tab only says what the page drew. A page asked for a tab
        // by its address is that tab, even when the markup marks another one selected.
        var m = hasLoc && location.search ? /[?&]detailScreenTabIndex=(\d)/.exec(String(location.search)) : null;
        if (m) return m[1] === "1" ? 1 : 0;
        var n = -1;
        var picked = -1;
        for (var i = 0; i < sectionTokens.length; i++) {
            if (sectionTokens[i].t === "tab") { n++; if (sectionTokens[i].sel) picked = n; }
        }
        if (picked >= 0) return picked > 0 ? 1 : 0;
        return ARGS.tab === "1" || ARGS.tab === "given" ? 1 : 0;
    }

    // ---- run ----
    var isDetailsPage = /\/in\/[^/]+\/details\//.test(locPath(liHeadMeta(rootEl, liFindMain(rootEl))));
    // The main profile page draws its cards (About, Experience, ...) lazily as the page is scrolled: when cards are promised and not
    // drawn, a run that can scroll scrolls a few steps first. Without a scroller (the fixture parser) it reads the page as it is.
    var lazyOnProfile = !isDetailsPage && !WANT_FULL && canScroll && liLazyCards(liFindMain(rootEl)).pending > 0;
    var steps = liIntArg(ARGS, "steps", isDetailsPage || WANT_FULL ? 5 : (lazyOnProfile ? 3 : 0), 0, 20);
    if (steps > 0 && canScroll) {
        return settle(steps).then(function (scroll) { return build(scroll); });
    }
    return build(null);
})()

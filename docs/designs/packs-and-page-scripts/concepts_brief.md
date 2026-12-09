# Packs, guard, scripts and the site ledger (SP-B): concepts brief

*   **Author:** the operator (owner of the decision); drafted by the Casement session
*   **Date:** 2026-11-22
*   **State:** hypothesis, written before any Goldfish reading. The operator was not asked: every question the
    brainstorm would have put to him is answered here with the conservative option and repeated as an open decision in
    `../packs-and-page-scripts.md`

## 1. The problem

Slice P5b ("Packs, guard, scripts, site ledger", `docs/BACKLOG.md:27`) needs a specification first
(`platform-architecture.md:416`), and SP-B exists only as a table row (the earlier umbrella design). Today the page
host answers one question, the address and the title of an open page, with the fixed text `document.title`
(`src-tauri/src/page_host.rs:66`). Nothing reads what a page shows. The three earlier applications each read pages their own way:
the Instagram and job-search ones with a pack format they share, the browser one with a plugin of operations. Casement added a second process
since the umbrella design was written, and no document says on which side of the pipe a pack, its guard and its
ledger live, or what a runtime may ask for.

## 2. Answers taken, each the conservative one

| Question the brainstorm asks | Answer taken | Why it is the conservative one |
|---|---|---|
| What pain does this solve? | A domain cannot read the content of its own site's page | P5a stopped at address and title on purpose (`page_host.rs:6-7`) |
| Who consumes it? | P5b's first cut, then P6 (the rest of `jobs`), P8 (`instagram`), P9 (`browser`) | the order in `docs/BACKLOG.md` |
| Hard constraints? | A runtime never supplies script text; page content is never an instruction; nothing is typed, pressed or fetched in a page; no rule of Lumi is originated here | the directive of this specification; the earlier umbrella design; ADR 0005 |
| Where does a script's text come from? | Only from files compiled into the shell, named by id | a folder read at run time lets any process of the same user change what runs in a signed-in page (the earlier umbrella design states that risk and accepts it; this brief does not, for the first cut) |
| How is it dealt with today? | The earlier job-search application: packs compiled in; the Instagram one: the same format; the browser one: a plugin with `forbidden_call` | the earlier applications' own inventories |
| How is success measured? | With the LinkedIn jobs page open in Job Search, `/tools call job_search_listed_postings` answers the postings that page lists, and the history holds counts only | no paid turn needed |

## 3. Working hypothesis

A pack is data the shell owns: a manifest and script files, compiled into the shell, checked by a guard when the
shell starts. A script is named `<pack>/<script>`. A runtime asks the shell to run one by that name through a new ask,
`script`; the shell checks who asks, which page is open and the ledger, evaluates the text once, bounds and cleans what
came back, and answers. The runtime turns the answer into its contract's type and drops what does not fit. The site
ledger counts page loads per site in the shell and paces script runs.

The first cut carries one pack (`linkedin-jobs`), one script (`listing`), one request and one tool.

## 4. The strongest counter-arguments

*   **"The umbrella promises a site added by dropping a folder (G3, CUJ 3). Compiled-in packs break that promise."**
    They postpone it. The format and the guard are the ones a folder would use; what changes later is where the bytes
    come from. The earlier applications themselves compile their packs in. The cost is
    stated as a contradiction with the umbrella, and as open decision D-1.
*   **"A text scan cannot prove a script harmless."** True, and the earlier job-search application's guard says so in its own head comment. The guard catches mistakes in scripts the product's own authors wrote. The controls that hold
    against a hostile page are elsewhere: the page has no channel to the shell, and every result is bounded, cleaned
    and treated as outside text.
*   **"The page shares its JavaScript world with the script, so a page can make the script return anything."** Yes.
    Nothing in this design trusts a result. That is why the tool is declared as returning outside text and why the
    runtime, not the shell, decides what a row means.
*   **"A ledger that admits no machine load in the first cut is scaffolding."** The first cut starts no page load, so
    the ledger's waiting rule (ST-26) cannot be observed in it. The first cut therefore builds only the count and the
    pacing of script runs, both observable, and leaves the admission of machine loads to the cut that adds the first
    machine load.
*   **"Validation belongs in one place."** It is split on purpose: the shell cannot link a domain crate (the
    architecture test forbids it), so it checks shape and size; the runtime knows the type.

## 5. Not reviewed

No Goldfish has read this brief or the draft. The donors' data was not opened; only their source. The Lumi
specification was read at the commit pinned by `shared/specs` (f10e6cc), in the sections the draft cites, not in full.

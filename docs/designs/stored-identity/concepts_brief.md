# Stored identity and data layout (SP-D1): concepts brief

*   **Author:** the operator (owner of the decision); drafted by the Casement session
*   **Date:** 2026-11-22
*   **State:** hypothesis, written before any Goldfish reading. The operator was away: every question the brainstorm
    would have asked him is answered here with the conservative option and repeated as an open decision in
    `../stored-identity.md`

## 1. The problem

Slice P3b ("the permanent identifier", `docs/BACKLOG.md:23`) stopped before changing anything: the documents give the
permanent identifier only as the default of an open question (the earlier umbrella design, Q1), give no value for the
development identifier that ST-04 requires (same design), and the specification that must fix both,
SP-D1, exists only as a table row (same design). Meanwhile real data exists under the identifier of
today, `dev.inovacc.casement` (`src-tauri/tauri.conf.json:5`): a vault of 44 entries, signed-in site profiles, the
history, and 129 saved postings.

## 2. Answers taken, each the conservative one

| Question the brainstorm asks | Answer taken | Why it is the conservative one |
|---|---|---|
| What pain does this solve? | A stored name that changes later strands data; a development run that shares the owner's folder can damage it | both are stated by the earlier umbrella design |
| Who consumes it? | P3b first; every later slice that writes a file or a Credential Manager entry | `platform-architecture.md:354` puts it before the first durable domain data |
| Hard constraints? | Nothing existing is deleted, moved, renamed or written; no sealed data becomes unreadable; no name is invented by code | the operator's rule on destructive acts; the backup of 2026-11-22 is a second net, not the plan |
| How is it dealt with today? | One identifier for every run; labels and targets already spell `casement` and do not derive from the identifier | `src-tauri/src/vault/labels.rs:5-15`, `src-tauri/src/credential.rs:28` |
| How is success measured? | A run of a development build and a run of a permanent build write under different folders, and the data of today is readable from both after the first permanent start | ST-04's own signal |

## 3. Working hypothesis

Keep `dev.inovacc.casement` as the development identifier, so that not one existing file moves and every run of
today keeps its data. Introduce the permanent identifier `casement` only in a release configuration. The first start
of a permanent build seeds its folders by copy from the development folders. Every label and Credential Manager
target stays byte-identical for the permanent build; the development build gets its own targets, made by copy.

## 4. The strongest counter-arguments

*   **"Today's data is the owner's, so it should live under the permanent name now."** True of the data, but no
    permanent build exists yet. Moving the data now would leave every run of today (all are development runs) on an
    empty folder, or would make development runs use the permanent folder, which is the thing ST-04 forbids.
*   **"A one-word identifier may collide or be refused."** Tauri's own text asks for reverse-domain notation. What its
    build code does with one segment was read; what its command-line tool checks was not. The spec carries a fallback
    value and an acceptance case.
*   **"Two builds sharing one master envelope is a trap."** It is: a vault set up again by one build would replace the
    envelope the other needs. Hence separate targets for the development build.
*   **"This is a lot of rule for a product with one user."** The alternative already cost one stopped slice. The spec
    is kept to what P3b needs; ST-45 is scoped out with its reason.

## 5. Not reviewed

No Goldfish has read this brief or the draft. The main session dispatches that reading.

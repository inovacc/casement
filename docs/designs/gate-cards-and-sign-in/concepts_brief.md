# Gate, cards, the lock credential and sign-in fill (P5c): concepts brief

*   **Author:** the operator (owner of the decision); drafted by the Casement session
*   **Date:** 2026-11-22
*   **State:** hypothesis, written before any Goldfish reading. The operator was not asked: every question the
    brainstorm would have put to him is answered here with the conservative option and repeated as an open decision in
    `../gate-cards-and-sign-in.md`

## 1. The problem

Slice P5c ("Gate, cards, the lock credential, sign-in fill", `docs/BACKLOG.md:28`) decides behaviour the code does
not show, so it needs a specification first (`platform-architecture.md:416`). Today:

*   Lumi's gate is a constant: the engine is given `GateState::Active` on every turn (`src-tauri/src/engine.rs:286`).
*   A write tool is refused before it reaches a runtime: "a change is a card the person decides, and none is routed
    yet" (`src-tauri/src/tools.rs:167-168`). No domain declares one.
*   There is no card, no place to decide one, no credential that confirms one, and no lock.
*   The vault holds saved sign-ins and has a seam for Windows Hello (`src-tauri/src/vault/hello.rs`), but nothing
    stores an entry through a form and nothing fills a page.

The umbrella design gives the slice one line of proof: "a proposed change waits as a card and is confirmed with
Windows Hello" (`platform-architecture.md:406`), and three steps: the secret form (ST-31), the fill (ST-32), the
system's credential prompt (ST-33) (the earlier umbrella design). The process split made since
(`docs/adr/0002`, `0005`) is not in those lines: no document says on which side of the pipe a card is prepared,
decided and executed.

## 2. Answers taken, each the conservative one

| Question the brainstorm asks | Answer taken | Why it is the conservative one |
|---|---|---|
| What pain does this solve? | No domain can change anything, so Casement can only read | `tools.rs:167` |
| Who consumes it? | P5c's first cut; then every write of P6 (`jobs`), P7 (`agenda`), P8 (`instagram`), P9 (`browser`) | the order in `docs/BACKLOG.md` |
| Hard constraints? | The sixteen steps of Lumi `19` section 4.3 are followed, not rewritten; a secret never leaves the shell; the model never confirms; nothing presses a page's submit control | Lumi `19` R-19.55, R-19.43; the earlier umbrella design |
| What is the lock credential? | The operating system's own prompt for the Windows account (Windows Hello or the account PIN), named as the "equivalent host gate" of R-19.5 | it is what the umbrella and the earlier job-search application chose (`platform-architecture.md:406`); it stores no new secret and writes no new Credential Manager entry |
| Where does a card live? | Prepared by the runtime (a read), written, shown, decided and cleared by the shell, executed once by the runtime | `platform-architecture.md:254, 271`; ADR 0005 |
| Is a sign-in fill a card? | No: a host act with a secret, on a load the person started, with the window shown; nothing is submitted. Off until the person turns it on | the earlier umbrella design; Lumi `10` R-10.59 may read otherwise, so it is a question for the specs session |
| Does the vault change? | No. It stays as it is (no Windows Hello signer, `vault.rs:203-210`); the gate does not open it | a change of the vault's sealing is not reversible by a build |
| How is success measured? | With no paid turn: `/tools call saved_posting_forget` makes a card; the person confirms it with the Windows prompt; the posting is gone; `/history` shows the row, its snapshot and the decision | the shape of P4 and P5b-1 |

## 3. Working hypothesis

The shell runs Lumi's gate and the action rows from the pinned library; the gate's credential is the Windows prompt.
A domain's contract may declare a write tool: its runtime answers `prepare` (what would change, read only) and
`execute` (the change, once), and the broker admits a write only under the id of a row the shell cleared. The card is
drawn in Lumi's panel and decided there. Sign-in fill is a separate, later cut: a shell-written text, values from the
vault, on the site's exact origin, never submitted.

## 4. Analysis (no Goldfish reading was run)

The seven lenses were applied by the writer alone, which is not a Goldfish review. What they turned up:

*   **Contrarian.** The library already has steps 1 to 16 (`tools/src/dispatch.rs:621`, `decide.rs`, `execute.rs`,
    `gate/src/lib.rs`). Writing a second gate in the host would be the largest avoidable cost of the slice. The open
    risk is whether the library's `Gate` fits a credential that is a prompt and not a typed value
    (`gate/src/lib.rs:346-357`: `verify(&self, value: &str)`).
*   **Cost.** A Windows prompt per high-impact card. The operator rejected prompts for ordinary vault use in the earlier browser application, so the prompt is kept to a
    card's confirm and an unlock, and never asked for a fill or to open the vault.
*   **Ergonomics.** A card raised with the window hidden must wait and be seen on return
    (the earlier umbrella design).
*   **Migration.** The action rows and the gate record are new tables in `history.sqlite`. The engine's records are
    in memory today (`platform-architecture.md:271-272`); a row must outlive a restart (R-19.79).
*   **Debuggability.** Every refusal has a `gate.*` code and every decision is a security event (R-19.53).
*   **Maintenance.** The first write tool sets the pattern for every later domain: prepare and execute as two contract
    requests, the write admitted by the broker under a cleared id.
*   **Inventive.** The conflict "a runtime owns the data, the shell owns the decision" is resolved by time: the
    runtime may write only inside the window the shell opens for one id.

## 5. Goals vs. Non-Goals

*   **In scope:** the gate's states and where they are kept; the lock; the credential; a card from proposal to final
    state across the two processes; what history keeps; the secret form; the sign-in fill; a first cut.
*   **Out of scope:** grants (Lumi `19` section 4.6), missions (4.4), sends (4.5), peers; capturing a sign-in on
    submit; sealing the vault with Windows Hello; a secret sent over IPC; host jobs; the tray's waiting mark beyond a
    rule.

## 6. Alternatives weighed

*   **A PIN of Casement's own, verified with Argon2id as R-19.45 writes it.** Rejected by author for the first cut:
    it needs a new stored verifier (a new Credential Manager target or a vault entry), an enrollment form, rotation and
    a recovery path, and the operator already has a credential on this machine. Kept as open decision D-1.
*   **The host writes its own steps 9 to 12.** Rejected by author: the library's `Desk` holds the proofs (a decision
    is consumed once, `decide.rs:11-16`); a copy would have to earn them again.
*   **The runtime decides and writes in one request.** Rejected by author: a card is decided only in the shell
    (`platform-architecture.md:271`).
*   **The gate follows the vault's state (the earlier job-search application).** Rejected by author: it makes a locked
    vault a locked gate, and R-19.21 says only the person locks.
*   **Fill by a pack script.** Rejected by author: a pack is `read` or `adjust` and never holds a value
    (the earlier umbrella design); the fill text is the shell's.
*   **Fill and submit on a tab Lumi opened (the earlier browser application).** Rejected by the umbrella.

## 7. Key decisions carried to the draft

1.  The gate credential is the Windows prompt (PROPOSED, D-1).
2.  Gate, rows, card, snapshot and security events are the shell's; `prepare` and `execute` are the runtime's.
3.  The action id is the correlation id of `execute`; the broker admits one write under it.
4.  The first cut is one write tool of `jobs`, `saved_posting_forget`, called by hand.
5.  The secret form and the fill are later cuts of the same slice; the fill is off until turned on.

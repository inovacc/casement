[PROOF] 1.1: The wave 1 proof doesn’t exercise the title: it asks only for `/kb list`, with no expected result line showing the cleaned title or row controls. [docs/waves/2026-12-13-waves.md:78]

[PROOF] 1.2: The proof checks display text only; it does not establish that “When:” and “Organizer:” are excluded from indexing or that searches match only events whose own text contains those terms. [docs/waves/2026-12-13-waves.md:79]

[PROOF] 2.1: Part b’s startup proof checks for an address, but does not prove a line arriving during startup gets an answer. [docs/waves/2026-12-13-waves.md:103]

[ACCEPTANCE] 2.2: The register row also requires the file-dialog request to be refused without waiting. The item’s proof expects a refusal sentence, but does not explicitly establish that the dialog was not opened. [docs/waves/2026-12-13-waves.md:41]

[ACCEPTANCE] 2.3: The register row includes the quit path (“closing the window ends the process”), which this item explicitly leaves open. [docs/waves/2026-12-13-waves.md:65]

[PROOF] 2.4: The proof requires `/kb sync chat 30` to report the last step, but the proposed test only says the step exists; it does not specify checking a per-conversation step. [docs/waves/2026-12-13-waves.md:106]

[PROOF] 2.5: The proof tests only an overlong line. It does not test the U+FFFD refusal or bad reply name described in the test-to-add cell. [docs/waves/2026-12-13-waves.md:107]

[PROOF] 3.1: The proof expects `/kb` and `/mail`, but does not establish that the full set of channel commands is named. [docs/waves/2026-12-13-waves.md:122]

[PROOF] 3.2: The proof relies on a timing-sensitive reproduction and only checks the reply file; it does not specify the expected answer content or distinguish the fix from a run where the startup job has finished. [docs/waves/2026-12-13-waves.md:123]

[PROOF] 3.3: This is a proof-only item with no test or change, and the plan’s present-tense claim that the 0.3.9 portable answered is historical evidence, not a proof for the proposed release-build command. [docs/waves/2026-12-13-waves.md:124]

[PROOF] 3.4: The proof expects the file to be “kept” but does not specify an observable showing the quoted path with spaces arrived whole. [docs/waves/2026-12-13-waves.md:125]

[ACCEPTANCE] 4.1: The acceptance requires batch reads to reliably return the requested message for each message. The proof checks only five Cloudflare notices and quota coverage; it does not exercise a batch containing multiple messages or demonstrate ID-to-body correspondence. [docs/waves/2026-12-13-waves.md:52]

[MISSING] The register counts are inconsistent with the plan’s “Rows in this run” table: the table lists 17 rows, but only 16 distinct register rows because `B-start-aborts-before-the-tabs-exist` is counted twice as parts a and b. The stated open total 219 + 155 = 374, plus one branch row = 375; the plan’s count table and “Not in this run” section need reconciliation. `docs/ROADMAP.md` is absent, so no roadmap register was available. [docs/waves/2026-12-13-waves.md:37-58]

[MISSING] The plan’s “Not in this run” count and four counts cannot be fully reconciled from the supplied run: it names only some omitted rows, and BUGS/BACKLOG contain additional open rows outside the 16 distinct run rows. The missing rows need enumeration or a corrected count. [docs/waves/2026-12-13-waves.md:58-70]

[CLEAN: I checked the Plan criteria against the wave items, cited registers, and their stated reading; the main remaining findings are proof gaps and unreconciled row counts.]
# Casement and the Platform: its own identity, zero knowledge scopes, and the gate for a first knowledge workflow

- **Author:** the operator
- **Date:** 2026-12-04 (draft 3: draft 2 after the EGM review of draft 1, with the Platform's answers to P1 to P3)
- **State:** draft for review
- **Contract it answers:** the operator's shared application contract, `03-applications-prompt.md` (2026-12-04), with
  `01-platform-prompt.md` and `02-credential-prompt.md` for the other two sides. The three files are in the operator's
  Downloads folder, not in this repository; the clauses this design rests on are quoted where they are used.

## Terms

- **Casement**: this Windows desktop application. Each web platform runs in a tab, with **Lumi**, the in-app assistant,
  in a panel beside it. Lumi's model turns run on the Platform.
- **Platform**: the Inovacc Platform service. It runs the model (`infer`), the decision model (`decide`), and will run
  the Knowledge Base service (knowledge bases, their collections and documents). It owns the application registry,
  credential issuance, tokens and grants (`01` section 1).
- **the credential service**: the operator's local credential manager on this computer. It does not issue identities: it receives what
  the Platform issues, keeps it, delivers it to an application, and asks the Platform for changes (`02` sections 1, 3).
- **App ID**: the Platform's registry id for an application. Not the `app_id` of Casement's update client
  (`src-tauri/src/updates.rs:55`), which names an update channel.
- **Organization**: the Platform tenant a knowledge base belongs to (for example a client company). One Casement
  installation belongs to the organization its credential was issued under.
- **Scope** and **grant**: a scope is a named permission (`knowledge:query`, `knowledge:read`, ...). A grant is the
  Platform's record that gives an App ID some scopes on one resource of one organization, for one purpose; it can be
  paused, resumed or revoked.
- **The operator**: the person who owns this machine and approves grants and designs. "The person" is whoever uses
  Casement at the moment, here the same individual.

## The Problem

The contract asks every application to call the Platform under its own App ID, with a credential issued for its
installation (`03` section 1: "A shared legacy bearer token plus an app name cannot establish application identity").
Casement calls the Platform with one bearer key that is not its own. Read from the code on 2026-12-04, branch
`feat/action-range`:

- **The key.** A generic Windows Credential Manager entry under the target `InovaCC.Casement.Lumi.Platform`
  (`src-tauri/src/credential.rs:28`). When it is empty, `credential::adopt` copies there the entry of the earlier job-search, browser or
  Instagram application, in that order, at every start (`credential.rs:325-349`, `lib.rs:864-870`). The same start also copies the
  donor's `platform.json`, its base address and route names (`platform_config::adopt_at_start`, `platform_config.rs:37-77`).
  The key in use is the operator's shared Platform key, first entered in a donor product; it names no application, and
  the Platform cannot tell Casement's calls from the donor's.
- **Who can read it.** A generic credential is readable by any process of the same Windows user. That is how `adopt`
  reads the donors' keys today, and how any of them could read Casement's.
- **Three calls go out under it** (not two, as draft 1 said):

  | Call | Code path | Credential read through |
  |---|---|---|
  | `lumi.infer`: Lumi's model turns | the `lumi` crate's turn flow and Casement's ureq adapter `HttpsPost` (`engine.rs:342`, `https.rs:95-126`) | `CredentialSource::lend` (`credential.rs:279-291`), through `Deps.credentials` (`engine.rs:341, 386`) |
  | `decide.consent`: cookie banners | `platformknowledge::Client::run`, `POST /v1/run` (`consent.rs:137-148`), a new thread per page load | `PlatformCredential::secret()`, copied into a `platformknowledge::Credential` that is not wiped (`consent.rs:138-139`) |
  | `/platform`: the credential's status | `GET /v1/platform/status` (`platform_command.rs:17-26`) | `lend` (`platform_command.rs:22-24`) |

- **What leaves inside `lumi.infer`.** A tool's result goes back to the model in the next turn. So the open page's
  visible text (up to 8,000 characters, `engine.rs:51-56`), mail excerpts (400 characters) and bodies (up to 12,000,
  `mail_lumi.rs:29-31, 519, 629-630`), kept Instagram posts (`instagram_lumi.rs:77-81`) and a paired Lumi's answers
  leave the computer to the Platform's model route when Lumi uses those tools. Draft 1's "mail never leaves" was false.
- **Where turns are kept on disk.** `<app local data>\conversations\records.jsonl` (`conversations.rs:109-111`),
  `history\history.sqlite` (`history.rs:461`), and the outbound collector, which writes every request and response
  body whole to `D:\casement\outbound` and never deletes it (`outbound.rs:19-21, 33, 208-255`; headers are redacted,
  bodies are not).
- **No knowledge base.** No `knowledge:*` call exists, and no embedding call: vectors are made on this computer with
  multilingual-e5-small (`meaning.rs`, `instagram_meaning.rs`). The earlier Instagram application's `kb.json` entries that Casement reads for
  Instagram posts are local files, not Platform knowledge resources.

## Scope of this design (the author's decision)

This design gives Casement its own identity and nothing else. Casement asks for no knowledge scope and makes no
knowledge call. What a knowledge workflow would need (a send guard, local lineage, lifecycle events, purge) is left to
the design of the first such workflow, through the gate in the last section. The reasons:

- The contract ties Casement's knowledge access to an assignment: "use narrowly scoped retrieval or approved ingestion
  when assigned to a specific workflow" (`03` section 3). None is assigned.
- With no knowledge content on this computer there is nothing to trace or purge. Suspension and revocation are enforced
  by the Platform at its online gate for every later request (`01` section 6), and the contract says "Never depend on
  notification delivery for Platform-side authorization" (`03` section 5). For identity alone, a 401 or 403 handled as
  below is the whole client duty.
- Draft 1 planned that machinery against event and purge schemas nobody has published, for data that does not exist.
  Every reviewer flagged it as unbuildable or premature.

## Goals

1. All three calls go out under Casement's own App ID and an installation credential the Platform issued, never under a
   key copied from another product. Until that credential exists, the shared key serves the three calls it serves
   today, as the contract allows for "existing authorized legacy functions during transition" (`03` section 1); it
   serves nothing new.
2. Casement holds no knowledge scope and makes no knowledge call until a workflow is assigned and designed.
3. Nothing of Casement is written to a knowledge base (`03` section 3: no browser sessions, cookies, tokens, email,
   financial records or captured pages sent "to the KB").
4. Neither the installation credential nor an access token is ever written to disk, the outbound collector included.
5. A 401 renews once and then stops; a 403 stops that operation; neither falls back to another credential (`03` section
   1: "Do not attempt alternative credentials after a grant denial").

## Non-Goals

- No knowledge workflow, lineage store, event consumer or purge (see "Scope").
- No change to what `infer` sends. Whether page and mail text may go to the model provider is a provider-policy matter
  for the operator, listed under "Open items"; this design states the fact and changes no payload.
- No Platform or the credential service work: what Casement needs from them is listed with a proposed schema.
- Not other operating systems (Windows first).

## Technical Plan

### 1. Who issues, who keeps, who reads

The Platform issues the App ID and the installation credential. The credential service receives it, keeps it and delivers it to
Casement on this computer. Casement reads it and never writes it.

### 2. Where the credential lives (proposal to the credential service)

A new Credential Manager target, `InovaCC.Casement.Platform.Installation`, holding a JSON blob
`{app_id, credential_id, secret, organization_id, environment, issued_at}` encrypted with DPAPI and Casement-specific
entropy, so that another product reading the generic entry gets bytes it cannot use. The preferred alternative, if
The credential service offers it, is a token the credential service brokers over local IPC so Casement never holds the durable credential (see
"Alternatives"). Casement adapts to whichever the credential service confirms; it never writes this entry.

### 3. The token holder

A new `src-tauri/src/platform_identity.rs`, one `Send + Sync` instance in Tauri's managed state:

- It reads the installation credential, exchanges it for a short-lived access token, keeps the token in memory only,
  and renews it 60 seconds before expiry. One exchange at a time: callers that arrive during an exchange wait for its
  result. This is the shape of `google::service::Session` (`shared/google/src/service.rs:81-122`, `oauth.rs:83-94`),
  which is reused as the model.
- It implements `lumi::transport::wire::CredentialSource` (`shared/specs/lumi/core/rust/transport/src/wire.rs:36-40`),
  so `engine.rs` and `platform_command.rs` take it with no other change; `consent.rs::ask` stops calling `secret()` and
  takes the token from it.
- The exchange goes through `platformknowledge::Client` (the reference shell's crate, `platform/knowledge`),
  extended with the exchange call, and is tested against its `FakePlatform` (feature `fake`). No separate adapter.

### 4. Which credential serves which call

All three calls move together; there is no mixed state.

| State | `lumi.infer`, `decide.consent`, `/platform` |
|---|---|
| No installation credential | the shared key (transition) |
| Installation credential present, token current | the token; the shared key is never used |
| Installation credential present but unreadable | refused; the panel says `platform.credential_unreadable` |
| Renewal failed, or a 401 after one renewal | refused; the panel says the credential was rejected; no fallback |
| 403 | that operation is refused and not retried; no fallback |

The refusals reuse the lumi transport's `CredentialState::Rejected{code}` and `Disabled{code}`
(`transport/src/flow.rs:51-66`), which `engine.rs` sets today only as `Configured` (`engine.rs:280, 357`), and the codes
`platform_command.rs:30-39` already maps. `platformknowledge::error_of` folds 401 and 403 into one
`PlatformError::Credential` (`knowledge/src/lib.rs:245-250`); until the reference shell's crate tells them apart, `decide` treats
that error as a 403: refused, no retry, no fallback.

### 5. The outbound collector

The token exchange is never recorded: its purpose is excluded before `record` writes anything, by a pure function
`outbound::kept(purpose) -> bool` with its own test (`record` itself returns early under `cfg(test)`,
`outbound.rs:69-71`). The collector already redacts header values, so the access token in an `Authorization` header is
never written.

### 6. Leaving the transition

When Casement's installation credential serves all three calls:

- `credential::adopt` and `platform_config::adopt_at_start` stop running: both check "installation credential present"
  first, as an explicit condition.
- The status (`lumi_platform_status`, `PlatformAdoption`, `lib.rs:148-180`) says "own identity", not "adopted from".
- The donor's key still sits under `InovaCC.Casement.Lumi.Platform`. Deleting it is destructive and is asked of the
  operator at that moment, with what depends on it; until then nothing reads it.

`adopt` is reported now to the credential service's inventory as a credential bypass (`03` section 1: "Locate credential bypasses").

## Scopes

None. When a knowledge workflow is assigned, its scopes are declared in its domain's entry in Casement's registry
(`src-tauri/src/registry.rs:1-9`; `docs/designs/platform-architecture.md:242-245`: "capabilities with their scopes"),
where the request path reads them; `knowledge:discover` is one of them, since discovery needs it. The contract's "scope
manifest" deliverable is this section: empty.

## Data map

| Data | Kept on this computer | Leaves the computer | Identity today |
|---|---|---|---|
| Lumi's turns, with tool results: page text, mail excerpts and bodies, Instagram posts, paired Lumi answers | `conversations\records.jsonl`, `history\history.sqlite`, `D:\casement\outbound` | yes, `lumi.infer` to the Platform model route | shared key |
| Cookie banner text (≤600 characters, `adjust/cookies/accept.js:227`), control labels (≤80), page host | `D:\casement\outbound` | yes, `decide.consent` | shared key |
| The credential's status | none | yes, `/platform` | shared key |
| Lumi's answers sent through the ChatGPT tab by `/consult` | `D:\casement\consults` | yes, to ChatGPT, in the browser tab (`chatgpt_consult.rs:1-11`) | the person's ChatGPT session |
| Browser sessions, cookies | WebView2 profiles, `<app data>\profiles` | no | none |
| Vault entries | Credential Manager, the vault store | no | none |
| Mail and mail vectors | `D:\casement\database.sqlite` (mail-store, through the broker) | only inside `lumi.infer` turns | none |
| Kept Instagram posts and their vectors | `D:\casement\instagram\posts` | only inside `lumi.infer` turns | none |
| `/action` findings | `%LOCALAPPDATA%\Lumi\Casement\action\` | no | none |
| Installation credential (planned) | Credential Manager, DPAPI-encrypted | only in the token exchange | its own |
| Access token (planned) | memory only | in each call's header | its own |
| Knowledge base content | none | none | none |

## The gate for a first knowledge workflow

A workflow that reads or writes a knowledge base brings its own design, reviewed under EGM, that settles at least:

- **A send guard before the send,** in the knowledge client wrapper (a `platformknowledge::Transport` shaped like
  `outbound::Recording` that checks before `inner.send`), never in the collector. It cannot be switched off. The kind of
  content comes from where it was produced (mail store, profiles, page captures are local-only), not from a label the
  caller declares. Lumi's seam, which already judges each part before anything leaves (`seam.rs:20-39`), is the model.
- **The collector keeps knowledge exchanges as metadata only,** no body.
- **Lineage** of every local copy (turn records, history, consults included), in a broker-owned store
  (`platform-architecture.md:220-235`), encrypted with `sealed.rs`, with a TTL.
- **Lifecycle events and purge,** reusing `lumi::host::events::Consumer` (deduplication, ordering, gaps;
  `host/src/events.rs:513-561`) and the platform adapter's `Deletion` tracking (`platform/src/adapter.rs:124-150`),
  against the event and purge schemas the Platform publishes; an offline rule; a lifecycle-only acknowledgement path.
- **`/consult`:** knowledge text never reaches a turn that `/consult` would send to ChatGPT.
- **The acceptance cases of `03` section 6** that concern data: another organization's id, insufficient scope,
  unauthorized export, an instruction inside retrieved text, accidental upload, pause with work running, offline
  reconnect, out-of-order event, duplicate purge, stale reindex, partial deletion, restore tombstone.

## Alternatives Considered

- **Keep the shared key and send an application name with it.** Rejected by the contract (`03` section 1).
- **Keep adopting another product's key.** Rejected: the Platform counts and governs Casement's calls as the donor's,
  and the contract forbids impersonating another application (`03` section 2).
- **A token brokered by the credential service over local IPC, Casement never holding the durable credential.** Best isolation: no
  secret in Casement's reach, revocation at one place. Fails when the credential service is not running, so every call would need it up.
  Preferred if the credential service offers it; proposed in "Open items".
- **A non-exportable proof-of-possession key (CNG, TPM).** Strong isolation; needs the Platform to verify signed proofs
  (`01` W2 lists "proof of possession"). Kept as the next step if the Platform supports it.
- **A public client with PKCE and rotating refresh tokens.** Fits a user-delegated desktop session; here no person signs
  in to the Platform, so it adds a sign-in for nothing. Rejected unless the Platform classes desktop installations as
  public clients (`01` W2).
- **Knowledge reads straight from R2, Vectorize or D1.** Rejected by the contract (`03` section 2).

## Detailed Implementation

Each step names whether it can start now.

1. **Now: the collector exclusion.** `src-tauri/src/outbound.rs`: `kept(purpose)`, false for the token exchange's
   purpose. Test: the exchange purpose is not kept; `lumi.infer` and `decide.consent` are.
2. **Now: report `adopt` to the credential service** as a credential bypass (a message to the credential-service session, no code).
3. **After Platform publishes the exchange (gate: its OpenAPI or schema):** the `platform/knowledge` crate:
   the exchange call and a 403 distinct from 401, with `FakePlatform` cases. A pull request in the reference shell's repository, then
   Casement's submodule pointer moves.
4. **After the credential service confirms the storage (gate: its answer to item W1):** `src-tauri/src/credential.rs`: read the
   installation entry. Tests: absent, unreadable, present.
5. **After 3 and 4:** `src-tauri/src/platform_identity.rs`, the token holder. Tests against `FakePlatform`: a token is
   reused until 60 seconds before expiry; two callers during one exchange cause one exchange; a 401 renews once and
   then refuses; a 403 is not retried; no request carries an App ID the holder did not get from the credential; no
   fallback to the shared key once the installation credential exists.
6. **With 5:** `engine.rs` (`readiness`, `run`: the credential source and the `CredentialState`), `consent.rs::ask`,
   `platform_command.rs`, `lib.rs` (`PlatformAdoption`, `lumi_platform_status`), and the two `adopt` calls guarded.
   Tests: the table of Technical Plan section 4, one test per row.
7. **When 6 is observed working on the operator's machine:** ask the operator about deleting the donor's key under the
   old target.

Not in these steps, and why: the data acceptance cases of `03` section 6 need knowledge data and go to the first
workflow's design; "logs and telemetry do not expose credentials" is covered by steps 1 and 5.

## Open items

Platform answered P1 to P3 from its code on 2026-12-04 (the platform session, citing `identity/iam/CONTRACT.md` and the
`ai` worker); the answers replace this design's proposals:

- **P1, the exchange exists:** `POST https://auth.inovacc.dev/v1/token`, `grant_type=client_credentials` with
  `client_id` and `client_secret` (or HTTP Basic), an optional `scope` (`CONTRACT.md:105`). The answer is an EdDSA JWT
  (`typ at+jwt`; claims `iss aud sub iat nbf exp jti org kind`, `scp`/`sid` when present), 600 seconds by default, no
  refresh token: Casement authenticates again (`CONTRACT.md:114-119`). 30 exchanges per 60 seconds. The App ID is the
  iam `applications` id; the `client_id` is an `oauth_client` principal created with that `application_id`; the secret
  is `acs_` and 64 hex digits, shown once (`CONTRACT.md:242-262`). Error bodies: as `CONTRACT.md` says, to be read
  before step 3.
- **P2, no installation credential yet:** iam allows one active credential per application and per kind
  (`CONTRACT.md:271`). Until the Platform adds installation credentials (`01` W1), a Casement `oauth_client` would be one
  secret shared by every install, and it must not be shipped in the binary (`01` section 5 W2). So Casement keeps the
  shared key until installation credentials exist: one shared client secret would be no better than the shared key.
- **P3, the same header works on the `ai` routes:** `Authorization: Bearer <access token>`; the `ai` worker checks `aik_`
  keys first, then iam tokens by introspection, and takes `application_id` only from introspection. New `/v1/` paths
  are closed to applications unless listed in its `app_access.rs` ROUTES, and scopes must match the enabled
  capabilities: before step 6, check that `/v1/run`, the `infer` route and `/v1/platform/status` are listed.

| Owner | Item | State | Gate it opens |
|---|---|---|---|
| Platform | P1. The token exchange | answered (above) | step 3 |
| Platform | P2. A credential per installation | not available; `01` W1 | step 4 |
| Platform | P3. The access token on `infer`, `decide`, `/v1/platform/status` | answered for the `ai` routes; ROUTES to be checked | step 6 |
| the credential service | W1. Storage and delivery | the target and DPAPI blob of Technical Plan section 2, or a brokered token over IPC | step 4 |
| the credential service | W2. How a rotation reaches a running Casement | Casement re-reads the credential after a 401 | step 5 |
| Operator | O1. May page and mail text go to the model provider inside Lumi's turns | stated here as today's fact; a policy decision, not a code change in this design | none |

# ADR 0023: Recovery artifact retention and durable retirement

Status: Retired (2026-12-31, #2553) alongside [ADR 0020](0020-durable-file-recovery.md).
Durable copy/move recovery and its artifact retention/retirement machinery were
removed; no shipped build ever created durable recovery records.

Governs: `src-tauri/src/files/recovery/retention.rs`,
`src-tauri/crates/explorer-platform/src/files/recovery/retirement.rs` (amended by
[ADR 0026](0026-durable-recovery-checkpoint-engine.md)),
`src-tauri/crates/explorer-platform/src/files/recovery/replacement_retire.rs`,
`src-tauri/crates/explorer-platform/src/files/recovery/coordinator/retirement.rs`,
`src-tauri/src/files/recovery/commands.rs`,
`src/lib/domain/file-recovery.ts`, `src/lib/state/file-recovery.svelte.ts`.

Extends [ADR 0020](0020-durable-file-recovery.md), whose release policy makes
durable replacement records opt-in "until retirement exists (#687)". This ADR is
that retirement contract. It does not change admission, promotion, execution or
reconciliation.

## Problem

Durable replacement records retain user bytes in a private artifact root
(`original` after a completed overwrite, `publication` after a restoration) for
the life of the record. Nothing removes them. The catalog's 1,024-record and
64 MiB payload limits bound *metadata*, not retained user data, so an enabled
build accumulates unbounded retained bytes and eventually refuses new work with
an unexplained "catalog is full". There is no user-visible discard, no accounting
of what is retained, and no crash-safe cleanup path.

## Decision

### User-visible retention semantics

A durable record is one of:

- **Retained** — a completed operation is holding user bytes the user may still
  need. File Recovery shows the original path, what is retained, and its size.
- **Needs attention** — an interrupted or errored record. Never retired
  automatically, never counted as reclaimable.
- **Unavailable** — the record's volume or target parent cannot be reached. It
  is listed, its size is reported as unknown, and it is never retired.

Retention is indefinite until the user discards, or until automatic retirement
finds the record redundant. Time is not a retention input: an artifact does not
become disposable by ageing.

### Storage budget

Two bounds, both enforced natively:

| Bound | Default | Setting |
| --- | --- | --- |
| Retained artifact bytes | 2 GiB | `recoveryRetainedBytesBudget` |
| Retained records | 256 | `recoveryRetainedRecordBudget` |

The record budget stays at or below the catalog's 1,024-record cap so retention
policy fails before catalog exhaustion and can explain itself. Both are read natively from the
existing `settings.json`; an absent, malformed or out-of-range value falls back
to the default rather than disabling the bound.

Every durable record consumes the record bound, settled or not: an unresolved
record retains artifacts too, and the bound exists so retention policy refuses
new work before the catalog exhausts itself with an unexplained "catalog is
full".

Per ADR 0020, **budgets reject new work; they never evict unresolved recovery.**
When retention is at or over budget, promotion of a new durable record fails with
a message naming File Recovery. Both bounds are checked from decoded durable
evidence inside the same admission-gated SQLite transaction that publishes the
catalog, so concurrent record creation cannot race past either one. A record
created but not yet measured contributes zero bytes until the next enforcement
pass measures it; the record bound is what caps that window.

Enforcement claims ownership only where ownership can accomplish something —
journaling a first measurement, or reclaiming a redundant artifact. Claiming
advances a record's generation and therefore invalidates the generation the user
is looking at, so a settled record with nothing to do is never claimed by an
enforcement pass.

Usage is derived from durable evidence. A settled record's retained size is
measured once, by a bounded walk of the *private* artifact root —
application-created storage, not a user-volume scan — and journaled as
`retained_bytes` on its checkpoint. Every confirmed content transition clears
that measurement, because the retained artifact changes identity. An artifact
that cannot be walked stays unmeasured and is reported as unknown, never as
zero. Listing therefore reads accounting without claiming ownership, probing a
user volume or advancing a generation.

### Discard is explicit; retirement is automatic and narrow

**User discard** is the only path that may destroy the sole surviving copy of a
displaced original. It is an explicit, per-record action in File Recovery, is
refused unless the *public* endpoint independently verifies as the expected live
payload, and is otherwise identical in mechanism to automatic retirement. The
one exception is a settled move's destination, which the user may edit: any
present entry there is accepted and kept, and only its absence refuses (see
"Edited move destinations" below).

**Automatic retirement** may only remove artifacts that are provably redundant:
a restored record's retained `publication` of a **regular file**, whose content
is already published at a live endpoint, and the residue of a record already
journaled `Discarded`. A directory payload is never provably redundant here:
`EntryVersion` is deliberately not a recursive snapshot, so an unchanged
directory version cannot show that the tree beneath it still holds what the
parked copy retains. Directory payloads always need an explicit user decision.
It runs only from recovery-session activity or immediately after a new record is
created, walks the inventory in catalog order, and leaves any record it cannot
verify exactly as it found it before continuing to the next.

Never removed automatically, under any budget pressure:

- the only known original of a displaced or parked entry;
- any artifact whose live counterpart is missing, different, ambiguous or
  unverifiable — unverified evidence is preserved, not resolved by deletion;
- any record whose volume or artifact root is unavailable;
- any record in an intent phase, carrying an error, or of an operation kind
  without a retirement plan.

Unavailable is distinguished from disposable by the *reason* an endpoint could
not be observed, not by absence: `ENOENT` on an artifact whose parent directory
*is* readable is a resolved observation; a parent that cannot be opened, a
missing mount, `EIO`, `ENOTCONN` or a changed volume identity is unavailable and
preserves everything. An unavailable record's bytes count toward neither the
reclaimable total nor a decision to retire something else.

### Retirement state machine

Retirement is journaled with the same intent-precedes-effect discipline as every
other phase. Per ADR 0026 it is the checkpoint's `retirement` side-car for every
kind; the phase stays at its settled position. The steps below cover one root.
A record with two roots removes source, then target, each with its own
intent and completion.

1. **Claim** the exact native owner at the inspected generation.
2. **Verify safe** — reopen the artifact root, classify all endpoints, and
   require the public endpoint to hold the exact recorded live version. Failure
   here changes nothing.
3. **Decision** — `BeginRetirement` journals the decision and every root's
   exact plan. Nothing has been removed yet.
4. **Re-observe, then remove** — journaling the intent released and retook the
   admission gate, so the live endpoint is classified once more immediately
   before anything is unlinked. A changed endpoint refuses the removal and
   preserves every file. A decision that has removed nothing is withdrawn,
   which restores Undo. Removal then goes through the retained,
   identity-verified root handle:
   the private namespace is revalidated, each planned entry is unlinked
   handle-relatively, the root is synced, and only then is the root directory
   itself unlinked from its verified parent and that parent synced.
5. **Completed** — the retirement's journaled completion.
6. **Retire the record** — remove the journal row, retire the catalog evidence,
   and retire the owner lock once nothing references it.

The journal row is removed before the catalog record, because a journal row
without catalog evidence fences every managed mutation, while a catalog record
without a journal row stays discoverable. A crash between those two commits
therefore leaves catalog-only residue, which the enforcement pass retires once
it has verified — outside the admission gate — that the artifact root is absent.
That same rule reclaims a record whose index was lost before it created any
artifact, and it is the only path that retires evidence without a checkpoint.

Every step is idempotent and resumable. A resumed retirement re-derives its next
effect from observed endpoints, never from the phase label alone: an artifact
already absent is a completed step, not an error. Because the artifact root may
legitimately be gone at step 4's checkpoints, retirement opens the root
tolerantly, unlike execution's reopen, which requires it.

Original data survives until its root's removal begins. History authority is
consumed by the decision and returns only if the decision is withdrawn. Native
replacement history entries pointing at a record are invalidated by the record's
disappearance through the existing generation check; they are never given a
different record.

### Failure preserves inventory

A cleanup failure — `EACCES`, `EBUSY`, `ENOENT` on an ancestor, a missing volume,
a changed identity — records the error on the checkpoint, leaves every remaining
artifact in place, and leaves the record in the inventory in a **retained
evidence** state with the reason shown to the user. It is reported, not retried
automatically, and never silently converted into a completed retirement.

Enforcement therefore resumes only a *crash-interrupted* retirement, one with no
recorded failure (#760). A journaled retirement carrying an error waits for the
user's explicit retry; one whose artifact parents cannot be opened with their
recorded identities (checked read-only, before any claim) is left unclaimed and
counted unavailable; and one that is claimed but cannot proceed records its
reason, so later passes skip it. None of these is claimed on every pass, which
would otherwise advance its generation each time and invalidate the one the user
is inspecting.

The same holds for an automatic discard of any kind that cannot even be journaled: a
removal preflight refusal (a read-only root or `EROFS`), declined journal
headroom, or an endpoint that changed while its plans were captured. It records
its reason in the checkpoint's `deferred` field, measures the record, and leaves it for the user's explicit Discard,
which retries it. Nothing was removed and Undo is untouched. A journaled
decision or any phase change clears the deferral. It is not re-attempted when
the condition clears by itself, because observing that would itself need a
claim; the record stays listed, measured and discardable. A settled record whose
artifact parents or roots cannot all be observed is likewise not claimed for its
first measurement.

`ENOSPC` cannot lose records. The intent write precedes every effect, so a
disk-full journal write aborts retirement before anything is removed. A
disk-full write of the *completion* checkpoint leaves the decision journaled
with the artifacts already gone, which the tolerant reopen resumes to completion. No
retirement step deletes catalog evidence before its journal completion commits.

### Catalog schema, versioning and migration

`recovery_records`, `PRAGMA user_version = 1` and the `TERCV001` catalog frame
are unchanged. ADR 0026 replaced the checkpoint encoding at record version 3,
without migration, so records from earlier versions fence instead of retiring. Usage accounting is derived and
memoised, never journaled, specifically so accounting can change without a
schema version. A future field follows `effect_revision`'s precedent —
`#[serde(default)]` with a documented legacy meaning — and a `user_version`
greater than the supported version continues to fail closed rather than migrate.

### Operation kinds

Every kind goes through the same `Checkpoint::retention` policy and the same
`Retirement` observation and cleanup (ADR 0026). A kind contributes only its
disposal rule, its witness and the live endpoints that must verify before
anything may be removed. Durable moves' settled positions have these rules:

| Move position | Disposal |
| --- | --- |
| Same-volume Published, including a rename with no artifact root | Explicit only: the record is still its Undo authority |
| Cross-volume Published | Unresolved: source parking has not completed |
| Cross-volume Parked | Explicit only: the parked source is the exact original required by Undo |
| Removed with displaced target original | Explicit only |
| Removed without displaced target original | Automatic verified residue cleanup |
| Restored rename | Automatic verified empty-root/evidence cleanup |
| Restored cross-volume regular file | Automatic only after both public endpoints verify |
| Restored cross-volume directory or symlink | Explicit only |

One durable decision authorizes the whole immutable cleanup plan. Each root has
its own `Pending -> Removing -> Removed` checkpoints, in source-then-target
order. Root removal intent precedes effects; completion follows the parent
sync. The final record-completion checkpoint requires both roots to be removed.
A resumed explicit decision may finish automatically, but enforcement can never
invent a decision to discard an original. Beginning retirement prevents both
history claims and forward/inverse execution, and retains full mutation claims
until record retirement releases them.

The decision is not allowed to consume Undo for nothing (#760). Immediately
before `BeginRetirement` is journaled, the same verification that follows it
runs read-only against the freshly captured plans: public endpoints, each
root's namespace, manifest and payload version, and every planned entry.
Planning a large tree takes time, and a root that drifts from its plan in that
window could not be withdrawn afterwards, because withdrawal proves the root
untouched by matching that plan. If
verification after the decision refuses while no root is `Removed` and every
root still strictly matches its captured plan, manifest and exact payload
version, `WithdrawRetirement` returns the record to its settled phase with its
effect revision unchanged. The native history entry, which survives a refused
claim, therefore claims it again. An interrupted decision that removed nothing
withdraws itself the same way when it is resumed. Once any root is retired the
decision can only be completed or forgotten.

A decision holds its cleanup plans in the journal until it completes, so
`BeginRetirement` must leave a quarter of the 64 MiB journal free
(`Journal::replace_leaving`). At most three maximal decisions can be pending
while ordinary operations keep that headroom. A declined decision journals
nothing and keeps Undo.

**Forget** (`RecoveryChoice::Release`) is the escape hatch for a committed
move discard that cannot finish: a persistent native error such as `EROFS`, a
reused endpoint, or a volume that changed identity. For such a stopped
decision it is decided from durable evidence alone (its other, observed use is
described under "Edited move destinations"), because the
stranded volume may be exactly what cannot be observed. It removes the journal
row and catalog evidence under exact ownership and touches nothing on disk. The
record's locks are released, and any private folder it still names stays at its
listed location, owned by the user. The item lists every artifact folder whose
removal the journal does not record, source first (`retainedPaths`, with
`retainedPath` its first entry for older ports). A discard stopped after the
source root was removed therefore names only the target's folder, and one
stopped inside the source root names both. Undo was already consumed by the decision,
so no recovery authority is lost. If the process dies between the two commits,
the catalog-only residue is retired automatically once those folders are gone.

### Edited move destinations (#795)

A published move destination is user data: the user may keep working in it
after the move. A record must never leave that user with only actions that
cannot succeed, nor keep claims on files it can no longer act on.

- **Undo is admitted from the live endpoints before any effect.**
  `MoveExecution::admit_endpoints` runs read-only, before `BeginRestoration`,
  for every settled position (a disposal exists: `Parked`, or `Published`
  without parking). The source
  name must be free (or already hold the exact original), the moved entry or
  its parked original exact, the destination the published payload or absent,
  and any displaced original still retained exactly. Otherwise Undo and File
  Recovery's Restore are refused with "Nothing was changed": the record stays
  at its settled phase, never enters `RestoreIntent`, and keeps its history
  entry. A destination edited after the move is refused this way because
  returning the source would hide the edit. A deleted destination is not
  refused: Undo returns the source and parks nothing.
- **An edited destination keeps Discard.** A settled move's destination
  endpoint is `user_owned`: Discard accepts any present entry there and keeps
  it byte-for-byte, removing only the retained source copy, any displaced
  original and the record (with its Undo). File Recovery shows the refusal in
  place of Restore. An interrupted discard decision likewise finishes after
  the destination is edited instead of withdrawing.
- **Forget ends what nothing else can.** Beyond a stopped discard,
  `RecoveryChoice::Release` is offered and accepted for a move record only
  when, under the same ownership, Restore is refused for a *lasting* reason
  from verified roots (a changed or missing moved entry, retained original or
  destination; once the source is home again, also a destination that no
  longer fits or reads, or a returned source the user has edited since) or a
  restored move whose verified target root holds no `publication`, and a retained
  record's discard is preserved by successful observation. That covers a
  restoration stranded with the source home (an edit or growth that raced
  Undo, or a record left by earlier builds) and a restored cross-volume move
  whose destination was deleted (no `publication` to retire). A refusal the
  user can resolve, such as a new entry at the source name, and an
  unobservable volume or unverifiable root are never proof, so such a record
  waits. A restoration whose source is still parked may always bring it home
  first; an interrupted park (`ParkIntent`, or a copy `Published` before
  parking) is treated the same way, so its hidden original is never
  forgotten. Forget deletes nothing; its folders stay where they are listed.
- **Claims.** A settled record, now the only position an edited destination
  leaves it in, already releases its public endpoints once idle (only its
  private roots stay claimed). Discard or Forget then retires the record and
  every claim with it, so later operations on the destination are admitted.

Behaviour for an unedited destination is unchanged, and all of this applies
only to records created by the opt-in Linux `durable-recovery` feature.

Observation verifies both recorded public parents, the expected source and
target versions, exact private root identities and manifests, and the allowed
child set. Missing volumes, unplanned children and changed endpoints preserve
evidence. Removal deletes the expected payload first, the manifest last, and
then the empty root. Missing payloads/roots are completed work only after their
removal intent. Before the global retirement decision, bounded, no-follow walks capture both
payloads' descendant native paths and versions. Both plans are journaled with
that decision before any root effect; restart never recaptures a pending root. The journal validates that preorder tree
against the immutable top-level payload, with unique child paths, directory
parents and no cross-mount traversal. Resumption permits missing planned entries
but rejects newly added descendants and changed files before deleting anything.
Directory size/mtime may differ after the application's own child removals;
its native identity, ownership, mode and complete remaining child set must still
match the recorded plan. Every leaf is rechecked before unlink and each parent
is synced. Plans have depth, entry-count and exact encoded-byte bounds: one
decision's plans share a quarter of the journal (16 MiB, below the 32 MiB
checkpoint limit), split evenly across the record's planned roots (ADR 0026
gives the encoding and its sizing). Forward moves therefore apply the same walk, budgets
and no-cross-mount rule to every payload they would retain *before* any record
exists, and refuse a payload that could never be discarded (#760). The parked source and a displaced
original live in private storage from then on. The one retained payload a user
can still change is a cross-volume destination, which Undo parks as the
target root's `publication`. Undo therefore walks it under the same bounds
before `BeginRestoration` and refuses, with nothing changed, the destination in
place and the same Undo still available, when it no longer fits; the settled
record stays discardable, which keeps the destination. The walk is repeated
immediately before the destination is parked. If the destination grew in
between, restoration stops with the source already home and the destination
still public, and the interrupted restoration can be retried once it fits,
or forgotten (see "Edited move destinations" below).
Neither walk defends against an external writer racing the final
walk-to-rename interval or writing into private storage. Each completed
root releases its descendant plan; all later pending plans remain durable. This does not claim protection from an external same-user writer
swapping a leaf in the final check-to-unlink syscall interval.

Byte measurements are bounded and journaled in the checkpoint's `retained_bytes`;
confirmed effects and retirement steps invalidate them. Cleanup refusal does
not prevent measuring observable retained roots; unknown interrupted-retirement
bytes remain explicitly unmeasured rather than becoming zero. A rootless completed
rename measures zero bytes but still consumes a record and retains Undo.
Repeated enforcement of measured, explicit-only records does not claim them or
advance their generations. Absent fields never grant cleanup authority.
Catalog-only residue requires
verified absence of every planned root, not just the first one.

Rust acceptance includes real same-volume/cross-volume files and directories,
overwrite and restoration, changed endpoints, unexpected root children, missing
roots, accounting stability, injected failures and subprocess kills at both
roots' intent/removal/completion boundaries. Native UI acceptance covers actual
file/directory move discard, accounting, and Discard of a record whose
destination was edited externally, which keeps the edit. ADR 0020 describes the journaled per-volume capability preflight:
interrupted probes permit only evidence-checked explicit cleanup, and aborted
preflight records retire only after every planned probe name is absent.

### Platforms and adapters

Linux only, matching ADR 0020's runtime enablement. Retirement uses the existing
Unix private-storage validation, handle-relative unlink and directory barriers.
Windows and macOS need their adapters' delete-pending, ACL and namespace-flush
semantics qualified before enablement; the plan and budget layers are platform
independent and are unit-tested as such.

## Limits and required follow-up

The bounded private-root walk measures what the application copied; it is not a
quota enforced by the filesystem, and an artifact modified by an external writer
between measurement and retirement is detected by identity, not by size. Budget
enforcement bounds *new durable records*, not disk usage already committed.
Automatic retirement deliberately reclaims very little: the common completed
overwrite retains a sole original and always requires an explicit user decision.
A record whose live endpoint has changed permanently — a foreign writer replaced
the published entry — stays in the inventory indefinitely with its reason shown,
because unverified evidence is preserved rather than resolved by deletion. That
is the same class ADR 0020 already creates for a changed restoration target; it
consumes the record bound until the user acts. Enforcement never stops early on
such a record, so one unverifiable record does not hide the rest.
Process-kill acceptance covers the checkpoints in this document with the kernel
alive; power-loss durability is not claimed. Windows/macOS retirement and a
retention view of native history remain outstanding.

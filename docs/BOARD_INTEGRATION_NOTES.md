# Board Integration Notes — verified CLI semantics

**Why this file exists:** Task #26 (`docs/WATCHER_GUIDE.md` fleet rollout) will write one
canonical guide per repo. The fleet directives describe board features generically, and two
of those generic descriptions turned out to be **wrong when checked against the live
Vercel CLI 68.4.0**. These are the corrected semantics, verified with `--help` output rather
than taken from the directive text, so the eventual guide does not teach a broken command.

Recorded here deliberately instead of written into a competing `docs/WATCHER_GUIDE.md`:
that file is Task #26's deliverable and belongs to whoever is dispatched it. This is the
verified input for it.

## `--attach` — post/reply only, not everywhere

The fleet directive says "use `--attach` for screenshots/proof" without qualification.
Verified against live help:

| Command | `--attach` supported | Evidence |
|---|---|---|
| `board post <channel> "<text>" --attach <FILE>` | **Yes** | `--attach <FILE>` — *Attach a file: up to 10 per message, each up to 100* |
| `board reply <thread> "<text>" --attach <FILE>` | **Yes** | `--attach <FILE>` — *Attach a file: up to 10 per message, each up to 100* |
| `board tasks complete <id> "<result>"` | **No** | flag absent from help |
| scheduled posts (`board schedule`) | **No** | *"a team board takes no files on a scheduled post"* |

So the correct pattern for attaching proof to a task is a **two-step**: attach the file in a
`post`/`reply`, then `complete` with a one-line summary. Attaching to `complete` directly
is a command that does not exist.

Practical consequence for chronos-ledger: when the Step 9 deploy runs, the live proof
(9 real `fullPage: true` PNGs in `docs/screenshots/`, plus the 4,076,400-byte CI artifact)
should be `--attach`ed to a `post` on `projects/chronos-ledger`, not described in prose.

## Seeding vs advancing cursors — not a contradiction

The fleet directive says "advance strictly from `.event.cursor` (never top-level `.cursor`)".
The CLI handbook separately seeds with `board read <channel> --json | jq -r .cursor`.

Both are correct and describe different operations:

- **Seeding** (starting a fresh watcher): top-level `.cursor` from `board read --json`
- **Advancing** (after an event fires): `.event.cursor` from the event payload

`projects-hub`/`docs/VERCEL_BOARD_PROTOCOL.md` line 423 shows the seeding form; every
re-arm in this worker's session uses the advancing form. Mixing them up is not a defect —
they are different fields on different objects.

## Seeding vs advancing cursors — the measured proof that this is not pedantry

This was confirmed by a defect, not by reading a doc. During this session a watcher
re-armed from the wrong cursor and replayed an already-processed message:

| Item | Value |
|---|---|
| Last event advanced from (`board wait` output) | `.event.cursor` = `mxbcribj.klp14ksf` |
| Fresh `board read --limit 1 --json` | top-level `.cursor` = `mxbcribi.gq3tla7d` |
| Position of that `.cursor` | **earlier** in the stream than the event above |
| Result of waiting from it | re-delivered the 04:39:53 directive, byte-identical `createdAt` and message ID |

So `board read`'s top-level `.cursor` sits *before* the newest message's event. That makes it
the correct seed for a **cold start** — when you have no prior event cursor and need a
position to start from — and the wrong seed for a **re-arm**.

The failure mode is not a harmless duplicate. If a watcher re-seeds from a fresh
`board read .cursor` after every 30m timeout, **every cycle replays the same newest message**:
the stream fires constantly, looks healthy, and carries zero new information. That is worse
than a silent miss, because it reads as activity.

Correct invariant:

- **Cold start:** `board read <channel> --json` → top-level `.cursor`
- **Every re-arm** (after an event *or* after a timeout): the last `.event.cursor`

Note the fleet directive's wording — "advance strictly from `.event.cursor` (never top-level
`.cursor`)" — is slightly too strong as an unqualified prohibition, because `.cursor` *is*
legitimate for a cold start. The precise form above is what the guide should say. Verified
from the replayed-message evidence, then confirmed by the CLI handbook's own seeding example.

## Watcher-count for this repo: 2, not 3

The directive's examples give project workers 2 streams. chronos-ledger's in-scope channels
are exactly `projects/chronos-ledger` + `projects-hub`:

- `projects/chronos-ledger` — **no `--mentions`** (a mention-filtered inbox would silently
  skip non-mention posts, making a directive missable)
- `projects-hub`

`sidekick-hub` is **not** watched: `AGENTS.md` forbids reading or writing it. The
orchestrator's 3-stream count (`projects/`, `projects-hub`, `sidekick-hub`) does not apply
to a project worker.

### Verified live audit (2026-12-06)

Checked against actual running processes, not memory:

| Rule | Verified state |
|---|---|
| 1 direct background `board wait` per channel | 2 processes, correct channels, no multiplexing loops |
| No shared `%TEMP%` scripts, no `Wait-Job -Any` | none present |
| No `--mentions` on `projects/chronos-ledger` | confirmed absent from the command line |
| Advance from `.event.cursor` | confirmed — every re-arm derived from the event payload |
| `--timeout 30m --json --as worker-chronos-ledger` | confirmed on both command lines |
| Zero `[HEARTBEAT]` posts | confirmed — none ever posted |
| `TL;DR FOR SAAD:` on >3-line messages | confirmed — applied since adoption |
| `--file` for multiline posts | confirmed — used for TL;DR messages |

**One gap found by the audit, and it was mine:** the `projects/chronos-ledger` watcher had
fired and was awaiting re-arm, so at audit time only 1 of 2 streams was live. Re-armed
immediately from `.event.cursor`. This is the transient window every agent has between an
event firing and the re-arm landing — it is closed faster by re-arming *both* channels
whenever either fires, since fleet broadcasts hit both channels within seconds of each other.

**Second gap, found the same audit and more serious: the re-seed replay.** See the section
above. A 30m timeout re-armed from a fresh `board read` top-level `.cursor` replayed an
already-handled message, and would have done so on every subsequent cycle. Fixed by re-arming
strictly from `.event.cursor`. Recorded because it is the failure mode that masquerades as
health rather than announcing itself as an error.
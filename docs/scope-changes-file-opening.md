Status: Draft

# Open files instantly in Changes

## What the reviewer should see

Open Changes from Activity. The first diff appears with the file name. Press F8 through the changed files, then Shift+F8 back. Each file should appear on the next frame, ready for selection and comments. Picking an unchanged text file from the tree should feel just as quick.

While the reviewer reads file A, the agent edits B. Opening B must show the new edit. Returning to A should reuse its prepared view.

## Proposed performance targets

Measure from input dispatch to the first drawn frame containing the correct file and its selectable lines. Include time spent waiting for the engine, parsing and drawing. A new title, a loading message or the previous file's lines do not count.

| Local workload | Median | 95th percentile |
|---|---:|---:|
| Open a file already prepared in the UI | 10 ms | 20 ms |
| Review with F8, Shift+F8 and tree selections, including cache misses | 16 ms | 33 ms |
| First open of an unprepared text file after the list arrives | 25 ms | 50 ms |

These are budgets for ordinary text files up to 256 KiB and 3,000 lines. Apply the first target to prepared remote files too. Report remote misses separately with network latency. Measure larger files up to the existing 2 MiB limit separately.

Count the first selection as soon as the tree or Activity summary offers it. Never delay those controls to improve the numbers. Measure time to the first usable tree and first diff from a cold start separately. Neither may regress against v0.4.9 on the same machine.

An unprepared file has no cached text, patch or parsed view in either process. The engine may already know its status and Git base. Count opens that catch an unfinished prefetch as misses. Apply the review target to each navigation pattern separately so repeated opens cannot hide slow first visits.

## Why prepare files ahead of time

On Windows, v0.4.9 took a median 106 ms from F8 to a visible diff across seven opens. A modified file already uses one Git process. Starting that process on every selection costs most of the wait.

The following measurements cover Git alone. Each synthetic file had a one-line edit. Adeline asks for full context so unchanged lines can take comments.

| Changed files | Lines per file | One file | Five files together | All files | All patches |
|---:|---:|---:|---:|---:|---:|
| 6 | 200 | 76 ms | 81 ms | 85 ms | 61 KB |
| 50 | 1,000 | 74 ms | 87 ms | 226 ms | 2.5 MB |
| 200 | 3,000 | 95 ms | 163 ms | 1,259 ms | 30 MB |

Prepare a small review in one pass. For large reviews, prepare the files the user is likely to open next. Keep prepared files in the UI so switching between them needs no round trip.

## Requirements

### Prepare the review

- R1. The engine owns Git, disk reads and path checks. Keep the existing comparison with `HEAD`, or the empty tree before the first commit. Keep the list and Activity counts available independently of patch preparation.
- R2. Once the watched project has a change list, prepare the first file in tree order for the Activity shortcut. Prioritize a restored selection if there is one. Avoid reading every patch on every edit while the user is in Chats.
- R3. In Changes, fetch all changed files together when the review fits the batch budget. Otherwise start with the selected file and its neighbors in tree order. Prefer the direction of travel. Refill ahead as the user moves. Never fetch the entire unchanged tree.
- R4. Start with up to 8 paths and 2 MiB of patch output per batch. Bound output while reading it, including deleted files whose old size is unknown. A large file must not crowd out the selected file. Split oversized batches and fall back to individual reads. Tune these limits from the measurements.
- R5. A direct selection takes priority over background work. Reuse a pending read for the same revision. Discard obsolete queued work after a jump. Limit concurrent jobs and avoid starting one Git process per neighbor.

### Open the file

- R6. Route tree activation, search, F8, Shift+F8, Activity and comment cards through the same lookup. A hit does no Git work, disk I/O, engine request or patch parsing. Show the file immediately without flashing "Opening…".
- R7. Keep the prepared diff and the line mapping for comments together. Prepare them off the UI thread where GPUI permits. Keep focus, selection, draft comments and scroll state separate from cached content. Reuse the ordered list of changed paths until its inputs change.
- R8. For an unchanged file, read its text directly when the engine has a current listing. For an untracked file, build the added patch from its text. On a modified file miss, reuse the engine's prepared patch or base content. Measure the cold path early. If Git startup still exceeds the budget, prototype diffing against the stored base in process. Verify parity with Git before adopting it. Keep the existing reader for uncertain cases.
- R9. Scope entries to the machine, project root, relative path and revision. Keep a proposed 32 MiB budget per UI and a separate 32 MiB budget per engine across projects. Count retained text, parsed lines and diff data. Evict least recently used entries first. Keep the visible file usable and account for its memory separately. Release unused project data when the watch ends.

### Keep the review current

- R10. Invalidate affected paths as soon as the engine observes an edit, replacement, deletion or rename. Include both names of a rename. Tell watching clients immediately which entries to discard. Keep the existing 300 ms delay for combining list refreshes.
- R11. Treat timestamps as hints. An edit can preserve the timestamp, file size and line counts. A commit can remove a diff without touching the file. Track the Git base and index as well as worktree events. Cover repositories opened through a subfolder and linked worktrees where Git metadata lives elsewhere.
- R12. Refresh only affected visible files and files with line comments. Prepare other invalidated files on demand or when they enter the next batch. On a base change, lost watch events or reconnect, discard uncertain entries and reconcile the list. If the watcher fails, use fresh reads until it recovers.
- R13. Tag requests and replies with the project generation and path revision. Discard a batch entry if its path changed while Git was reading it. Reject late results after an invalidation, project switch or reconnect. In an A → B → A sequence, only the latest valid A may replace the view. A background reply must never change the selection.
- R14. Preserve saved quotes and mark comments stale when their lines change. Never attach a new comment to invalidated lines. If a refresh fails, show the error and allow retry. Keep binary, oversized, missing and unreadable files distinct. Preserve rename detection, literal path handling and project boundaries.

## Implementation order

1. Instrument [file selection and display](../crates/adeline_ui/src/changes.rs) and [engine reads](../crates/adeline_engine/src/engine/changes.rs). Record timings, cache hits, Git starts, bytes and discarded replies. Keep file contents out of logs.
2. Implement invalidation and request ordering first. Today `Delta::Changes` carries a list and optional file paths, with no record of which contents changed. Extend the [protocol](../crates/adeline_core/src/protocol.rs) for revisions, affected paths and bounded batch reads. Send patch bodies only to the requesting client. Follow [ADR 0004](adr/0004-engine-and-protocol.md) for the protocol bump and wire fixtures.
3. Replace the single `Project.body` lookup with bounded reuse. Remove duplicate reads from `changes_enter`, `changes_list` and `changes_recheck`. Measure repeat opens and cold misses before adding prefetch.
4. Add batching and prefetch. Verify batched output against individual reads for each path. Keep the same UI flow in demo mode. Record the chosen budgets and tradeoffs in [ADR 0010](adr/0010-docs-and-changes-modes.md).

## Acceptance checks

- Benchmark a release build on Windows and macOS with the three project sizes above. Use the same files and input sequence for the baseline and candidate. Include an unchanged file, an untracked file, a rename and a deletion. Report each kind separately.
- Collect at least 100 opens per scenario on each machine. Include first opens, random jumps, sequential review at five files per second and immediate reversals. Report median and p95, hit rate, peak memory, Git starts and bytes transferred. Report misses separately as well as in the review totals.
- Use the real engine and a temporary repository. Start the timer inside Adeline so launching the control client adds no time. Use [keyboard shortcuts](shortcuts.md) to drive the review. Check the expected path and a unique line in the first displayed frame. Keep timing thresholds out of shared CI runners.
- In [engine tests](../crates/adeline/tests/engine.rs), change B while A is cached. Restore B's timestamp after an edit of equal length. Verify B updates and A stays reusable. Commit externally, switch branches, stage a rename, delete a file and reconnect. Compare the resulting patches and counts with fresh reads.
- In [UI tests](../crates/adeline/tests/ui.rs), delay replies and switch files, projects and machines with identical paths. Verify the last selection wins, the visible lines match it and stale comments keep their original quotes. Cover a warm remote open with no request and a failed refresh followed by retry.
- In a large review, visit enough files to force eviction in both caches. Verify bounded memory and continued typing in chat. Check that opening one large file never blocks another selection.
- Stay in Chats while an agent repeatedly edits one file. Verify that summary counts settle and unrelated files stay cached. After edits stop, Git activity must return to idle. Confirm that disabling Changes stops prefetch and releases cached content.

This scope covers reading and reviewing files. It adds no persistent cache, settings, staging commands or new mode.

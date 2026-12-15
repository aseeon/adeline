# Docs and Changes modes

Docs and Changes are the first modes beyond chat. Both go through the project's engine for every file they read or write, so remote projects work like local ones. `--demo` answers the same requests from `assets/demo-docs.json` and `assets/demo-changes.json`.

## Cards

Cards are a chat reply's links to what a mode shows, such as written docs (`card.rs`).

- The engine makes cards from agent output it has checked. Cards carry no commands: a client can only open the card's route or copy its path.
- A route is `adeline://<mode>/<path>`, relative to the chat's project.
- A chat holds one card per route, so a later change updates the card in place.

## Which files are docs

- A doc's path is relative to the project root, with `/` separators.
- With `respect_gitignore`, files that the project's `.gitignore` files or `.git/info/exclude` ignore are not docs, and neither are files in hidden folders. `.git` itself never holds docs.
- A file that is too large, binary, UTF-16 or not UTF-8 opens read-only.
- A save keeps the file's line endings and its trailing newline, or lack of one.

## The Editor and the Viewer

- Each tool on the Markdown toolbar turns the text and its selection into one `Edit`. Inline styles wrap or unwrap the selection. Line tools set or clear a prefix on every line the selection touches. Block tools put a code fence or a table on lines of their own.
- Offsets are UTF-8 byte offsets. A selection past the end or off a char boundary is clamped, so no input panics. `\r\n` counts as one line end.
- Edits stay in memory until saved. A doc's buffer lives in the shared Editor state while the doc is open, and in its `Doc` otherwise.
- Alert and task bodies in the Viewer are views of their own, with the same extensions.
- The Viewer's renderers run outside the app's entities, so clicks reach `Adeline` as actions that carry the byte offsets of the source they act on.
- Mermaid diagrams render to a PNG at 2x, for high-DPI screens.

## Changes

- The engine runs `git` on a blocking thread, so a slow repository never holds up the engine's task.
- Opening a file asks Git for its patch against `HEAD` first. Starting Git four times per file used to cost about 350 ms on Windows. The engine checks for an empty repository only if that command fails.
- A diff limited to one path shows a rename as an addition. For additions the engine checks the full list and asks for both paths if Git found a rename. It also checks that list for missing files and directories, since a directory path would include every change below it.
- While Changes is on, the open project's changes are watched in every mode, so the Activity panel can sum them.

### Opening files quickly

`scripts/bench-changes.py` measures opens against `docs/scope-changes-file-opening.md`. In v0.4.9 an open took a median 70 to 130 ms on Windows, and most of that was starting Git.

- The engine reads a changed file without Git when its latest listing is current for that path (`changes/fast.rs`). One `git cat-file --batch` per watched project gives the text at `HEAD`, and `similar` diffs it in process. The patch matches `git diff` apart from its `index` line. A watcher event marks the path uncertain until the next listing, and an event under `.git` marks every path uncertain.
- The fast reader leaves to Git what only Git can tell: attributes files, symlinks, CR line ends that `core.autocrlf` would not convert, and an edit that leaves the text equal. `GIT_OPTIONAL_LOCKS=0` keeps the process off the index lock. Its working folder is the project root, so on Windows the root can't be renamed or deleted while Changes watches it.
- The UI keeps prepared files for up to 32 MiB across projects and evicts the least recently opened. The size counts four copies of the text and 256 bytes per line, measured against the process's working set. Parsing runs off the UI thread.
- In Changes the UI prefetches 8 neighbors in tree order: 6 in the direction of travel and 2 behind, with at most 4 reads in flight. Outside Changes it prefetches only the first file, for the Activity shortcut.
- Every `Delta::Changes` drops the project's prepared files, then reloads the open one and the neighbors. The delta doesn't say which files changed, so this is the only safe choice. Dropping only the affected paths needs a protocol change.
- A file that isn't prepared yet waits up to 16 ms, one frame, before the window draws "Loading". A quick read then draws in the first frame. Prefetch replies redraw only when their file is open or has comments.
- Windows Defender scans a file on its first read, about 35 ms for 190 KB. The benchmark reads every file once before it starts, so it measures Adeline. It drives a hidden window, which gets no frames from the OS, so it draws only when the window is dirty, like a visible window would.

## Switching modes

Entering Docs or Changes remembers the Chats selection, and leaving restores it. What Docs shows for each project is kept in `ui_state.rs`.

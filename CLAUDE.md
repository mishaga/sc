# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

`sc` (Swift Commander) is a two-panel terminal file manager (à la Norton/Midnight
Commander) written in Rust with **one dependency** (`libc`, the rust-lang
project's raw POSIX bindings). It runs on macOS and Linux from a single Cargo
binary target (`sc`, sources under `src/`). The repository lives on GitHub;
releases are built by GitHub Actions (see *Releases* below).

## Commands

```sh
cargo build                 # debug build
cargo build --release       # optimized build (LTO, stripped)
cargo run                   # build & run
./target/debug/sc           # run the compiled debug binary directly
cargo fmt && cargo clippy   # both are expected to stay clean
```

- The app puts the terminal into **raw mode + alternate screen**, so it must run in
  a real interactive TTY. It cannot be driven by piping stdin, and a build/CI shell
  won't render it.
- There is **no test target**. Because the UI needs a TTY, behavioural changes are
  verified by driving the binary inside a pty (Python's `pty` module works well:
  fork, set the window size with `TIOCSWINSZ`, write key bytes, read everything
  back) and comparing the captured frames against the previous build. Pure logic (permission/octal math, `Text` width helpers,
  `paths::standardizing`) is best checked by isolating it in a throwaway binary
  rather than wiring up a test harness.

## Architecture

### Single-threaded synchronous render loop

`App::run()` ([src/app.rs](src/app.rs)) is the whole event model — no async, no
threads. Each iteration: consume any pending resize → if a `CopyJob` is in flight,
`pump` one slice of it (keeps the UI responsive and cancellable) → otherwise block on
`term.read_key()` → `handle(key)` → `render()`.

Rendering is **full-frame every iteration**: `render_browser` rewrites every cell
(both panels' rows, status bar), then modal overlays are drawn on top with
`move_cursor`. `Terminal::present()` does *not* clear the screen — correctness relies on
every cell being repainted each frame. This is why stacking overlays (e.g. the
`ListPicker` on top of `InfoDialog`) leaves no artifacts when the top one closes.

### Modal dialogs

Every dialog is a small type in `src/dialogs/` that owns its own state + keyboard
behaviour and returns an outcome enum from `handle()`; **`app` owns all rendering**
(the `render_*` free functions at the bottom of `app.rs`) and applies the outcome.
`App::handle()` dispatches to whichever dialog is active in a fixed priority order.

To add a dialog, touch these five places: an `Option<XDialog>` field on `App`, a branch in
`handle()`, a branch in the `render()` overlay chain, a `start_x`/`handle_x` pair, and a
key binding in `handle_browser`. `InfoDialog` is the richest example — it nests a
`ListPicker` sub-modal (the owner/group choosers) and routes keys to it while open.

The render functions are **free functions, not methods**. That is deliberate: the
overlay chain needs `&mut` on one dialog while reading other parts of `App`, and
`move_cursor` is a free function for the same reason. Taking the dialog by
reference keeps those borrows disjoint.

### Panel: real filesystem vs. archive (the key duality)

A `Panel` ([src/panel.rs](src/panel.rs)) browses **either** the real filesystem
(`archive == None`) **or** the inside of an archive (`archive == Some`, with `inner_path`
tracking the location inside it while `path` stays on the containing directory). Entering
a recognised archive swaps the panel into archive mode; `..` at the archive root swaps it
back.

Most mutating operations guard on `active().archive.is_none()` (you can't write into an
archive). The exception is **F5 copy**: when the source panel is inside an archive it
becomes an *extract/unarchive* into the other (real) panel — see `CopyMode::Extract`.
`ArchiveReader` ([src/archive_reader.rs](src/archive_reader.rs)) is read-only and
**shells out to system tools** (listing, single-member extraction to stdout, and subtree
extraction to a temp dir) instead of taking any decompression dependency.

Which tool is decided once, when the archive is opened, by `Kind::of` on the *suffix*
(sniffing content would mean opening every file the cursor lands on) and then by probing:
the first candidate program that is installed **and** whose listing succeeds wins. `unzip`
handles `.zip`; `tar` handles the tar family; `.rar` / `.7z` need a libarchive-backed tar,
which is what macOS ships as `tar` and Linux usually installs as `bsdtar` — hence the
candidate lists in `Kind::backends`, and `Kind::required` for the "install X" notice when
nothing can read the file. Failing to open reports through `OpenFailure`, which
`Panel::enter` turns into a status-bar message (`NotArchive` stays silent — Enter on an
ordinary file is not an open-the-archive gesture).

Three things about tar shape the code and are easy to regress:

- **No central directory.** Every listing, view and extraction re-reads the archive from
  the start. The listing is therefore parsed once, on entering, and the tree answered from
  memory; only reading bytes goes back to the tool.
- **Two verbose listing layouts.** GNU tar prints `mode owner/group size date time name`,
  libarchive prints `mode nlink owner group size d m t name`. `parse_tar_line` tells them
  apart by the `/` in field 1 and takes the name as the *rest of the line* so spaces
  survive. Directory-ness comes from the mode character as well as a trailing `/`, because
  libarchive lists a directory inside a `.rar` without one.
- **Members must be named exactly as stored.** GNU tar matches extraction patterns
  literally, so `sub/b.txt` finds nothing in an archive that stores `./sub/b.txt`. The
  reader keeps `stored` (inner path → the name as printed) and always passes that form
  back; `prefix` covers directories an archive only implies. Hard links (listed with size
  0, bytes accounted to their target) are followed through `links` for both size and
  content.

### Styling: attributes-first, with the width-accounting gotcha

`style` ([src/utils/style.rs](src/utils/style.rs)) is mostly **terminal attributes**
(reverse/bold/underline) so the user's own colour scheme shows through; only a few
sparse foreground colours carry meaning (green = executable, purple = archive, blue =
symlink / red = broken symlink, red status bar = a notice). Entry colour is decided in
`colour_for()`, driven by `FileItem` flags (`is_executable()`, `is_archive()`,
`is_symlink`/`link_broken`).

**Critical layout rule:** all width math counts `char`s and assumes the string
contains *no* ANSI escape sequences. `text` ([src/utils/text.rs](src/utils/text.rs))
helpers (`fit`, `fit_tail`, `pad`, `rjust`) operate on visible text only. Always fit/pad
**first** and wrap colour/attribute escapes **around** the already-sized string — never
inject escapes before measuring. Dialog body lines must each be exactly `inner_w` visible
columns; lines that contain styling (text fields, the perms strip, owner/group segments)
are padded by hand to compensate.

### Lazy file handling

- `FileViewer` ([src/file_viewer.rs](src/file_viewer.rs)) reads through a `ByteSource`
  (`FileByteSource` = lazy file handle, never fully loaded; `DataByteSource` = in-memory
  bytes extracted from an archive) and scans lines on demand, only as far as the current
  viewport needs.
- `CopyJob` ([src/dialogs/copy_job.rs](src/dialogs/copy_job.rs)) scans the source tree
  up front into a flat op list (so total bytes are known) then copies in bounded slices
  driven by the run loop, allowing a progress bar and a cancel key mid-copy.

### Cross-platform & terminal

`Terminal` ([src/terminal.rs](src/terminal.rs)) owns raw mode, the alt screen,
key decoding (including multi-byte UTF-8 and CSI/SS3 function keys), and resize handling.
`libc` smooths over the platform differences, so there are no `cfg` splits.
SIGWINCH is installed **without `SA_RESTART`** on purpose so a resize interrupts the
blocking `read()` (`read_key()` then returns `Key::Resize` and the frame repaints)
instead of being deferred to the next keypress.

`Executable::run` uses `std::process::Command`, which keeps the child in *our*
process group — the terminal's foreground group — so a full-screen editor can drive
the terminal directly. (Do not add `process_group()`: the child would be stopped by
SIGTTIN/SIGTTOU the instant it touched the terminal, and we would hang in the wait.)

### Path handling

`paths::standardizing` ([src/utils/paths.rs](src/utils/paths.rs)) normalises paths
with two deliberate surprises: `..` in an **absolute** path is resolved *through
symlinks*, while in a relative path it is left alone; and a leading `/private` is
dropped when the shortened path exists (which is what makes the panel show `/tmp/x`,
not `/private/tmp/x`, on macOS). Both behaviours are user-visible in the panel title —
keep them when touching this function.

## Conventions

- Match the existing house style: heavy use of doc comments explaining the *why*, small
  focused types, plain module-level functions for stateless helpers (`text`, `paths`,
  `style`, `byte_size`, `system_accounts`, `file_name`).
- Keep the **essentially-zero-dependency** posture; reach for system tools via
  `std::process::Command` (as `ArchiveReader` does with `unzip` and `tar`) before adding a
  crate.
- Keys are bound in `App::handle_browser`; the F-key map, the in-app help list
  (`dialogs::help_dialogs::MAIN_ENTRIES`) and the README key table should stay in sync
  when bindings change.
- `usize` arithmetic on layout values uses `saturating_sub`, so a terminal too small
  for a layout clamps to zero instead of underflowing.

## Releases (GitHub Actions)

[.github/workflows/release.yml](.github/workflows/release.yml) runs on every push to
`main`; there is no separate PR/check workflow, so `cargo fmt` / `cargo clippy` are not
enforced by CI. Five jobs:

1. **`semantic-release`** ([.releaserc.json](.releaserc.json)) picks the next version
   from Conventional Commits — breaking change or type `release` → major, `feat` →
   minor, anything else → patch, scope `no-release` → no release at all (and so no
   build). Tags are bare `X.Y.Z`, no `v` prefix. The version reaches the other jobs as
   the step output `version`, written to `$GITHUB_OUTPUT` by `@semantic-release/exec`.
2. **`build`** — a matrix of four targets (`{aarch64,x86_64}-unknown-linux-musl`,
   `{aarch64,x86_64}-apple-darwin`) cross-compiled on one Linux runner in
   `rust:1.97-trixie` with `cargo-zigbuild`. Before building it stamps the release
   version into `src/version.rs` and `Cargo.toml`, so the committed values are
   placeholders and need no manual bump. The two Linux targets are also packed into
   `swift-commander_<version>_<arch>.deb` by
   [.github/debian/build-deb.sh](.github/debian/build-deb.sh) from the
   [control template](.github/debian/control).
3. **`publish`** attaches all four `sc-<os>-<arch>.tar.gz` and both `.deb` to the GitHub
   release in one go, so a release never carries only some platforms.
4. **`homebrew`** renders [.github/homebrew/sc.rb](.github/homebrew/sc.rb) (version +
   the sha256 of each tarball, hashed from the release itself) and pushes it to
   `Formula/sc.rb` in the `mishaga/homebrew-tap` repository, so users install with
   `brew install mishaga/tap/sc`. Pushing to another repository needs the
   `HOMEBREW_TAP_TOKEN` secret (a fine-grained PAT, Contents read & write on the tap
   only). Change the formula in the template here, never in the tap — every release
   overwrites it. Renaming or adding a release asset means updating the template too.
5. **`apt`** downloads the release's `.deb` files, turns them into a signed APT repository
   with [.github/debian/build-repo.sh](.github/debian/build-repo.sh) (`apt-ftparchive`,
   one suite `stable`, component `main`) and deploys it to GitHub Pages at
   `https://mishaga.github.io/sc`. The site is rebuilt from scratch every release and
   holds only the newest packages. Signing needs the `APT_SIGNING_KEY` secret (an
   armored secret key with no passphrase); its public half is published as
   `swift-commander.gpg`. Users trust that key once when adding the repository, so
   rotating it breaks every existing install until its user re-downloads the key.
   Pages must be set to deploy from GitHub Actions.

Traps the workflow comments explain, easy to break when editing it:

- **Darwin is not stripped** (`CARGO_PROFILE_RELEASE_STRIP=false`): the post-link GNU
  `strip` invalidates zig's ad-hoc signature and arm64 macOS kills the binary
  ("Killed: 9").
- **Never put `-C linker=…` in `RUSTFLAGS`**: cargo-zigbuild then silently skips zig and
  the Apple targets stop linking.
- **Assets stay `.tar.gz`**: tar does not carry `com.apple.quarantine` onto the extracted
  binary (Archive Utility does for `.zip`), and it keeps the executable bit.
- **The apt package is `swift-commander`, not `sc`**: Debian/Ubuntu already ship an
  unrelated `sc` (a spreadsheet, version 7.x, also `/usr/bin/sc`) that would outrank a
  package of ours with the same name, hence `Conflicts: sc`.
- `CARGO_ZIGBUILD_VERSION` and `ZIG_VERSION` are pinned together — cargo-zigbuild has to
  understand the zig it drives.

## Behaviour worth knowing

**Archive formats.** `sc` enters `.zip`, the tar family, `.rar` and `.7z` (see the
archive section above), all through one code path:

- Member names are normalised for browsing — a leading `./` is stripped and `..`
  components reject the entry — so an archive built with `tar -cf x.tar .` shows no `.`
  row.
- tar's own bookkeeping members (`pax_global_header`, `PaxHeaders.N/…`) are hidden.
- A hard-link member shows and reads its target's bytes instead of appearing empty.
- Extraction checks the result with `symlink_metadata`, so extracting a symlink member
  whose target was not extracted alongside it succeeds as a symlink rather than reporting
  "could not extract".
- Enter on an archive that cannot be opened shows a notice ("Cannot read x.tgz", or
  "Cannot open x.rar: bsdtar is not installed") rather than looking ignored.

**Multi-selection.** `Space` / `Insert` / `Shift+↓` toggles a mark on the entry under
the cursor (drawn in yellow) and steps down, `Shift+↑` toggles and steps up, `*` inverts
the marks (select all when nothing is marked; `..` stays unmarkable); while any entries
are marked, F5 / F6 / F8 act on the marked set instead of the cursor, each entry keeping
its own name (the copy/move dialog shows a count and no rename field). Marks live per
panel (`Panel::marked`, a set of names valid only for the current location — cleared on
any navigation, pruned on reload) and `CopyJob` carries multiple top-level roots,
cancel/failure removing only the partially-written destination.

**Viewer line wrapping and sideways scrolling.** By default the viewer cuts lines at the
right edge; `←` / `→` scroll sideways one character at a time (never past the end of the
longest visible line; the status bar shows `col N` while scrolled) and `W` toggles
wrapping onto continuation rows with a blank gutter. `FileViewer` tracks a sub-row inside
the top line so a line longer than the whole screen still scrolls through, hands the app
pre-cut `Row`s, and a search hit scrolls sideways (or down through a wrapped line) to
bring the matched text itself on screen.

**`modifyOtherKeys` level 2.** `Terminal::enable_enhanced_keys` requests
`CSI > 4 ; 2 m`. Level 1 would only report combos that have *no* legacy encoding, so
`Ctrl+3` would keep its legacy byte `0x1B` — indistinguishable from `Esc` — and the
Group-column toggle would be unreachable on terminals that implement `modifyOtherKeys`
rather than the kitty protocol. Level 2 reports modified keys as escape sequences even
when a legacy code exists, so `Ctrl`+letter and `Ctrl+2/4/5/6` arrive as
`CSI 27;5;<code> ~` instead of raw control bytes; `read_key()` decodes both, and
`plain_key()` covers the unmodified reports (notably `Esc`) that a terminal may also
route through the escape format at this level. Every binding has to work in all three
encodings — escape-sequence, kitty CSI-u, and legacy control byte.

**OS error wording.** Error notices that come from the OS show the `strerror` text
("Permission denied"), not a localized message. This affects the `Create failed` /
`Update failed` / `Delete failed` / `Move failed` / `Owner/group not changed` /
`copied, but source not removed` notices.

# Swift Commander (sc)

A small two-panel terminal file manager (à la Norton Commander), written in Rust.
Runs on **macOS** and **Linux**.

![sc with two panels](docs/screenshot.png)

## Install

With [Homebrew](https://brew.sh), on macOS or Linux:

```sh
brew install mishaga/tap/sc
```

`brew upgrade sc` picks up new releases. The formula installs the same prebuilt
binaries as the releases page, so no Rust toolchain is needed.

### Debian / Ubuntu (apt)

Add the repository once:

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://mishaga.github.io/sc/swift-commander.gpg | sudo tee /etc/apt/keyrings/swift-commander.gpg > /dev/null
echo "deb [arch=amd64,arm64 signed-by=/etc/apt/keyrings/swift-commander.gpg] https://mishaga.github.io/sc stable main" | sudo tee /etc/apt/sources.list.d/swift-commander.list
sudo apt update
```

then install it, and get new releases with `apt upgrade` from then on:

```sh
sudo apt install swift-commander
```

The package is called `swift-commander`, while the command it installs is still
`sc`: Debian and Ubuntu already have an unrelated package named `sc` (a text-mode
spreadsheet), which also installs `/usr/bin/sc`. The two cannot be installed
together, so installing `swift-commander` removes that one. The binary is
static, so the same package works on every Debian and Ubuntu release, on amd64
and arm64. The `.deb` files are also attached to each release.

### Manual download

Each release publishes a `.tar.gz` per platform — `sc-macos-arm64`,
`sc-macos-amd64`, `sc-linux-arm64`, `sc-linux-amd64`. Download the one for your
machine from the releases page and unpack it with `tar`:

```sh
tar xzf sc-macos-arm64.tar.gz
./sc
```

Extracting with `tar` matters on macOS: the browser marks the downloaded file
with `com.apple.quarantine`, and `tar` does not carry that flag onto the binary
it unpacks. Unpacking the archive by double-clicking it in Finder, or fetching a
bare binary instead, leaves the flag in place and Gatekeeper refuses to run it
("Apple could not verify …"). If you hit that dialog anyway, clear the flag by
hand:

```sh
xattr -d com.apple.quarantine ./sc
```

The binaries are ad-hoc signed, not notarized with an Apple Developer ID.

## Features

- Two side-by-side panels listing files with columns you can show or hide:
  - **indicator** — `/` directory, `@` symbolic link, ` ` (blank) regular file
  - **permissions** — Unix style, e.g. `drwxr-xr-x`
  - **owner** / **group** — the file owner's and group's account names
  - **size** — in bytes (or human-readable)
  - **created** / **modified** — timestamps (hidden by default)
  - **filename**
- A `..` entry for stepping up one directory (the current `.` is hidden).
- Archives browse like directories: press `Enter` on a `.zip`, on the tar family
  (`.tar`, `.tar.gz` / `.tgz`, `.tar.bz2` / `.tbz2`, `.tar.xz` / `.txz`,
  `.tar.zst`, …), or on a `.rar` / `.7z`, and the panel steps inside it. `F3`
  views a file within, `F5` extracts an entry to the other panel, and `..` at the
  archive root steps back out. Archives are read-only.
  Reading is delegated to system tools rather than to a bundled decompressor:
  `unzip` for ZIP and `tar` for everything else. `.rar` and `.7z` need a
  libarchive-backed `tar` — which is what macOS ships; on Linux install
  `bsdtar` (Debian/Ubuntu: `libarchive-tools`). When no tool can read a format,
  `Enter` says so in the status bar instead of doing nothing.
- Directories are listed before files; both groups are sorted by name.
- Multi-selection: `Space` (or `Insert`, or `Shift+↓`) marks the entry under
  the cursor — shown in yellow — and steps down, so holding it sweeps a range;
  `Shift+↑` marks while stepping up; `*` inverts the marks (so with nothing
  marked it selects everything — never `..`). While anything is marked, `F5`
  copy, `F6` move and `F8` delete act on the whole marked set (each entry keeps
  its own name); with nothing marked they act on the cursor entry as usual.
  Marks are cleared by navigating away.
- A status bar at the bottom.
- Mostly relies on the terminal's own colour scheme — layout uses only
  reverse/bold/underline attributes, so it inherits your background and text
  colour (e.g. black background, grey text). A few foreground colours are added
  for meaning: green for executable files, purple for archives, blue for
  symlinks (red when the link is broken), yellow for marked entries, and a red
  status bar when a notice is shown.

## Keys

### Panels

| Key                 | Action                                        |
|---------------------|-----------------------------------------------|
| `Tab`               | Switch the active panel                       |
| `Enter`             | Enter the selected directory / archive / `..` |
| `↑` / `↓`           | Move the cursor                               |
| `PgUp` / `PgDn`     | Move by a screenful                           |
| `Home` / `End`      | Jump to the first / last entry                |
| `Space` / `Insert`  | Select / deselect the entry (shown yellow)    |
| `Shift+↑` / `Shift+↓` | Select / deselect and move up / down        |
| `*`                 | Invert the selection (select all when none)   |
| `Ctrl+S`            | Search: type to jump to an entry              |
| `Ctrl+R`            | Refresh / reload both panels                  |
| `Ctrl+C`            | Open an empty command prompt (see below)      |
| `Ctrl+H`            | Toggle human-readable file sizes              |
| `Ctrl+1` … `Ctrl+6` | Toggle Perm/Owner/Group/Size/Created/Modified |
| `Ctrl+T`            | Create a file (name, mode, owner)             |
| `F3`                | View the selected file as text                |
| `F4`                | Edit the file in a console editor             |
| `F5`                | Copy / unarchive to the other panel           |
| `F6`                | Move / rename to the other panel              |
| `F10`               | Quit                                          |
| any text            | Start typing a shell command (see below)      |

Note: `Ctrl+1` … `Ctrl+6` have no classic terminal encoding for every digit, so
`sc` enables the kitty keyboard protocol and xterm's `modifyOtherKeys` on
startup. In terminals supporting either (iTerm2, kitty, Ghostty, WezTerm,
xterm, …) all six combos work; in terminals with neither (e.g. macOS
Terminal.app) only `Ctrl+2` / `Ctrl+4` / `Ctrl+5` / `Ctrl+6` arrive as classic
control codes — `Ctrl+1` sends nothing and `Ctrl+3` is indistinguishable from
`Esc`.

`modifyOtherKeys` is requested at **level 2** specifically so that `Ctrl+3`
works. Level 1 reports only combos that have no legacy encoding: `Ctrl+1` comes
through as an escape sequence, but `Ctrl+3` keeps its legacy byte `0x1B` — the
exact byte the `Esc` key sends, leaving the two impossible to tell apart. Level
2 reports modified keys as escape sequences even when a legacy code exists.

### Run command

Typing any printable character (except `Space` and `*`, which select) opens a
small prompt (pre-filled with that character) to run a shell command in the
active panel's directory; `Ctrl+C` opens the same prompt empty. Press Enter to run it. The command is given the
whole terminal, so it can read input and draw freely — this handles anything
that prompts, such as `sudo apt upgrade` or `docker system prune`, as well as
full-screen tools. `sc` suspends while the command runs and waits for Enter
afterwards so you can read the output, then refreshes both panels.

A few commands are special-cased: `touch` and `mkdir` need no terminal, so
they run in place (no suspend, no extra Enter) and the cursor moves to the
created entry; `cd` would change nothing in a subshell, so instead the active
panel navigates to the directory (`~` is expanded, relative paths resolve
against the panel, and a bare `cd` goes home).

### File viewer (F3)

`F3` opens the selected file in a read-only, scrollable text view with line
numbers. It only opens files — directories and symlinks pointing to a
directory are ignored. Tabs are expanded and control characters are replaced so
binary files don't corrupt the display. Long lines are cut at the right edge
(marked with `~`) and read with `←` / `→`; `W` wraps them onto further rows
instead.

| Key             | Action                                              |
|-----------------|-----------------------------------------------------|
| `↑` / `↓`       | Scroll one line                                     |
| `PgUp` / `PgDn` | Scroll one screenful                                |
| `Home` / `End`  | Jump to the start / end of the file                 |
| `←` / `→`       | Scroll sideways through long lines (when not wrapped) |
| `W`             | Toggle line wrapping                                |
| `F7`            | Search — jump to next / previous match              |
| `F1`            | Show the file-viewer help                           |
| `F10` / `Esc`   | Close the viewer and return to the panels           |

## Build & run

```sh
# build debug version
cargo build
# build debug version and run it
cargo run
```

Or run the compiled binary directly:

```sh
./target/debug/sc
```

For an optimized build:

```sh
cargo build --release
./target/release/sc
```

The release profile already enables LTO and strips symbols.

The app must be run in an interactive terminal (it puts the terminal into raw
mode and uses the alternate screen buffer, restoring everything on exit).

## Build a static Linux binary

`musl` targets link statically by default, and `sc` needs no C toolchain
(`libc` is FFI declarations only), so a self-contained binary is one command:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
```

Or in Docker, without touching the host toolchain:

```sh
docker run --rm -v "$PWD:/app" -w /app rust:1-alpine cargo build --release
# specify `--platform` if needed:
# docker run --rm -v "$PWD:/app" -w /app --platform linux/amd64 rust:1-alpine cargo build --release
```

## Dependencies

One: [`libc`](https://crates.io/crates/libc), the rust-lang project's raw POSIX
bindings. It is needed for `termios` (raw mode), `poll`, `sigaction`
(SIGWINCH), `chown`, and the `passwd`/`group` databases, none of which the
standard library exposes. Everything above that layer — the terminal driver, key
decoding, layout, archive browsing, the copy engine — is written by hand, so the
project stays free of third-party libraries.

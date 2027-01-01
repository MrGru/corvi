<p align="center">
  <img src="app/assets/corvi@2x.png" width="96" alt="Corvi">
</p>

<h1 align="center">Corvi</h1>

<p align="center">
  <strong>Think freely. Write instantly. Own your notes.</strong>
</p>

<p align="center">
  A fast, lightweight, local-first note-taking app<br>
  built with Rust and <a href="https://nsh.dev">NSH</a>.
</p>

<p align="center">
  <strong>English</strong> · <a href="README.vi.md">Tiếng Việt</a>
</p>

<p align="center">
  <img src="docs/preview.png" width="900" alt="Corvi">
</p>

Every note is a plain `.md` file in a folder you choose. The SQLite index is only a cache: delete it and Corvi rebuilds it.

The app's interface is in Vietnamese and English.

## Features

- Visual editor over plain Markdown files, with a switch to the Markdown source
- Images and videos in the note: paste, drop or type `/`; `![[file.png|300]]` sets the width
- `[[Links]]`, backlinks, tags, tasks and properties
- Full-text search that ignores Vietnamese diacritics
- Split panes side by side or stacked, and notes in windows of their own: drag tabs between them; the layout comes back when you reopen Corvi
- Saved views of your notes: table, list, Kanban, calendar and gallery; type `/` to put a board, a calendar or a database in a note
- Atomic writes, version history, trash, drafts and verified backups
- Updates itself: a button appears when a new version is out
- Import from CSV, HTML, Markdown, PDF and Notion exports; export to HTML and CSV

## Download

Get the latest build from [Releases](https://github.com/MrGru/corvi/releases).

| System | File |
|---|---|
| Windows 10 1809+ (64-bit) | `Corvi-<version>-windows-x64-setup.exe`, or the `.zip` to run without installing |
| macOS 14+ (Apple silicon) | `Corvi-<version>-macos-arm64.zip` |
| Linux x86_64 (Ubuntu 24.04 or newer, or glibc 2.39+ with GTK 4.14+) | `Corvi-<version>-linux-x64.deb`, or the `.tar.gz` |

Android and iOS builds will come later.

The macOS app is signed with a Developer ID and notarized by Apple: unzip it, move Corvi to Applications and open it.
The Windows build is not signed yet, so SmartScreen may warn about an unknown publisher. Choose
**More info → Run anyway**.

On Debian and Ubuntu, `apt` installs the libraries Corvi needs with it:

```bash
sudo apt install ./Corvi-<version>-linux-x64.deb
```

### Updates

Corvi looks for a new version when it starts, when you come back to it, and every hour while it is open. When there
is one, a button appears at the bottom of the sidebar: press it to download, then again to restart into the new
version (or it installs when you quit). The `.deb`, and any copy in a folder you cannot write to, opens the download
page instead.

## Your files

Inside your notes folder, Corvi keeps its own data (views, templates, trash, history, drafts, favorites) in
`.notes/` and pasted or dropped files in `attachments/`. The index lives in the app's cache folder, outside your notes.

## Shortcuts

Shortcuts can be changed in the app.

| macOS | Windows / Linux | Action |
|---|---|---|
| `⌘N` | `Ctrl+N` | New note |
| `⌘O` | `Ctrl+O` | Quick open (works without diacritics) |
| `⌘P` | `Ctrl+P` | Command palette |
| `⌘⇧F` | `Ctrl+Shift+F` | Search all notes: words, `"a phrase"`, `-exclude`, `OR`, `tag:`, `path:`, `title:` |
| `⌘F` | `Ctrl+F` | Find and replace in the note |
| `⌘[` / `⌘]` | `Ctrl+[` / `Ctrl+]` | Back / forward |
| `⌘⇧H` | `Ctrl+Shift+H` | Home page |
| `⌘⇧E` | `Ctrl+Shift+E` | Reading ↔ editing |
| `⌘⇧M` | `Ctrl+Shift+M` | Visual editor ↔ Markdown source |
| `⌘\` / `⌘⇧\` | `Ctrl+\` / `Ctrl+Shift+\` | Split the pane to the right / down |
| `⌘⌥\` | `Ctrl+Alt+\` | Go to the next pane |
| Drag a tab | Drag a tab | Along the bar: reorder. To an edge of a pane: split it. To its middle or its tabs: move there. Out of the window: a window of its own (`Esc` puts it back) |
| `⌘W` / `⌘⇧T` | `Ctrl+W` / `Ctrl+Shift+T` | Close tab / reopen the last closed tab |
| Middle-click a tab | Middle-click a tab | Close that tab |
| `⌘V` | `Ctrl+V` | Paste; an image or a file goes into `attachments/` (`⌘⇧V` / `Ctrl+Shift+V` in the Markdown source) |
| `⌘-click` | `Ctrl-click` | Open a `[[link]]` |
| `⌘⇧S` / `⌘⇧B` | `Ctrl+Shift+S` / `Ctrl+Shift+B` | Show or hide the sidebar / details |
| `⌘,` | `Ctrl+,` | Display settings |

## Development

| Folder | Contents |
|---|---|
| `core/` | `corvi-core`: the vault, Markdown parser, index, search and views, plus the `corvi` command line |
| `app/` | The NSH app. See [app/README.md](app/README.md) and [app/DESIGN.md](app/DESIGN.md) |
| `bench/` | `corvi-bench`: fixed test vaults and measurements; results are in `bench-results/` |

You need Rust and [NSH 0.12.0](https://nsh.dev/docs/installation). Building on Linux also needs
`clang libgtk-4-dev`; on Windows, the Visual Studio C++ Build Tools.

Run the tests:

```bash
cargo test --workspace
```

Run the app, from `app/`:

```bash
nsh run
```

Package it for the system you are on (`macos`, `windows` or `linux`), also from `app/`. The result is in `app/.nsh/out`:

```bash
nsh package --target macos
```

Use the command line on a notes folder (run it without arguments to list every command):

```bash
cargo run -p corvi-core --bin corvi -- search "<folder>" meeting
```

Performance numbers and what has been tested on each platform are in the
[M0 report](docs/M0-report.md) (Vietnamese).

## Releasing

Push a version tag. [GitHub Actions](.github/workflows/release.yml) builds the Windows, macOS and Linux
apps with that version and publishes them as a GitHub Release. A tag with a suffix, such as `v1.1.0-beta.1`,
becomes a pre-release, which installed apps are not offered.

The release also carries `latest.json` and one archive per platform (`-macos-aarch64.tar.gz`,
`-windows-x86_64.zip`, `-linux-x86_64.tar.gz`): installed apps update from them, so keep them there.

The macOS app is signed and notarized with these repository secrets (Settings → Secrets and variables → Actions).
Without them the release stops:

| Secret | Value |
|---|---|
| `MACOS_CERTIFICATE` | The *Developer ID Application* certificate with its private key, exported as `.p12`, in base64 |
| `MACOS_CERTIFICATE_PWD` | The password given when exporting the `.p12` |
| `MACOS_NOTARY_API_KEY` | The App Store Connect **team** API key, `AuthKey_<Key ID>.p8`, in base64 |
| `MACOS_NOTARY_API_KEY_ID` | Its Key ID |
| `MACOS_NOTARY_API_ISSUER_ID` | The Issuer ID shown above the list of keys |

```bash
git tag v1.0.1
```

```bash
git push origin v1.0.1
```

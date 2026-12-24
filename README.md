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
- `[[Links]]`, backlinks, tags, tasks and properties
- Full-text search that ignores Vietnamese diacritics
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

The builds are not signed with a developer certificate yet:

- **macOS** blocks the first launch. Move Corvi to Applications, try to open it once, then choose
  **Open Anyway** in System Settings → Privacy & Security.
- **Windows** SmartScreen may warn about an unknown publisher. Choose **More info → Run anyway**.

On Debian and Ubuntu, `apt` installs the libraries Corvi needs with it:

```bash
sudo apt install ./Corvi-<version>-linux-x64.deb
```

### Updates

Corvi looks for a new version when it starts and every 6 hours. When there is one, a button appears at the bottom
of the sidebar: press it to download, then again to restart into the new version (or it installs when you quit).
The `.deb`, and any copy in a folder you cannot write to, opens the download page instead.

## Your files

Inside your notes folder, Corvi keeps its own data (views, templates, trash, history, drafts, favorites) in
`.notes/` and pasted or dropped files in `attachments/`. The index lives in the app's cache folder, outside your notes.

## Shortcuts

Use Ctrl instead of ⌘ on Windows and Linux. Shortcuts can be changed in the app.

| Keys | Action |
|---|---|
| ⌘N | New note |
| ⌘O | Quick open (works without diacritics) |
| ⌘P | Command palette |
| ⌘⇧F | Search all notes: words, `"a phrase"`, `-exclude`, `OR`, `tag:`, `path:`, `title:` |
| ⌘F | Find and replace in the note |
| ⌘[ / ⌘] | Back / forward |
| ⌘⇧H | Home page |
| ⌘⇧E | Reading ↔ editing |
| ⌘⇧M | Visual editor ↔ Markdown source |
| ⌘\ | Keep this note in a side pane |
| ⌘W / ⌘⇧T | Close tab / reopen the last closed tab |
| ⌘⇧V | Paste an image or file into `attachments/` |
| ⌘-click | Open a `[[link]]` |
| ⌘⇧S / ⌘⇧B | Show or hide the sidebar / details |
| ⌘, | Display settings |

## Development

| Folder | Contents |
|---|---|
| `core/` | `corvi-core`: the vault, Markdown parser, index, search and views, plus the `corvi` command line |
| `app/` | The NSH app. See [app/README.md](app/README.md) and [app/DESIGN.md](app/DESIGN.md) |
| `bench/` | `corvi-bench`: fixed test vaults and measurements; results are in `bench-results/` |

You need Rust and [NSH 0.9.0](https://nsh.dev/docs/installation). Building on Linux also needs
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

```bash
git tag v1.0.1
```

```bash
git push origin v1.0.1
```

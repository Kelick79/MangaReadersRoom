# Manga Readers Room

**A quiet, fast reading room for manga, comics and novels.**

By **Kelick - Directed by Human**

Manga Readers Room is a light Windows reader for image folders, ZIP / CBZ
archives and text novels. Japanese right-to-left two-page spreads are done
right, your viewing settings follow each series, and your reading position
is saved on every page. Nothing extra to install, nothing left behind.

- [Download the latest release](https://github.com/Kelick79/MangaReadersRoom/releases/latest)
  (installer `setup.exe` or portable zip)
- [What's new](CHANGELOG.md)

## Features (v0.2.1)

- **Japanese manga mode**: right-to-left, two-page spreads, cover alone.
  Wide pages are shown alone automatically; one key fixes pairs that are
  out of step.
- **Settings follow the series**: defaults → series → this book. Change
  something on volume 1 and volume 2 opens the same way. "This book only"
  and "Reset this book" for exceptions.
- **Reliable saving**: position saved about a second after each page turn,
  written in the background, and again on exit.
- **Next volume**: one notice on the last page, press "next" again to open
  the next volume.
- **Fit and zoom**: page, width, height or original size; zoom with
  drag-to-pan; Space scrolls a tall page before turning it.
- **Picture quality**: GPU linear-light Lanczos scaling with sharpening,
  brightness, contrast and gamma.
- **Viewing options**: backdrop colour, gap between pages, and optional
  gutter shadow, page-turn animation and page number.
- **Text novels (.txt)**: encoding detection (UTF-8, UTF-16, CP949,
  Shift-JIS), two-page book layout, four themes, serif / sans or your own
  font, size, line spacing, margins, chapters and table of contents.
- **Library home**: cover bookshelf, continue reading, series with volume
  counts, filters (reading, finished, comics, novels) and search. Follows
  Windows light / dark, or pick Night (graphite) or Day (paper and wood).
- **Calm screen**: reading bars stay hidden until you move the mouse to the
  top or bottom edge (Tab pins them). Right-click a page for the view menu.

Planned: PDF (0.3), reading history and bookmarks (0.4), automatic pairing
suggestions (0.5).

## Install

- **Installer (`setup.exe`)**: per-user, no admin rights. Installing a new
  version over an old one keeps your library and reading positions.
  Registers under "Open with" only and never takes over your default apps.
  Optional folder right-click menu. Uninstall removes the program and its
  registry entries, and asks whether to delete your library data too.
- **Portable zip**: unzip anywhere. Data is kept next to the exe.
- **Nothing else to install**: no VC++ redistributable, WebView2 or .NET.
  See the [design notes](docs/DESIGN.md) (Korean).

Windows may show a SmartScreen warning because the builds are not
code-signed yet. Choose "More info → Run anyway".

## Keyboard and mouse

| Key | Action |
|---|---|
| ← / → | Turn page (in right-to-left mode ← is next) |
| Space, PgDn, ↓ / Shift+Space, PgUp, ↑ | Next / previous (a tall page scrolls first) |
| Wheel | Next / previous ("always turn" in Settings); Ctrl+wheel zooms |
| Mouse back / forward buttons | Previous / next |
| Click left or right side of the page | Turn in reading direction (Settings: half / edges only / off) |
| Right-click | View menu |
| Home / End | First / last page |
| [ / ] | Previous / next volume |
| D | Two pages ↔ one page |
| R | Right-to-left ↔ left-to-right |
| C (S) | Swap pairs: on the first page, cover alone; later, re-pair from the current page |
| 1 2 3 4 | Fit page / width / height / original |
| + − 0 | Zoom in / out / reset (drag to pan when zoomed) |
| Q | High quality ↔ bilinear |
| F, F11, Alt+Enter | Full screen |
| Tab | Pin / auto-hide the reading bars |
| Esc | Close menu or window, leave full screen, otherwise back to the library |
| Ctrl+, | Settings |
| ? | Shortcut list |
| T | (Novel) Table of contents |
| Click left third / rest of the page | (Novel) Previous / next page |

## Languages

English (default), Korean, Japanese, Simplified Chinese, Traditional
Chinese, Spanish, Brazilian Portuguese, French, German, Russian. Follows
your Windows language; change it in Settings → General. Translations live
in `locales/*.txt`.

## Where your data lives

- If `portable.txt` sits next to the exe: `<exe folder>\data`
- Otherwise: `%APPDATA%\MangaReadersRoom`

Delete that one folder and no trace is left.

## Build

```sh
cargo run --release -- <folder|file.zip|image>
cargo test --lib
```

GitHub Actions builds the Windows exe, installer, portable zip and MSIX.
Publishing a GitHub Release attaches the installer and portable zip to it.
Microsoft Store packaging is described in [docs/STORE.md](docs/STORE.md).

## For maintainers: release text

- [CHANGELOG.md](CHANGELOG.md): one section per version, written in
  English. That section is pasted as the GitHub Release body.
- [docs/DESCRIPTION.md](docs/DESCRIPTION.md): tagline, short and long
  description and feature bullets for README, releases and the Store.
  Update both with every release.

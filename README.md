# Manga Readers Room

**A quiet, fast reading room for manga, comics and novels.**

By **Kelick - Directed by Human**

Manga Readers Room is a light Windows reader for image folders, ZIP / CBZ,
RAR / CBR and 7z / CB7 archives, picture EPUBs, PDFs and text novels. Japanese right-to-left two-page spreads are done
right, your viewing settings follow each series, and your reading position
is saved on every page. Nothing extra to install, nothing left behind.

**[Website and feature tour](https://kelick79.github.io/MangaReadersRoom/)** ·
**[Download for Windows](https://github.com/Kelick79/MangaReadersRoom/releases/latest)**
(installer `setup.exe` or portable zip) ·
[What's new](CHANGELOG.md)

[![Manga Readers Room library](docs/images/library-night.webp)](https://kelick79.github.io/MangaReadersRoom/)

## Features (v0.5.2)

- **Japanese manga mode**: right-to-left, two-page spreads, cover alone.
  Wide pages are shown alone automatically; one key fixes pairs that are
  out of step.
- **Settings follow the series**: defaults → series → this book. Change
  something on volume 1 and volume 2 opens the same way. "This book only"
  and "Reset this book" for exceptions.
- **Reliable saving**: position saved about a second after each page turn,
  written in the background, and again on exit.
- **Quick and never stuck**: pages are prepared ahead on background threads
  and black-and-white pages take a fast path of their own, so leafing through
  a book stays smooth. Books open in the background, so a sleeping external
  drive shows "Opening …" instead of freezing the window.
- **Next volume**: one notice on the last page, press "next" again to open
  the next volume.
- **Fit and zoom**: page, width, height or original size; zoom with
  drag-to-pan; Space scrolls a tall page before turning it.
- **Webtoons**: books of very tall strips open in Scroll view, one
  continuous column; Single, Two pages and Scroll are one switch.
- **Picture quality**: GPU linear-light Lanczos scaling with sharpening,
  brightness, contrast and gamma.
- **Viewing options**: backdrop colour, gap between pages, and optional
  gutter shadow, page-turn animation and page number.
- **PDF**: scanned pages (one picture per page, as in most manga PDFs) are
  shown exactly as stored in the file, with no re-rendering; other pages
  (JPEG 2000, fax/JBIG2, text, vector art, encrypted files) are drawn by
  [pdfium](https://pdfium.googlesource.com/pdfium/), which ships next to the
  exe and loads only when needed. PDFs with real text count as text books in
  the library.
- **Text novels (.txt)**: encoding detection (UTF-8, UTF-16, CP949,
  Shift-JIS; it copes with a few broken characters, and you can pick the
  encoding by hand), two-page book layout, four themes, a font menu (bundled
  RIDIBatang, installed reading fonts such as Batang, Malgun Gothic, Nanum or
  Noto, or any font file), size, line spacing, margins, chapters and table of contents.
- **Library home**: cover bookshelf, continue reading, series grouped by
  folder and file name, shelves (reading, unread, finished, hidden, read
  next, bookmarks, recently added, new volumes, needs tidying), a folder
  tree (library folders in your own order; Rescan any one folder), Images / Text filter, rating filter (★4 and up …), sorting by rating,
  and search, with line icons in the sidebar. Books without a cover picture
  get a cloth-bound cover with the title in gilt serif type. Follows
  Windows light / dark, or pick Night (graphite) or Day (paper and wood).
- **Organise**: select several books (Ctrl / Shift+click, Ctrl+A), hide
  (files are never deleted), mark read or unread, merge or split series, rate
  books and series, drag to order Read next and the volumes of a series,
  drop a folder or book on the window to add it.
- **External drives**: unplug the drive and its books stay on the shelf,
  greyed out ("Not connected"), with every record kept; they come back by
  themselves when it is plugged in, even under another drive letter. Books
  moved or renamed in Explorer keep their progress and ratings. Books
  deleted outside the app wait under Needs tidying → Not found until you
  forget them (with undo). "Change location…" points a moved library
  folder to its new place.
- **Bookmarks**: B while reading; the Bookmarks shelf opens the book at that
  page.
- **Book information** (off until you turn it on): genres, tags, authors,
  status, original title and synopsis for each series from AniList, MangaUpdates,
  Open Library and (for novels and general books) Wikipedia + Wikidata, with no
  account or key. Filter by genre and tag; unsure
  matches wait on a "Needs a look" shelf. Optional AI help through your own
  Claude Code or Codex CLI (each shown with its install status and a
  connection test in Settings; point to it by hand if it lives somewhere unusual) picks among database results, never invents
  them. Only series names are sent. Japanese series open right-to-left
  automatically.
- **Archives**: ZIP/CBZ, RAR/CBR (RAR 4 and 5) and 7z/CB7 are read in place,
  never unpacked to disk; the first page of a solid archive shows without
  waiting for the rest. Japanese and Korean file names in old ZIPs and RARs
  (Shift-JIS, CP949) come out right. An archive holding one folder per volume
  becomes a series of volumes.
- **Picture EPUBs** (fixed-layout manga and comics) open in their page order and
  reading direction. Text EPUBs and DRM-protected ones are not supported.
- **Pages** in JPEG, PNG, WebP, AVIF, JPEG XL, GIF or BMP.
- **Calm screen**: reading bars stay hidden until you move the mouse to the
  top or bottom edge (Tab pins them). Right-click a page for the view menu.

Planned: automatic pairing suggestions, reading history.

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
| B | Add / remove a bookmark on this page |
| F, F11, Alt+Enter | Full screen |
| Tab | Pin / auto-hide the reading bars |
| Esc | Close menu or window, leave full screen, otherwise back to the library |
| Ctrl+, | Settings |
| ? | Shortcut list |
| T | (Novel) Table of contents |
| Ctrl+click, Shift+click, Ctrl+A | (Library) Select books |
| Delete / Q / Esc | (Library) Hide / Read next / clear the selection |
| Click left third / rest of the page | (Novel) Previous / next page |

## Languages

English (default), Korean, Japanese, Simplified Chinese, Traditional
Chinese, Spanish, Brazilian Portuguese, French, German, Russian. Follows
your Windows language; change it in Settings → General. Translations live
in `locales/*.txt`.

## Where your data lives

- If `portable.txt` sits next to the exe: `<exe folder>\data`
- Otherwise: `%APPDATA%\MangaReadersRoom`

Delete that one folder and no trace is left. Cover pictures (one small JPEG
per book, in `thumbs`) of books that left the library are deleted on their
own a little after start-up.

## Build

```sh
cargo run --release -- <folder|file.zip|file.pdf|image>
cargo test --lib
cargo run --release --example pdf_probe -- book.pdf   # how each PDF page is shown
```

PDF pages that are not plain embedded pictures need the pdfium library next
to the exe (`pdfium.dll`, or `libpdfium.so` on Linux). CI fetches a pinned
build from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)
with `packaging/fetch-pdfium.ps1`; its licences ship as
`pdfium-licenses.txt`.

GitHub Actions builds the Windows exe, installer, portable zip and MSIX.
Publishing a GitHub Release attaches the installer and portable zip to it.
Microsoft Store packaging is described in [docs/STORE.md](docs/STORE.md).

## For maintainers: release text

- [CHANGELOG.md](CHANGELOG.md): one section per version, written in
  English. That section is pasted as the GitHub Release body.
- [docs/DESCRIPTION.md](docs/DESCRIPTION.md): tagline, short and long
  description and feature bullets for README, releases and the Store.
  Update both with every release.

## Support

Manga Readers Room is free, with no ads, and supporting it unlocks nothing.
If you would like to help keep it going, you can
[sponsor its development on GitHub](https://github.com/sponsors/Kelick79).

## Licence

Manga Readers Room is free software: © 2026 Kelick - Directed by Human,
licensed under the [GNU General Public License v3.0 or later](LICENSE). You may
use, study, share and change it under that licence's terms. The source for every
release is the matching tag in this repository.

Under section 7(e) of the licence, the name "Manga Readers Room" and its icon
are not licensed for use as the name or icon of another product: a modified
version should go by a different name.

Versions up to 0.4.3 were published under a proprietary source-available
licence; from the commit that adds this text on, the code is GPL-3.0-or-later.
Third-party components keep their own licences: see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Credits

- Novels are set in **RIDIBatang** (리디바탕) by RIDI Corporation,
  <https://ridicorp.com/ridibatang/>, under the SIL Open Font License 1.1.
- PDF pages that are not plain scans are rendered by **pdfium**.
- Book information comes from [AniList](https://anilist.co),
  [MangaUpdates](https://www.mangaupdates.com),
  [Open Library](https://openlibrary.org),
  [Wikidata](https://www.wikidata.org) (CC0) and
  [Wikipedia](https://www.wikipedia.org) (synopses, CC BY-SA 4.0, credited in the app).

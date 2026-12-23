# Changelog

All notable changes to Manga Readers Room, newest first.
By **Kelick - Directed by Human**.

Each release section below is also the text of its GitHub Release page.
Versions follow `MAJOR.MINOR.PATCH`; while the app is `0.x`, a minor
version adds features and a patch version polishes them.

## [Unreleased]

Planned next: automatic two-page pairing, margin crop, levels, reading
history. See [docs/ROADMAP.md](docs/ROADMAP.md).

## [0.5.2] - 2026-12-23

Codex found again, and tidier Settings.

### Fixed
- **Codex CLI 0.180 and later is found again.** Codex's Windows installer
  now makes its `bin` folder a link into `.codex\packages\standalone`,
  which Explorer and this app could not follow. The app now goes to the
  release Codex is using directly (the newest one by version number if that
  cannot be read), and also checks the copy the Codex desktop app keeps,
  npm's own `codex.exe`, and, as a last resort, asks PowerShell where
  `codex` is.
- A program file you chose with **Choose file…** that has since gone (for
  example after a Codex update) no longer leaves the tool "not installed":
  the app goes back to finding it automatically.
- When a tool is not found, its card lists the places that were there but
  could not be used, so the cause is visible.
- **Settings text no longer runs under the buttons.** A description or folder
  path long enough to wrap onto a second line used to cover the link or switch
  on its right (most visibly *Support development* in Settings → General). Text
  now wraps before it gets there, on every settings page and in every language.
- **Long section names stay in the left column of Settings.** In Russian,
  Spanish, Portuguese and French some ran into the page beside them; they now
  wrap onto a second line.

## [0.5.1] - 2026-12-19

Library folders in your order, rescan one folder, tidier cover cache, and
Korean and Japanese novels that no longer turn into garbled Latin letters.

### Added
- **Put your library folders in the order you want.** Right-click a library
  folder in the sidebar and choose *Move up* or *Move down*, or use the arrows
  next to each folder in Settings → General. The sidebar follows that order.
- **Rescan works on any folder now**, not only on a whole library folder.
  Right-click a folder anywhere in the folder tree and choose *Rescan*: only
  that folder is searched, so new books in one series show up at once even
  when the rest of the drive is large. (The rescan button in the top bar
  still looks through the whole library.)
- **Pick a novel's text encoding by hand** when the guess is still wrong:
  *Layout* → *Text encoding* in the novel's top bar (Automatic, UTF-8,
  Korean, Japanese, Chinese, UTF-16, Western European). The choice is
  remembered for that book; *Automatic* goes back to detection.

### Fixed
- **Korean (and Japanese) text novels sometimes showed as garbled Latin
  letters** such as "ÀÌ¿µµµ". Two causes, both fixed:
  - one broken character anywhere in the file (common in old BBS-era text
    files: a character split by a line wrap, or a file cut short) made the
    encoding detector give up on CP949 and read the file as Western European;
  - since 0.4.6, a long novel was judged from its first 128 KB, and when that
    cut fell in the middle of a Korean character, the same thing happened.
  The detector now looks again when it lands on a Western encoding and keeps
  CP949 / Shift-JIS when they read all but a handful of characters, and the
  sample always ends at a line break. Opening is as fast as before (a 4 MB
  Korean novel with broken characters: about 40 ms).
- **Covers of books that left the library are now deleted.** Each book gets
  a small cover picture in the app's data folder; when a library folder was
  taken out, its covers stayed behind for good. Now, a little after start-up,
  the app deletes the covers that no book in the library uses, in the
  background. Hidden books and books on an unplugged drive keep their covers.
  Your book files are never touched: only the app's own cover files in its
  `thumbs` folder are.
- **"Show in Explorer" on a folder whose name has a space** opened the
  Documents folder instead. Explorer now opens the right place: a folder in
  the sidebar's folder tree opens itself, and a book opens its folder with the
  book selected.

## [0.5.0] - 2026-12-08

RAR, 7z, picture EPUB and new picture formats.

### Added
- **RAR / CBR and 7z / CB7 archives**, RAR 4 and RAR 5 included. They read
  like ZIP / CBZ: page order, covers, the library scan, volume folders inside
  one archive, reading position. Nothing is unpacked to disk. In a *solid*
  archive (7-Zip's default) the first page shows as soon as it is decoded,
  without waiting for the rest of the book (in a test with a 150-page, 75 MB
  solid 7z, the first page was ready in 3 ms, the whole book in 0.1 s).
- **Picture EPUBs** (fixed-layout manga and comics) open in the book's own page
  order, right-to-left when the book says so. DRM-protected EPUBs and text
  EPUBs say why they cannot open instead of failing silently.
- **AVIF and JPEG XL pages**, in folders and inside archives. (WebP, lossy and
  lossless, already worked.)
- Windows "Open with" now lists the app for .cbr, .rar, .cb7, .7z, .epub,
  .avif and .jxl files (never as the default unless you choose it).

### Fixed
- **Japanese and Korean file names in old ZIPs** (made by Windows tools that
  store names as Shift-JIS or CP949) were garbled. The code page is now
  worked out from all of the archive's names together, so page order and
  volume folder names come out right. The same goes for RAR 4 archives.
- An archive is recognised by its contents, not its extension: a ZIP named
  .cbr (common) opens.

### Notes
- Archives split into parts (.part1.rar …) and password-protected archives
  do not open yet.
- RAR support uses the pure-Rust `rars` library (Apache-2.0), not RARLAB's
  unRAR, whose licence does not allow GPL software to include it.

## [0.4.6] - 2026-12-08

Faster where you feel it: turning pages, opening books, PDFs and novels.

Measured before and after on the same machine with test books (the tool is
in the repository: `examples/perf_bench.rs`). The pictures on screen are the
same, down to the last pixel.

### Changed
- **Pages are ready about three times sooner.** Black-and-white pages, which
  is most manga, are now prepared on one channel instead of four, and JPEG
  goes straight to its decoder. A 1600x2400 grey JPEG page: 88 ms before,
  27 ms now. Grey PNG: 76 to 15 ms. A 2866x4096 page: 223 to 107 ms. Colour
  JPEG and WebP pages take about as long as before.
- **Holding the key down to leaf through a book no longer stutters.** The
  copy of each page to the graphics card (tens of megabytes) moved off the
  window's own thread. Leafing through 40 spreads at 30 a second: frames
  longer than 12 ms went from 20 to none, and 36 of the 40 spreads were on
  screen in time instead of 15.
- **A slow, sleeping or unplugged drive no longer freezes the window.**
  Books are read from disk in the background. A drive that answers at once
  opens the book in the same instant as before; one that takes its time
  shows "Opening …" while everything else keeps working. Esc cancels.
- **PDF pages are quicker.** Scanned pages take the new path (72 to 27 ms a
  page). Pages drawn by pdfium (text, vector art) reach the screen without
  five copies in between: 59 to about 35 ms.
- **Novels open faster.** The encoding of a `.txt` is now recognised from a
  sample instead of the whole file. A 5 MB Korean (CP949) novel: 558 ms
  before, 97 ms now. The whole file is still read when the sample leaves any
  doubt.
- **Covers appear sooner on a first scan.** Each cover is made in about 19 ms
  instead of 25, and two to four are made at a time depending on your
  processor. Grey covers are stored grey, a little smaller.
- **Book information arrives sooner.** The databases are asked side by side
  instead of one after another, each still at its own polite pace, and an AI
  tool's answer is used the moment the tool finishes.
- The library is on screen a little sooner at start (book names are re-read
  on all cores).

### Checked, no change needed
- With nothing happening, the app uses no processor time, in the library and
  while reading.
- Saving a library of 2,500 books takes about 1 ms and is written in the
  background; scrolling that library drops no frames.

### For developers
- `cargo run --release --example perf_bench -- decode|store|covers|text …`
  times the hot paths without a window.
- `RUST_LOG=perf=debug` logs start-up stages, page uploads, frames over
  12 ms and how long a turned page took to appear.

## [0.4.5] - 2026-12-08

Ordinary novels found; AI tools found, and quicker.

### Added
- **Book information for ordinary novels and general books.** Series are
  now also looked up on Wikipedia and Wikidata (keyless): titles in your
  language and the original, authors, genres, first publication year and
  country. The synopsis is the lead of the Wikipedia article in your
  language (else English), credited as Wikipedia, CC BY-SA 4.0. A Korean
  name with different spacing still matches.
- When a name is not found, your AI tool (if on) may only suggest the work's
  original or English title to search again; every fact still comes from the
  databases.
- **Choose file…** on each AI tool card: point to the program file yourself
  when it is installed somewhere unusual; **Automatic** goes back to looking
  for it.
- The connection test counts the seconds while it waits (it gives up after
  60 s), and for Claude Code splits the result into CLI start-up and model
  answer time.

### Fixed
- **"Searching…" no longer waits behind the whole library.** A search or
  "Find again" from the info window now runs at once on its own, and the
  spinner shows only that series. After a minute it says quietly that
  nothing was found yet; when no database can be reached, it says so.
- **Codex CLI installed with its official Windows installer is found.** The
  app now also looks in `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`, reads
  the current user and system PATH from Windows (so a tool installed while
  the app was open shows up after **Check again**), and finds Microsoft Store
  command aliases, Volta, pnpm, Bun, Scoop, WinGet and nvm installs.
- **AI calls are much quicker.** Claude Code is asked without loading your
  own settings, hooks, plugins, project files or its long coding prompt, and
  Codex without its config, rules, saved sessions or long reasoning. Your
  sign-in is still your own. claude.ai connectors (Notion and the like),
  memory files and update checks are skipped too. Older CLIs that do not
  know these options are asked the old way automatically.
- A stopped or timed-out AI call also stops what the CLI started.

## [0.4.4] - 2026-12-08

Free software now.

### Changed
- **Manga Readers Room is now free software under the GNU GPL v3.0 or later.**
  Earlier versions were source-available with all rights reserved. The name
  and icon stay reserved for this app (GPL section 7(e)).

### Added
- Settings › General › About: version, a link to the website, and a link to
  support development. Supporting is optional and unlocks nothing.

### Fixed
- **Release builds attach their installers again.** Publishing a release on
  GitHub no longer cancels its own build. 0.4.3 shipped without downloads;
  its features are in this release.

## [0.4.3] - 2026-12-08

What the story is about.

### Added
- **Synopsis in the series info window.** Book information now keeps the
  short synopsis from AniList (or MangaUpdates when AniList has none), with
  its source. Series found by an earlier version get theirs the first time
  their info window is opened.
- **Translate with your AI.** Synopses are usually in English. When AI
  assist is on, **✨ Translate** asks your own Claude Code or Codex to put it
  in the app's language; the translation is kept, and **Show original**
  switches back. Only the public synopsis is sent, and it counts as one AI
  call of the daily limit.

## [0.4.2] - 2026-12-08

Claude and Codex, side by side.

### Added
- **Both AI tools in Settings.** The AI book info tab now shows Claude Code
  and Codex CLI each on its own: installed or not, with the version it
  reports, its model, and its own **Test AI connection** button. A tool
  that is missing gets a link to its official install page, whether the
  other one is installed or not. **Check again** looks for both after an
  install.
- **Plain answers when a test fails.** Instead of a raw error, the test
  says what to do: sign in to the CLI, clear a model your account cannot
  use, wait for a usage limit, check the connection, or reinstall. The
  CLI's own message is shown after it.

### Changed
- **"Automatic" skips a tool whose test failed** and uses the other one,
  when both are installed.

## [0.4.1] - 2026-12-07

Libraries on external drives are safe.

### Fixed
- **An unplugged drive no longer empties the library.** Starting the app
  without the external drive used to drop every book on it from the
  library, losing ratings and hidden books, and plugging it back in showed
  them all as "recently added". Now a library folder that cannot be read is
  left alone: its books are greyed out with "Not connected", keep every
  record, and come back as they were.

### Added
- **The drive coming back is noticed** within a few seconds, and the
  library rescans by itself. Only the missing folders are checked, so a
  sleeping drive is never woken.
- **Another drive letter is followed** (Windows): the drive is recognised
  by its volume serial number and every record follows the folder. A folder
  that moved can also be pointed to by hand with **Change location…**.
- **Moved or renamed books keep their records.** A book that disappears
  from one place and turns up in another, looking the same on disk, keeps
  its progress, rating, bookmarks and series information.
- **Books deleted outside the app** leave the shelves but keep their
  records under **Needs tidying → Not found**, where they can be forgotten
  one by one or all at once (with undo). Nothing is forgotten on its own.
- **A library folder can be removed with all its records** (a drive that
  is gone for good): right-click the folder or use Settings → General. A
  second click confirms, and the notice offers undo.

### Changed
- **The licence and third-party notices now ship with the app.** The
  installer and the portable zip include `LICENSE.txt` (source-available,
  all rights reserved) and `THIRD_PARTY_NOTICES.md`, which credits every
  open-source component the app is built on.
- **A security policy** (`SECURITY.md`) explains how to report a
  vulnerability privately.

## [0.4.0] - 2026-12-07

Your series learn what they are.

### Added
- **Book information.** Turn it on once (a card in the library offers it,
  off by default) and each series gets its genres, tags, authors, status,
  original title and country from **AniList**, **MangaUpdates** and
  **Open Library**. No account or API key is needed. Only the series name
  is sent, never your files, paths or pages.
- **Genre and tag filters.** The sidebar lists the tags found in your
  library with counts; they combine with every shelf and with search, which
  now also matches original titles and authors. Tags can be edited by hand.
- **"Needs a look" shelf.** A series the app is not sure about is never
  guessed: it waits here, and one click picks the right candidate, searches
  under another name, or marks it "not in any database".
- **Optional AI help through a CLI you already have.** If the Claude Code
  or Codex CLI is installed, the app can ask it to choose between unsure
  candidates or suggest a better search name. The AI only picks among
  results the databases returned; it never writes facts itself. It uses the
  cheapest model by default (Claude "haiku", Codex "gpt-6-luna"), with a
  daily call limit, and both are changeable. A new **AI book info** tab sits
  near the top of Settings, with a connection test; the ✨ button on a
  series opens it. If neither tool is installed, the tab links to their
  official install pages and a "Check again" button finds them afterwards.
- **Reading direction from the country of origin.** A Japanese series opens
  right-to-left and a Korean, Chinese or Western one left-to-right, unless
  you already chose a direction for it. Can be turned off.

### How it behaves
- Lookups run in the background after a scan settles and pause while you
  read. The app never waits for them.
- When the network or the AI fails, the library footer says so quietly and
  the app tries again later. There are no error pop-ups.
- Results are kept in `data/metadata.json`, so they work offline and are
  not fetched twice. "Find info again" on a series, or "Clear" in Settings,
  starts over. Your own edits are never overwritten.

## [0.3.6] - 2026-12-07

Novels: readable text with every font, a real font menu, calmer spacing.

### Fixed
- **Text no longer turns invisible on light paper.** Some Windows fonts,
  Batang among them, carry small pixel bitmaps for body sizes, and the text
  engine drew those letters in white whatever the paper. The app now always
  draws the letter outlines, in the paper's own ink colour, on all four papers
  in both day and night app themes.
- **Justified lines no longer get stray wide gaps.** The justified layout
  could wrap a line one word earlier than planned, so a line received another
  line's spacing. Line breaks are now checked to match. Word spaces also grow
  by at most 0.35 em; a hair of letter spacing takes the rest, as Korean
  typesetting does, and a line that still has room stays slightly ragged.

### Added
- **Font menu** in the reading bar and in Settings > Novel: the bundled
  RIDIBatang serif, the system sans, the reading fonts installed on this PC
  (Batang, Malgun Gothic, Nanum Myeongjo, Noto Serif/Sans KR and JP, Yu Mincho,
  MaruBuri, Pretendard and more, each shown by its own name), and
  "Other font file…".

## [0.3.5] - 2026-12-07

Webtoons scroll, the library gets icons, and books without a cover look like books.

### Added
- **Browse by rating.** A rating filter next to the sort menu shows only
  books and series rated ★5, ★4 and up, and so on, on any shelf. A series
  counts by its own rating, or by the average of its rated volumes until it
  has one. Combine it with "Rating" sort to see your favourites first.
- **Webtoons scroll.** A book whose pages are mostly very tall strips (more
  than 2.5 times taller than wide) opens in the new **Scroll** view: one
  continuous column, no page gaps, no spreads. Arrow keys, Space and the
  wheel move down the strip; the end of the last strip leads to the next
  volume as usual. Single, Two pages and Scroll sit side by side in the view
  switch, and your choice is remembered for the series like any other.

### Changed
- **Icons in the library sidebar.** Every shelf and list has its own line
  icon, folders show open and closed folder icons, and the folder tree and
  section headers use clean chevrons. The chosen row's icon takes the accent
  colour; everything else stays quiet. Search, rescan and settings in the top
  bar use the same icon set. The icons are a few Lucide icons (ISC licence)
  drawn as vectors: no icon font is added to the app.
- **Books without a cover picture look like hardbacks.** Text novels and
  books whose cover can't be read get a bookcloth cover: a deep cloth colour
  chosen per series (so volumes match), the title in gilt serif type
  (RIDIBatang), a double gilt rule, the volume number, and NOVEL, PDF or
  COMIC at the foot.

## [0.3.4] - 2026-12-07

Adding PDFs no longer freezes the window.

### Fixed
- **Dropping PDFs on the window no longer makes the app look dead.** Deciding
  whether a dropped folder should join the library used to open and read
  every PDF in it on the window's own thread. It now looks only at file
  names, and nothing on that thread reads a PDF any more.
- **New books show up right away.** The library scan used to read every new
  PDF before showing any book. Books now appear as soon as they are found,
  and telling picture PDFs from text PDFs happens afterwards in the
  background, once per file.

### Added
- A progress line at the bottom of the library sidebar while background work
  runs: "Scanning…", "Reading PDFs 12/80" and "Making covers · 5 left".

### Changed
- PDF covers that pdfium has to draw are drawn at cover size instead of
  reading size, and all covers are reduced faster: about a third less time
  per cover.

## [0.3.3] - 2026-12-07

### Fixed
- **"Open with Manga Readers Room" on a series folder** (a folder of volume
  ZIPs, sub-folders, TXT or PDF files) no longer says "No images found". A
  folder with pictures directly in it still opens as a book; any other folder
  joins the library, with Undo, and the library shows it. A folder that holds
  a single series opens that series. Downloads, Desktop, Documents and drive
  roots are not added without asking.

## [0.3.2] - 2026-12-07

The novel font is really in the box.

### Fixed
- **RIDIBatang ships with the download again.** RIDI's site refuses GitHub's
  build servers, so 0.3.1 fell back to the system serif for novels. The build
  now also fetches the identical file (same SHA-256 checksum) from a public
  mirror, so the installer and portable zip include it.

### Added
- **A feature tour page** with screenshots (`docs/index.html`), for anyone
  who has never seen the app.

## [0.3.1] - 2026-12-07

Books are only ever hidden.

### Removed
- **"Move to Recycle Bin" is gone.** The app never deletes or moves your
  files: removing a book from the library hides it (Delete, with Undo), and
  the Hidden shelf brings it back.

## [0.3.0] - 2026-12-07

Library cleanup: organise thousands of books, hide what you don't want,
keep a read-next list, rate, and bookmark.

### Added
- **New sidebar.** All books, Reading, Unread, Finished and Hidden, then a
  foldable "My lists" (Read next, Bookmarks, Recently added, New volumes) and
  your library folders as a tree. The sidebar scrolls on its own, folded
  sections are remembered, and long names end in "…" with the full name on
  hover.
- **Select several books.** Ctrl+click, Shift+click and Ctrl+A, with a bar of
  actions for the selection. Esc clears it.
- **Right-click menu on every book or series**: open, Read next, rating, mark
  as read or unread, remove from Continue reading, add to or take out of a
  series, show in Explorer, and hide.
- **Hide books.** Hidden books leave every shelf and do not come back on the
  next scan; the Hidden shelf lists them so you can show them again. Delete
  hides the selection, and the notice at the bottom has Undo.
- **Read next.** Mark books with the ribbon on the cover, Q, or the menu.
  Drag to change the order (several at once too). The front of the list
  appears after the books you are reading, and a book leaves the list when
  you open it.
- **Ratings**, 1 to 5 stars, for books and series. A series shows the average
  of its rated volumes in grey until you give it its own rating. Sort by
  rating.
- **Bookmarks.** Press B or the bookmark button while reading; the Bookmarks
  shelf lists them and opens the book at that page (text books show the
  position and the first words).
- **Fix the volume order** by dragging covers inside a series. "Next volume"
  follows your order.
- **Needs tidying** shelf (shown only when there is something): books left
  out of a series, the same volume twice, and missing volumes.
- **Drop to add.** Drop a folder on the window to add it as a library folder;
  drop a book to open it and add its folder. Downloads, Desktop, Documents,
  drive roots and folders that hold mostly other files are not added without
  asking.
- **Exclude a folder** inside a library folder (right-click it in the tree).
- **Archives of volumes.** A ZIP with one folder per volume inside (01, 02 …
  15完) becomes a series of volumes, each with its own progress, rating and
  two-page pairing, instead of one 3,000-page book. Only the list of names is
  read; nothing is unpacked.

### Changed
- **Series are recognised from folders as well as file names.** Books named
  only "003권" take their folder's name, sub-folders such as "1~6권+일러스트"
  join their series, and side stories in a series folder join it. On a real
  library of about 2,500 books, books grouped with their series went from 66%
  to 89%.
- **Images / Text** filter chips replace "Comics / Novels", which only ever
  meant the file format.
- **Faster with thousands of books.** The shelf is worked out only when the
  library changes, not on every frame; rescans merge in one pass off the
  screen thread; covers kept in video memory are capped at about 600.

### Fixed
- Rescanning no longer brings back books that were removed from the shelf.

## [0.2.7] - 2026-12-07

A more book-like novel page, and firmer lines in shrunk manga pages.

### Changed
- **Justified text is set like a printed book.** The extra room in a line now
  goes into the spaces between words instead of between every letter, so
  words no longer look letter-spaced. Japanese lines without spaces spread
  it evenly between characters.
- **Paper presets refined.** Sepia is lighter and less yellow with a deep
  brown ink (contrast 9.2:1, was 7.2:1); Dark matches the graphite theme with
  warm grey text; Black uses a softer warm grey that doesn't glare.
- **RIDIBatang is now the novel serif**, included with the app (about
  1.4 MB). It was drawn by RIDI for long reading on screens and e-ink, and
  replaces Windows' old Batang. Licensed under the SIL Open Font License
  1.1; the licence is installed next to the font. Sans uses Pretendard,
  Noto Sans KR or Nanum Barun Gothic when installed, before Malgun Gothic.
- **Manga line weight.** When a page is shrunk a lot (about 1.6x or more),
  thin ink lines are deepened slightly so they don't fade to grey. White stays
  white, black stays black, and colour areas are left alone. No setting.

## [0.2.6] - 2026-12-07

PDF books.

### Added
- **PDF manga and comics.** PDFs now appear on your shelf with their cover
  and open like any other book: right-to-left two-page spreads with the
  cover alone, settings that follow the series, the reading position saved
  on every page, and the next volume from the last page.
- **Scans open at full quality, fast.** When a PDF page is simply one
  scanned picture (most manga PDFs), that picture is shown exactly as it
  is stored in the file: nothing is re-rendered or recompressed, and a page
  is ready in a few hundredths of a second.
- **Everything else is rendered by pdfium**, the PDF engine used in Chrome:
  JPEG 2000 and black-and-white fax/JBIG2 scans, rotated pages, encrypted
  files and PDFs with real text. pdfium is installed next to the app and
  is only loaded the first time such a page is opened.
- A PDF that declares right-to-left reading opens right-to-left even if
  your default is left-to-right, until you choose a layout for its series.
- A PDF with real text (not a scan with a hidden OCR layer) is counted as a
  text book in the library's Comics / Novels filters, with its first page as
  the cover.
- `.pdf` is offered in Windows' "Open with" list (never made the default).

### Changed
- The download is about 4 MB larger because it now includes pdfium.

## [0.2.5] - 2026-12-07

### Added
- **Restore defaults** at the bottom of the Viewing, Controls and Novels
  settings tabs. It asks once before resetting. Viewing goes back to the
  recommended image setup (high quality on: Lanczos scaling in linear light
  with light sharpening at 0.15), Fit page, theme background, two-page
  right-to-left spreads with the cover alone. Series and per-book settings,
  your library and reading positions are not touched; a font file you picked
  for novels is kept.

## [0.2.4] - 2026-12-07

### Changed
- The app's name is now written **Manga Readers Room**, with spaces: window
  title, Start menu and desktop shortcuts, installer, Apps & features, file
  properties and the Store listing. Your library, settings and install
  folder keep their old location, so nothing needs to move.
- The library sidebar no longer repeats the logo and name that the window
  title already shows; the shelf filters move up instead.

## [0.2.3] - 2026-12-07

Fixes for text novels, and a one-page / two-page switch.

### Added
- **Single / Two pages** switch in the novel reading bar, next to the font
  choice. It is remembered like the other text settings. Two pages still
  needs a wide window.

### Fixed
- Switching the paper colour (for example from Dark to Paper) or the font
  could leave the page blank or show garbled glyphs until something else
  changed. Text now redraws correctly after every paper, font or size change.
- A table of contents at the top of a TXT file ("차례" followed by a list of
  chapter names) is no longer read as real chapters, so the opening pages
  no longer show one empty chapter title per page.
- A part heading directly above a chapter heading stays on the same page.

## [0.2.2] - 2026-12-07

A quieter night look. No new features, no changes to your data.

### Changed
- **Night theme** is now a soft graphite instead of deep indigo. Panels,
  lines and captions lost their purple tint; the cream text stays warm.
- The page backdrop at night is near-neutral, so black-and-white scans
  no longer pick up a blue-violet cast around the page.
- The red accent is a step quieter in both themes, so switches and the
  selected item read as a mark rather than an alarm.

## [0.2.1] - 2026-12-05

A tidier, calmer screen. No new reading features, no changes to your data.

### Changed
- **Reading bars** now float as rounded panels with three clear zones:
  back + title on the left, page layout in the middle, menus on the right.
  They stay hidden until you move the mouse to the top or bottom edge
  (Tab pins them), so the page is never covered while you read.
- Bars and menus pick light or dark from what is behind the page:
  light over paper, dark over a dark backdrop.
- **Settings window** has a fixed size, a list of sections on the left,
  labels on the left and controls on the right. Rarely used options sit
  under "More".
- **View menu** shows which level a change applies to (all books, this
  series, or this book only), with fit modes as one four-way control and
  on/off switches.
- Red is now used only for things that are switched on. Dim text in the
  Day theme is easier to read (contrast 4.7:1, up from 3.2:1).
- **Novel bar**: colour swatches, Serif / Sans, A− / A+.
- Open file / Open folder moved from the reading bar to the right-click
  menu. Ctrl+O still works. The language picker moved to
  Settings → General.

## [0.2.0] - 2026-12-05

Your viewing taste, remembered, and reading positions that are never lost.

### Added
- **Settings that follow the series.** Change two-page view, reading
  direction, cover alone or fit on volume 1 and volume 2 opens the same way.
  Settings inherit from your defaults, then the series, then the book.
  "This book only" and "Reset this book" handle the exceptions.
- **New books open as Japanese manga by default**: two-page spread,
  right-to-left, cover shown alone. Change the default in Settings.
- **Four fit modes** (page, width, height, original size), zoom with
  drag-to-pan, and Space / Shift+Space that scroll a tall page before
  turning it.
- **Next volume**: on the last page you get one notice; press "next" again
  and the next volume opens. `[` and `]` jump between volumes.
- **Backdrop colour**, gap between the two pages, and optional gutter
  shadow, page-turn animation and page number.
- **Settings window** (Ctrl+,): viewing defaults, controls (click zones,
  mouse wheel, next volume), saving and history, novel, general.
- Right-click on a page for the view menu, `?` for the shortcut list,
  mouse back / forward buttons turn pages, the cursor hides in full screen.

### Fixed
- Reading position is saved about a second after every page turn, written
  in the background, and written once more on exit. Closing the app or a
  crash no longer loses your place.

## [0.1.0] - 2026-12-05

First preview.

### Added
- Opens image folders, ZIP / CBZ archives and single images (JPEG, PNG,
  WebP, GIF, BMP) by drag and drop, Ctrl+O or the command line.
- Japanese manga reading: right-to-left, two-page spreads, cover alone,
  wide pages shown alone automatically, manual pair fixing.
- GPU high-quality scaling (linear-light Lanczos with sharpening),
  brightness, contrast and gamma.
- **Text novels (.txt)**: automatic encoding detection (UTF-8, UTF-16,
  CP949, Shift-JIS), two-page book layout, four themes, serif / sans or
  your own font file, chapter detection with a table of contents.
- **Library home**: covers on a bookshelf, continue reading, series
  grouped with volume counts, filters and search. Follows Windows
  light / dark, or pick Night (indigo) or Day (paper and wood).
- Interface in 10 languages, following your Windows language.
- **Clean install**: per-user installer without admin rights, nothing
  extra to install (no VC++ runtime, WebView2 or .NET). Registers under
  "Open with" only and never takes over your default apps. Uninstall
  removes everything and asks before deleting your library data.
  A portable zip is also available.

[Unreleased]: https://github.com/Kelick79/MangaReadersRoom/compare/v0.2.7...HEAD
[0.2.7]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.2.7
[0.2.6]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.2.6
[0.2.5]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.2.5
[0.2.4]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.2.4
[0.2.3]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.2.3
[0.2.2]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.2.2
[0.2.1]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.2.1
[0.2.0]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.2.0
[0.1.0]: https://github.com/Kelick79/MangaReadersRoom/releases/tag/v0.1.0

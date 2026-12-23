# App description

The one source for how Manga Readers Room describes itself: README, GitHub
Release pages and, later, the Microsoft Store listing. Update it whenever a
release adds or changes something a reader would notice.

- **Name:** Manga Readers Room (written with spaces; `MangaReadersRoom` stays only as the
  internal id: exe, data folder, repository, Store identity)
- **Publisher / author:** Kelick - Directed by Human
- **Website:** https://kelick79.github.io/MangaReadersRoom/ (the feature tour, `docs/index.html`, served by GitHub Pages from `main` → `/docs`)
- **Category (Store):** Books & reference
- **Last updated for:** v0.5.2

## Tagline (max 80 characters)

A quiet, fast reading room for manga, comics and novels.

## Short description (max 270 characters)

A light, fast reader for manga, comics, PDFs and text novels. Japanese
right-to-left two-page spreads done right, settings that follow each series,
and a reading position that is saved on every page. Nothing extra to
install, nothing left behind.

## Long description

Manga Readers Room is a reading room, not a file viewer. Open a folder of
images, a ZIP, RAR or 7z archive (CBZ, CBR, CB7), a picture EPUB, a PDF, or a
text novel, and it remembers where you
stopped and how you like to read.

**Made for Japanese manga.** Books open right-to-left as two-page spreads
with the cover alone, the way they were printed. Wide pages are shown on
their own, and if a scan puts the pairs out of step, one key fixes it.

**Your taste follows the series.** Change the layout, direction or fit on
volume 1 and volume 2 opens the same way. Set a book apart when it needs
to be different.

**Never lose your place.** Your position is saved about a second after
every page turn. On the last page, one more press opens the next volume.

**Webtoons scroll.** Books of tall strips open as one continuous column you
scroll down, without page gaps or spreads.

**Sharp at any size.** Pages are scaled on the GPU with a high-quality
filter, with brightness, contrast and gamma when a scan needs help.

**Novels too.** Text files open as a two-page book with automatic encoding
detection (including Korean and Japanese legacy encodings), chapters, a
table of contents and four reading themes, set in RIDIBatang, a serif drawn
for long reading on screens, or any reading font on your PC, with
book-style justification.

**A cozy library that stays tidy.** Your books sit on a shelf with their
covers, grouped into series by folder and file name, with a "continue
reading" row. Keep a read-next list, rate books and series, bookmark pages,
and hide what you don't want to see. Books without a cover picture get a
cloth-bound cover with the title in gilt serif type. Smooth with thousands of books. Follows
Windows light and dark mode.

**Happy on an external drive.** Unplug the drive and its books wait on the
shelf, greyed out, with every position, rating and bookmark kept. Plug it
back in, even under another drive letter, and they are back within seconds.
Books you move or rename keep their records too, and nothing is forgotten
unless you say so. A drive that is slow to wake never freezes the window: the
book opens in the background.

**It knows your books.** Turn on book information and each series gets
its genres, tags, authors, status and a short synopsis from AniList,
MangaUpdates, Open Library and, for novels and general books, Wikipedia and
Wikidata, with no account or key; your own AI tool can
translate the synopsis. Filter the shelf by genre or tag. Unsure
matches wait for you instead of being guessed, and if you have the Claude
or Codex command-line tool, it can settle them by choosing among real
results. Only series names leave your PC.

**PDF scans without the blur.** Scanned manga PDFs show the pictures stored
in the file exactly as they are, with no re-rendering, so pages are sharp
and appear instantly. Other PDFs are drawn by pdfium, the engine in Chrome.

**Light and clean.** A download of about 11 MB. No extra runtimes to install. It never
takes over your default apps, and all its data lives in one folder.

**Free and open.** No ads, no account, nothing locked. The source is on
GitHub under the GNU GPL v3. If you would like to support development, there
is a link in Settings; it unlocks nothing.

Interface languages: English, Korean, Japanese, Simplified Chinese,
Traditional Chinese, Spanish, Brazilian Portuguese, French, German, Russian.

## Feature bullets (Store "product features", max 20)

- Japanese manga mode: right-to-left, two-page spreads, cover alone
- Automatic single page for wide spreads, one-key pair fixing
- Settings remembered per series, with per-book exceptions
- Position saved on every page turn; next volume opens from the last page
- Fit to page, width, height or original size, with zoom and pan
- Webtoons open as one continuous vertical scroll
- GPU high-quality scaling, brightness, contrast and gamma
- Image folders, ZIP/CBZ, RAR/CBR (RAR 5 too), 7z/CB7, picture EPUB and PDF
- JPEG, PNG, WebP, AVIF, JPEG XL, GIF and BMP pages
- Japanese and Korean file names in old ZIPs shown correctly
- Scanned PDF pages shown at their original quality, without re-rendering
- Text novels with encoding detection (or pick it by hand), chapters and table of contents
- Bookshelf library with covers, series and continue reading
- Read-next list, star ratings, bookmarks and hidden books
- Library folders in your own order; rescan just one folder
- Libraries on external drives: unplugged books wait, greyed out, records kept
- Pages prepared ahead in the background; a slow drive never freezes the window
- Series recognised from folders, even for files named only "003"
- Genres, tags, authors and status from AniList, MangaUpdates, Open Library, Wikipedia and Wikidata
- Optional AI help through your own Claude or Codex CLI
- Follows Windows light and dark mode
- 10 interface languages
- No extra runtimes, never steals default apps, clean uninstall
- Free and open source (GPL-3.0), no ads, nothing locked

## Keywords (Store, max 7)

manga, comic reader, cbz, cbr, pdf, epub, right-to-left

## What not to claim yet

Text (reflowing) EPUBs, DRM-protected EPUBs, password-protected archives and
RAR archives split into several parts (.part1.rar …) do not open. A reading
history view is planned, not shipped.
Book information depends on what AniList, MangaUpdates, Open Library,
Wikipedia and Wikidata know: series missing there stay without tags. The AI option needs the user's
own Claude Code or Codex CLI and account; the app ships no AI and no key.
Do not claim the AI "identifies" or "tags" books: it only picks among
database results.
PDF text is shown as rendered pages; it does not reflow like a TXT novel.
Translations other than English and Korean have not been reviewed by
native speakers.

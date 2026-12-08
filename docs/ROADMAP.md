# Roadmap

What is planned for Manga Readers Room, in priority order.

**Speed comes first.** P2 and later items go ahead only if they do not slow
the app down: opening a book, turning a page and scanning the library must
stay as fast as they are. An item that cannot meet that waits, or ships off
by default.

## P1: formats you can't live without (now, 0.5)

- [x] RAR / CBR (RAR 4 and RAR 5) and 7z / CB7 archives, read in place like
      ZIP / CBZ: page order, covers, library scan, reading position.
- [x] Japanese (CP932 / Shift-JIS) and Korean (CP949) file names in ZIPs and
      RARs that do not mark their names as UTF-8.
- [x] WebP, AVIF and JPEG XL pages.
- [x] Picture (fixed-layout) EPUB: page order from the spine, reading direction
      from `page-progression-direction`, a clear message for DRM-protected
      files.

Not covered by P1: RAR archives split into parts (`.part1.rar` …),
password-protected archives, text EPUBs.

## P2: reading quality

- [ ] Automatic two-page spread pairing: detect cover and insert offsets so
      pairs line up without pressing a key.
- [ ] Automatic margin crop (trim white or black scan borders).
- [ ] Levels and gamma adjustment (black/white point, per series).
- [ ] Upscaling for low-resolution scans.
- [ ] Webtoon vertical scroll mode. (A Scroll view for tall strips already
      exists; this item is for whatever it still lacks.)

## P3: library and text

- [ ] Reading history view.
- [ ] Library data backup and restore as one file.
- [ ] Reflowable text EPUB.
- [ ] Japanese vertical text (tategaki) for novels.
- [ ] Reflowing PDF text.

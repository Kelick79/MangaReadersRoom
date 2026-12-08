//! Archives built on the fly, with made-up titles only.

use super::*;
use crate::source::PageSource;
use std::io::Write;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "mrr-archive-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A distinct small "page" per name: a few bytes that identify it.
fn page(name: &str) -> Vec<u8> {
    format!("page:{name}").into_bytes()
}

/// A ZIP with names written as raw bytes and no UTF-8 flag, the way old Windows tools
/// in Japan and Korea wrote them. (The zip crate's writer always writes UTF-8.)
fn raw_zip(path: &Path, files: &[(Vec<u8>, Vec<u8>)]) {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let crc = crc.sum();
        let offset = out.len() as u32;
        let head = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes()); // made by
            }
            h.extend_from_slice(&20u16.to_le_bytes()); // needed
            h.extend_from_slice(&0u16.to_le_bytes()); // flags: no UTF-8 bit
            h.extend_from_slice(&0u16.to_le_bytes()); // stored
            h.extend_from_slice(&0u32.to_le_bytes()); // time/date
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes()); // extra
            if central {
                h.extend_from_slice(&0u16.to_le_bytes()); // comment
                h.extend_from_slice(&0u16.to_le_bytes()); // disk
                h.extend_from_slice(&0u16.to_le_bytes()); // internal attr
                h.extend_from_slice(&0u32.to_le_bytes()); // external attr
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(name);
            h
        };
        out.extend(head(0x04034b50, false));
        out.extend_from_slice(data);
        central.extend(head(0x02014b50, true));
    }
    let cd_off = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    std::fs::write(path, out).unwrap();
}

fn zip_file(path: &Path, files: &[(&str, Vec<u8>)]) {
    let mut w = ::zip::ZipWriter::new(File::create(path).unwrap());
    let o = ::zip::write::SimpleFileOptions::default()
        .compression_method(::zip::CompressionMethod::Deflated);
    for (n, d) in files {
        w.start_file(*n, o).unwrap();
        w.write_all(d).unwrap();
    }
    w.finish().unwrap();
}

fn rar_file(path: &Path, version: rars::ArchiveVersion, solid: bool, files: &[(Vec<u8>, Vec<u8>)]) {
    let mut b = rars::Builder::new(version).solid(solid);
    for (n, d) in files {
        b.add_bytes(n.clone(), d.clone(), None, None).unwrap();
    }
    std::fs::write(path, b.to_bytes().unwrap()).unwrap();
}

fn sevenz_file(path: &Path, solid: bool, files: &[(&str, Vec<u8>)]) {
    let mut w = sevenz_rust2::ArchiveWriter::create(path).unwrap();
    if solid {
        let entries = files
            .iter()
            .map(|(n, _)| sevenz_rust2::ArchiveEntry::new_file(n))
            .collect();
        let readers = files
            .iter()
            .map(|(_, d)| sevenz_rust2::SourceReader::new(std::io::Cursor::new(d.clone())))
            .collect();
        w.push_archive_entries(entries, readers).unwrap();
    } else {
        for (n, d) in files {
            w.push_archive_entry(
                sevenz_rust2::ArchiveEntry::new_file(n),
                Some(std::io::Cursor::new(d.clone())),
            )
            .unwrap();
        }
    }
    w.finish().unwrap();
}

fn all_pages(src: &dyn PageSource) -> Vec<(String, Vec<u8>)> {
    (0..src.len())
        .map(|i| (src.page_name(i).to_string(), src.read(i).unwrap()))
        .collect()
}

const NAMES: &[&str] = &["vol/p10.jpg", "vol/p2.jpg", "vol/p1.jpg", "vol/notes.txt"];

fn expect_sorted(src: &dyn PageSource) {
    let got = all_pages(src);
    let want: Vec<(String, Vec<u8>)> = ["vol/p1.jpg", "vol/p2.jpg", "vol/p10.jpg"]
        .iter()
        .map(|n| (n.to_string(), page(n)))
        .collect();
    assert_eq!(got, want);
    assert_eq!(src.read_head(2, 4).unwrap(), b"page");
}

#[test]
fn rar5_plain_and_solid() {
    let t = TempDir::new("rar5");
    for solid in [false, true] {
        let p = t.0.join(format!("Starfall Road {solid}.cbr"));
        let files: Vec<_> = NAMES
            .iter()
            .map(|n| (n.as_bytes().to_vec(), page(n)))
            .collect();
        rar_file(&p, rars::ArchiveVersion::Rar50, solid, &files);
        assert_eq!(sniff(&p).unwrap(), Some(Format::Rar));
        let src = ArchiveSource::open(&p).unwrap();
        assert_eq!(src.solid.is_some(), solid);
        expect_sorted(&src);
    }
}

#[test]
fn rar4_with_japanese_legacy_names() {
    let t = TempDir::new("rar4");
    let sjis = |s: &str| encoding_rs::SHIFT_JIS.encode(s).0.into_owned();
    let files = vec![
        (sjis("星降る坂道/表紙.jpg"), page("cover")),
        (sjis("星降る坂道/002.jpg"), page("two")),
    ];
    rar_file(
        &t.0.join("a.rar"),
        rars::ArchiveVersion::Rar29,
        true,
        &files,
    );
    let src = ArchiveSource::open(&t.0.join("a.rar")).unwrap();
    let names: Vec<&str> = (0..src.len()).map(|i| src.page_name(i)).collect();
    assert_eq!(names, ["星降る坂道/002.jpg", "星降る坂道/表紙.jpg"]);
    assert_eq!(src.read(1).unwrap(), page("cover"));
}

#[test]
fn sevenz_plain_and_solid() {
    let t = TempDir::new("7z");
    for solid in [false, true] {
        let p = t.0.join(format!("Lantern Bay {solid}.cb7"));
        let files: Vec<_> = NAMES.iter().map(|n| (*n, page(n))).collect();
        sevenz_file(&p, solid, &files);
        assert_eq!(sniff(&p).unwrap(), Some(Format::SevenZ));
        let src = ArchiveSource::open(&p).unwrap();
        assert_eq!(src.solid.is_some(), solid);
        expect_sorted(&src);
        // pages read out of order and from several threads at once
        let src = std::sync::Arc::new(src);
        let hs: Vec<_> = (0..3)
            .rev()
            .map(|i| {
                let s = src.clone();
                std::thread::spawn(move || s.read(i).unwrap())
            })
            .collect();
        let got: Vec<Vec<u8>> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(got[0], page("vol/p10.jpg"));
    }
}

#[test]
fn extension_does_not_decide_the_format() {
    let t = TempDir::new("sniff");
    // a ZIP named .cbr, as plenty of comic files are
    let p = t.0.join("Moth Garden 01.cbr");
    zip_file(&p, &[("01.png", page("a")), ("02.png", page("b"))]);
    let src = ArchiveSource::open(&p).unwrap();
    assert_eq!(src.len(), 2);
    std::fs::write(t.0.join("x.cbz"), b"not an archive").unwrap();
    assert!(ArchiveSource::open(&t.0.join("x.cbz")).is_err());
}

#[test]
fn zip_names_in_cp932_and_cp949() {
    let t = TempDir::new("cp");
    let sjis = |s: &str| encoding_rs::SHIFT_JIS.encode(s).0.into_owned();
    let p = t.0.join("jp.zip");
    raw_zip(
        &p,
        &[
            (sjis("月夜の図書館 第1巻/001.jpg"), page("1")),
            (sjis("月夜の図書館 第1巻/表紙.jpg"), page("c")),
        ],
    );
    let src = ArchiveSource::open(&p).unwrap();
    assert_eq!(src.page_name(0), "月夜の図書館 第1巻/001.jpg");
    assert_eq!(src.page_name(1), "月夜の図書館 第1巻/表紙.jpg");
    assert_eq!(src.read(1).unwrap(), page("c"));

    let kr = |s: &str| encoding_rs::EUC_KR.encode(s).0.into_owned();
    let p = t.0.join("kr.zip");
    raw_zip(
        &p,
        &[
            (kr("바람의 정원 01/01.jpg"), page("1")),
            (kr("바람의 정원 02/01.jpg"), page("2")),
        ],
    );
    // two volume folders: the library splits it into two books
    let vols = crate::source::archive_volumes(&p).unwrap();
    assert_eq!(vols, ["바람의 정원 01", "바람의 정원 02"]);
    let (v, _) = crate::source::open(&p.join("바람의 정원 02")).unwrap();
    assert_eq!(v.read(0).unwrap(), page("2"));
}

fn epub(path: &Path, rtl: bool, encrypted: bool, text: bool) {
    let dir = if rtl { "rtl" } else { "ltr" };
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
 <metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">Paper Kites</dc:title></metadata>
 <manifest>
  <item id="p1" href="xhtml/p-cover.xhtml" media-type="application/xhtml+xml"/>
  <item id="p2" href="xhtml/p-002.xhtml" media-type="application/xhtml+xml"/>
  <item id="p3" href="xhtml/p-003.xhtml" media-type="application/xhtml+xml"/>
  <item id="i1" href="image/zz-cover.jpg" media-type="image/jpeg"/>
  <item id="i2" href="image/b%20page.jpg" media-type="image/jpeg"/>
  <item id="i3" href="image/a-last.png" media-type="image/png"/>
 </manifest>
 <spine page-progression-direction="{dir}">
  <itemref idref="p1"/><itemref idref="p2"/><itemref idref="p3"/>
 </spine>
</package>"#
    );
    let svg = |img: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10"><image width="10" height="10" xlink:href="{img}"/></svg></body></html>"#
        )
    };
    let words = "<html><body><p>Once upon a time.</p></body></html>".to_string();
    let mut files: Vec<(&str, Vec<u8>)> = vec![
        ("mimetype", b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml",
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="item/standard.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_vec(),
        ),
        ("item/standard.opf", opf.into_bytes()),
        ("item/xhtml/p-cover.xhtml", svg("../image/zz-cover.jpg").into_bytes()),
        (
            "item/xhtml/p-002.xhtml",
            if text { words.clone() } else { svg("../image/b%20page.jpg") }.into_bytes(),
        ),
        (
            "item/xhtml/p-003.xhtml",
            if text { words.clone() } else { r#"<html><body><img src="../image/a-last.png"/></body></html>"#.to_string() }.into_bytes(),
        ),
        ("item/image/zz-cover.jpg", page("cover")),
        ("item/image/b page.jpg", page("two")),
        ("item/image/a-last.png", page("three")),
    ];
    if encrypted {
        files.push((
            "META-INF/encryption.xml",
            br#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#"><enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes256-cbc"/><enc:CipherData><enc:CipherReference URI="item/image/b%20page.jpg"/></enc:CipherData></enc:EncryptedData></encryption>"#.to_vec(),
        ));
    }
    zip_file(path, &files);
}

#[test]
fn picture_epub_follows_the_spine() {
    let t = TempDir::new("epub");
    let p = t.0.join("Paper Kites 01.epub");
    epub(&p, true, false, false);
    let src = ArchiveSource::open(&p).unwrap();
    let got = all_pages(&src);
    assert_eq!(
        got,
        [
            ("item/image/zz-cover.jpg".to_string(), page("cover")),
            ("item/image/b page.jpg".to_string(), page("two")),
            ("item/image/a-last.png".to_string(), page("three")),
        ]
    );
    assert_eq!(src.prefers_rtl(), Some(true));
    // its folders are not volumes
    assert!(crate::source::archive_volumes(&p).unwrap().is_empty());

    epub(&p, false, false, false);
    assert_eq!(ArchiveSource::open(&p).unwrap().prefers_rtl(), Some(false));
}

#[test]
fn protected_and_text_epubs_are_refused() {
    let t = TempDir::new("epub-no");
    let p = t.0.join("locked.epub");
    epub(&p, true, true, false);
    let e = ArchiveSource::open(&p).err().unwrap();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    let p = t.0.join("novel.epub");
    epub(&p, false, false, true);
    let e = ArchiveSource::open(&p).err().unwrap();
    assert_eq!(e.kind(), io::ErrorKind::Unsupported);
}

#[test]
fn new_picture_formats_decode() {
    crate::decode::ensure_formats();
    for (name, bytes) in [
        ("avif", &include_bytes!("testdata/page.avif")[..]),
        ("jxl", &include_bytes!("testdata/page.jxl")[..]),
        ("webp", &include_bytes!("testdata/lossy.webp")[..]),
    ] {
        let img = image::load_from_memory(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((img.width(), img.height()), (96, 128), "{name}");
        // the page decoder path too
        let (size, levels) = crate::decode::decode_with_mips(bytes, 4096).unwrap();
        assert_eq!(size, (96, 128), "{name}");
        assert!(!levels.is_empty());
        // a gradient: the top-left corner is dark red-free, bottom-right bright
        let rgba = img.into_rgba8();
        let tl = rgba.get_pixel(0, 0).0;
        let br = rgba.get_pixel(95, 127).0;
        assert!(
            tl[0] < 40 && br[0] > 200 && br[1] > 200,
            "{name}: {tl:?} {br:?}"
        );
    }
}

/// The first page of a big solid archive shows long before the whole archive is
/// decoded, and closing the book stops the stream.
#[test]
fn solid_first_page_does_not_wait_for_the_rest() {
    let t = TempDir::new("solid-big");
    let p = t.0.join("big.7z");
    // ~30 MB of hard-to-compress pages
    let mut seed = 0x2545F4914F6CDD1Du64;
    let mut noise = |n: usize| {
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect::<Vec<u8>>()
    };
    let names: Vec<String> = (1..=30).map(|i| format!("{i:03}.jpg")).collect();
    let files: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (n.as_str(), noise(1 << 20))).collect();
    sevenz_file(&p, true, &files);
    // Within one pass, the first page comes out long before the last: the decoder
    // must not buffer the whole solid block first (multi-threaded LZMA2 did).
    let b = sevenz::SevenZBackend::open(&p).unwrap();
    let idx: Vec<usize> = b.entries().iter().map(|e| e.index).collect();
    let s = std::time::Instant::now();
    let mut first = None;
    let mut n = 0;
    b.stream(&idx, &mut |_, _| {
        first.get_or_insert(s.elapsed());
        n += 1;
        true
    })
    .unwrap();
    let whole = s.elapsed();
    let first = first.unwrap();
    assert_eq!(n, 30);
    eprintln!("solid 7z: first page {first:?}, whole archive {whole:?}");
    assert!(first * 3 < whole, "first page {first:?} vs whole {whole:?}");

    let src = ArchiveSource::open(&p).unwrap();
    assert_eq!(src.read(0).unwrap(), files[0].1);
    assert_eq!(src.read(29).unwrap(), files[29].1);
    drop(src);
}

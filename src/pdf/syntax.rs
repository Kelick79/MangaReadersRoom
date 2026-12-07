//! A small, lazy PDF object reader.
//!
//! It only knows what the viewer needs to pull scanned pages straight out of a PDF:
//! cross-reference tables and streams (including incremental updates and object
//! streams), the page tree, and Flate-compressed data. Objects are read from the file on
//! demand, so opening a 500 MB scan reads a few kilobytes, not the whole file.
//!
//! Anything it does not understand is an error, and the caller hands the page or the
//! whole document to pdfium instead.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// The parser ran off the end of the bytes it was given (a bigger window may help).
    Eof,
    Syntax(&'static str),
    Unsupported(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Eof => write!(f, "unexpected end of data"),
            Error::Syntax(s) => write!(f, "malformed PDF: {s}"),
            Error::Unsupported(s) => write!(f, "unsupported PDF feature: {s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

// ---------------------------------------------------------------------------------------
// Objects

#[derive(Clone, Debug, PartialEq)]
pub enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(Vec<u8>),
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Ref(u32, u16),
    Stream(Dict, StreamData),
}

/// Where a stream's (still encoded) bytes are.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamData {
    /// Byte range in the file.
    File { offset: u64, len: u64 },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dict(pub Vec<(Vec<u8>, Obj)>);

impl Dict {
    pub fn get(&self, key: &str) -> Option<&Obj> {
        self.0
            .iter()
            .find(|(k, _)| k == key.as_bytes())
            .map(|(_, v)| v)
    }
}

impl Obj {
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Obj::Int(i) => Some(*i),
            Obj::Real(r) => Some(*r as i64),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Obj::Int(i) => Some(*i as f64),
            Obj::Real(r) => Some(*r),
            _ => None,
        }
    }
    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }
    pub fn is_name(&self, n: &str) -> bool {
        self.as_name() == Some(n.as_bytes())
    }
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _) => Some(d),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&[Obj]> {
        match self {
            Obj::Array(a) => Some(a),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Lexer / parser over a byte slice

fn is_white(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}
fn is_delim(c: u8) -> bool {
    matches!(
        c,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

#[derive(Debug, PartialEq)]
pub enum Tok<'a> {
    Obj(Obj),
    /// A bare keyword or content-stream operator (`obj`, `R`, `Do`, `cm` ...).
    Word(&'a [u8]),
    ArrayStart,
    ArrayEnd,
    DictStart,
    DictEnd,
}

pub struct Lexer<'a> {
    pub buf: &'a [u8],
    pub pos: usize,
    /// False when `buf` is a window that stops before the real end of the data, so that
    /// running out of bytes means "read more" rather than "done".
    complete: bool,
}

impl<'a> Lexer<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            complete: true,
        }
    }

    fn window(buf: &'a [u8], complete: bool) -> Self {
        Self {
            buf,
            pos: 0,
            complete,
        }
    }

    pub fn skip_ws(&mut self) {
        while let Some(&c) = self.buf.get(self.pos) {
            if is_white(c) {
                self.pos += 1;
            } else if c == b'%' {
                while let Some(&c) = self.buf.get(self.pos) {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// Next token, or `Ok(None)` at the end of the buffer.
    pub fn token(&mut self) -> Result<Option<Tok<'a>>> {
        self.skip_ws();
        let Some(&c) = self.buf.get(self.pos) else {
            return Ok(None);
        };
        let b = self.buf;
        Ok(Some(match c {
            b'[' => {
                self.pos += 1;
                Tok::ArrayStart
            }
            b']' => {
                self.pos += 1;
                Tok::ArrayEnd
            }
            b'<' if b.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Tok::DictStart
            }
            b'>' if b.get(self.pos + 1) == Some(&b'>') => {
                self.pos += 2;
                Tok::DictEnd
            }
            b'<' => Tok::Obj(Obj::Str(self.hex_string()?)),
            b'(' => Tok::Obj(Obj::Str(self.literal_string()?)),
            b'/' => Tok::Obj(Obj::Name(self.name())),
            b'+' | b'-' | b'.' | b'0'..=b'9' => self.number(),
            b')' | b'>' | b'{' | b'}' => {
                self.pos += 1;
                Tok::Word(&b[self.pos - 1..self.pos])
            }
            _ => {
                let start = self.pos;
                while let Some(&c) = b.get(self.pos) {
                    if is_white(c) || is_delim(c) {
                        break;
                    }
                    self.pos += 1;
                }
                match &b[start..self.pos] {
                    b"true" => Tok::Obj(Obj::Bool(true)),
                    b"false" => Tok::Obj(Obj::Bool(false)),
                    b"null" => Tok::Obj(Obj::Null),
                    w => Tok::Word(w),
                }
            }
        }))
    }

    fn number(&mut self) -> Tok<'a> {
        let start = self.pos;
        let b = self.buf;
        let mut real = false;
        self.pos += 1;
        while let Some(&c) = b.get(self.pos) {
            match c {
                b'0'..=b'9' => {}
                b'.' => real = true,
                // some writers emit "1.-5" or "--1"; keep consuming sign characters
                b'-' | b'+' => {}
                _ => break,
            }
            self.pos += 1;
        }
        let s = std::str::from_utf8(&b[start..self.pos]).unwrap_or("0");
        if real {
            Tok::Obj(Obj::Real(s.parse().unwrap_or(0.0)))
        } else {
            match s.parse::<i64>() {
                Ok(i) => Tok::Obj(Obj::Int(i)),
                Err(_) => Tok::Obj(Obj::Real(s.parse().unwrap_or(0.0))),
            }
        }
    }

    fn name(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut out = Vec::new();
        while let Some(&c) = self.buf.get(self.pos) {
            if is_white(c) || is_delim(c) {
                break;
            }
            if c == b'#'
                && let Some(h) = self
                    .buf
                    .get(self.pos + 1..self.pos + 3)
                    .and_then(|h| std::str::from_utf8(h).ok())
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(h);
                self.pos += 3;
                continue;
            }
            out.push(c);
            self.pos += 1;
        }
        out
    }

    fn hex_string(&mut self) -> Result<Vec<u8>> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut hi: Option<u8> = None;
        loop {
            let c = *self.buf.get(self.pos).ok_or(Error::Eof)?;
            self.pos += 1;
            if c == b'>' {
                break;
            }
            let v = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => continue,
            };
            match hi.take() {
                Some(h) => out.push(h << 4 | v),
                None => hi = Some(v),
            }
        }
        if let Some(h) = hi {
            out.push(h << 4);
        }
        Ok(out)
    }

    fn literal_string(&mut self) -> Result<Vec<u8>> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1;
        loop {
            let c = *self.buf.get(self.pos).ok_or(Error::Eof)?;
            self.pos += 1;
            match c {
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                b'\\' => {
                    let e = *self.buf.get(self.pos).ok_or(Error::Eof)?;
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                match self.buf.get(self.pos) {
                                    Some(&d @ b'0'..=b'7') => {
                                        v = v * 8 + (d - b'0') as u32;
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        b'\r' => {
                            if self.buf.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                _ => out.push(c),
            }
        }
        Ok(out)
    }

    /// Parse one object, resolving `n g R` into [`Obj::Ref`].
    pub fn object(&mut self) -> Result<Obj> {
        let t = self.token()?.ok_or(Error::Eof)?;
        self.object_from(t)
    }

    fn object_from(&mut self, t: Tok<'a>) -> Result<Obj> {
        match t {
            Tok::Obj(Obj::Int(n)) => {
                // lookahead for "g R"
                let save = self.pos;
                if let Ok(Some(Tok::Obj(Obj::Int(g)))) = self.token()
                    && let Ok(Some(Tok::Word(b"R"))) = self.token()
                    && (0..=u32::MAX as i64).contains(&n)
                    && (0..=u16::MAX as i64).contains(&g)
                {
                    return Ok(Obj::Ref(n as u32, g as u16));
                }
                // a short window can cut "12 0 R" in half; let the caller retry
                if !self.complete && self.pos >= self.buf.len() {
                    return Err(Error::Eof);
                }
                self.pos = save;
                Ok(Obj::Int(n))
            }
            Tok::Obj(o) => Ok(o),
            Tok::ArrayStart => {
                let mut v = Vec::new();
                loop {
                    match self.token()?.ok_or(Error::Eof)? {
                        Tok::ArrayEnd => break,
                        t => v.push(self.object_from(t)?),
                    }
                }
                Ok(Obj::Array(v))
            }
            Tok::DictStart => {
                let mut d = Vec::new();
                loop {
                    match self.token()?.ok_or(Error::Eof)? {
                        Tok::DictEnd => break,
                        Tok::Obj(Obj::Name(k)) => {
                            let t = self.token()?.ok_or(Error::Eof)?;
                            if t == Tok::DictEnd {
                                // "/Key >>" with the value missing
                                d.push((k, Obj::Null));
                                break;
                            }
                            d.push((k, self.object_from(t)?));
                        }
                        _ => return Err(Error::Syntax("dictionary key")),
                    }
                }
                Ok(Obj::Dict(Dict(d)))
            }
            Tok::Word(_) | Tok::ArrayEnd | Tok::DictEnd => Err(Error::Syntax("unexpected token")),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Filters

/// Decode a stream's bytes through its general-purpose filters (Flate, LZW, ASCII85,
/// ASCIIHex, RunLength). Image codecs such as DCT are not decoded here: the caller checks
/// the filter list before asking.
pub fn decode_flate_chain(dict: &Dict, raw: Vec<u8>, doc: &Doc) -> Result<Vec<u8>> {
    let filters = filter_names(dict, doc)?;
    let parms = doc.resolve(
        dict.get("DecodeParms")
            .or(dict.get("DP"))
            .unwrap_or(&Obj::Null),
    )?;
    let mut data = raw;
    for (i, f) in filters.iter().enumerate() {
        let p = match &parms {
            Obj::Array(a) => a.get(i).map(|o| doc.resolve(o)).transpose()?,
            Obj::Dict(_) => Some(parms.clone()),
            _ => None,
        };
        data = match f.as_slice() {
            b"FlateDecode" | b"Fl" => {
                let out = inflate(&data)?;
                match p.as_ref().and_then(|p| p.as_dict()) {
                    Some(p) => unpredict(out, p)?,
                    None => out,
                }
            }
            b"ASCII85Decode" | b"A85" => ascii85(&data)?,
            b"ASCIIHexDecode" | b"AHx" => {
                // same syntax as a hex string: "<" digits ">"
                let mut tmp = Vec::with_capacity(data.len() + 2);
                tmp.push(b'<');
                tmp.extend(data.iter().copied().take_while(|&c| c != b'>'));
                tmp.push(b'>');
                Lexer::new(&tmp).hex_string()?
            }
            b"LZWDecode" | b"LZW" => {
                let early = p
                    .as_ref()
                    .and_then(|p| p.as_dict()?.get("EarlyChange")?.as_int())
                    .unwrap_or(1);
                let out = lzw(&data, early != 0);
                match p.as_ref().and_then(|p| p.as_dict()) {
                    Some(p) => unpredict(out, p)?,
                    None => out,
                }
            }
            b"RunLengthDecode" | b"RL" => run_length(&data),
            _ => return Err(Error::Unsupported("stream filter")),
        };
    }
    Ok(data)
}

pub fn filter_names(dict: &Dict, doc: &Doc) -> Result<Vec<Vec<u8>>> {
    let f = doc.resolve(dict.get("Filter").or(dict.get("F")).unwrap_or(&Obj::Null))?;
    Ok(match f {
        Obj::Null => vec![],
        Obj::Name(n) => vec![n],
        Obj::Array(a) => a
            .iter()
            .filter_map(|o| doc.resolve(o).ok()?.as_name().map(<[u8]>::to_vec))
            .collect(),
        _ => return Err(Error::Syntax("filter")),
    })
}

fn ascii85(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() * 4 / 5);
    let mut group = [0u32; 5];
    let mut n = 0;
    let body = match find(data, b"<~") {
        Some(i) => &data[i + 2..],
        None => data,
    };
    for &c in body {
        match c {
            b'~' => break,
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group[n] = (c - b'!') as u32;
                n += 1;
                if n == 5 {
                    let v = group.iter().fold(0u64, |a, &d| a * 85 + d as u64);
                    out.extend_from_slice(&(v as u32).to_be_bytes());
                    n = 0;
                }
            }
            c if is_white(c) => {}
            _ => return Err(Error::Syntax("ascii85")),
        }
    }
    if n > 1 {
        for g in group.iter_mut().skip(n) {
            *g = 84;
        }
        let v = group.iter().fold(0u64, |a, &d| a * 85 + d as u64);
        out.extend_from_slice(&(v as u32).to_be_bytes()[..n - 1]);
    }
    Ok(out)
}

fn lzw(data: &[u8], early: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut table: Vec<Vec<u8>> = Vec::new();
    let reset = |t: &mut Vec<Vec<u8>>| {
        t.clear();
        t.extend((0..=255u8).map(|b| vec![b]));
        t.push(vec![]); // 256 clear
        t.push(vec![]); // 257 end
    };
    reset(&mut table);
    let (mut bits, mut acc, mut nbits) = (9u32, 0u32, 0u32);
    let mut prev: Option<Vec<u8>> = None;
    for &byte in data {
        acc = acc << 8 | byte as u32;
        nbits += 8;
        while nbits >= bits {
            let code = (acc >> (nbits - bits)) & ((1 << bits) - 1);
            nbits -= bits;
            match code {
                256 => {
                    reset(&mut table);
                    bits = 9;
                    prev = None;
                    continue;
                }
                257 => return out,
                _ => {}
            }
            let entry = if (code as usize) < table.len() {
                table[code as usize].clone()
            } else if let Some(p) = &prev {
                let mut e = p.clone();
                e.push(p[0]);
                e
            } else {
                return out;
            };
            out.extend_from_slice(&entry);
            if let Some(mut p) = prev.take() {
                p.push(entry[0]);
                table.push(p);
            }
            prev = Some(entry);
            let limit = table.len() + early as usize;
            bits = if limit >= 2048 {
                12
            } else if limit >= 1024 {
                11
            } else if limit >= 512 {
                10
            } else {
                9
            };
        }
    }
    out
}

fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let n = data[i] as usize;
        i += 1;
        if n == 128 {
            break;
        } else if n < 128 {
            out.extend_from_slice(data.get(i..i + n + 1).unwrap_or(&[]));
            i += n + 1;
        } else if let Some(&b) = data.get(i) {
            out.extend(std::iter::repeat_n(b, 257 - n));
            i += 1;
        }
    }
    out
}

fn inflate(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() * 3);
    let mut z = flate2::read::ZlibDecoder::new(data);
    match z.read_to_end(&mut out) {
        Ok(_) => Ok(out),
        // Truncated or checksum-less streams are common; keep what was decoded.
        Err(_) if !out.is_empty() => Ok(out),
        Err(_) => {
            // Some writers omit the zlib header.
            out.clear();
            flate2::read::DeflateDecoder::new(data)
                .read_to_end(&mut out)
                .map_err(|_| Error::Syntax("flate data"))?;
            Ok(out)
        }
    }
}

/// Undo PNG row predictors (Predictor >= 10). TIFF predictor 2 is not supported.
fn unpredict(data: Vec<u8>, p: &Dict) -> Result<Vec<u8>> {
    let pred = p.get("Predictor").and_then(Obj::as_int).unwrap_or(1);
    if pred < 2 {
        return Ok(data);
    }
    if pred == 2 {
        return Err(Error::Unsupported("TIFF predictor"));
    }
    let colors = p.get("Colors").and_then(Obj::as_int).unwrap_or(1).max(1) as usize;
    let bpc = p
        .get("BitsPerComponent")
        .and_then(Obj::as_int)
        .unwrap_or(8)
        .max(1) as usize;
    let cols = p.get("Columns").and_then(Obj::as_int).unwrap_or(1).max(1) as usize;
    let bpp = (colors * bpc).div_ceil(8).max(1);
    let row = (colors * bpc * cols).div_ceil(8);
    let mut out = Vec::with_capacity(data.len());
    let mut prev = vec![0u8; row];
    for chunk in data.chunks(row + 1) {
        if chunk.len() < row + 1 {
            break;
        }
        let kind = chunk[0];
        let mut cur = chunk[1..].to_vec();
        for i in 0..row {
            let a = if i >= bpp { cur[i - bpp] as i16 } else { 0 };
            let b = prev[i] as i16;
            let c = if i >= bpp { prev[i - bpp] as i16 } else { 0 };
            let add = match kind {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) / 2,
                4 => {
                    let pp = a + b - c;
                    let (pa, pb, pc) = ((pp - a).abs(), (pp - b).abs(), (pp - c).abs());
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                _ => return Err(Error::Syntax("png predictor")),
            };
            cur[i] = cur[i].wrapping_add(add as u8);
        }
        out.extend_from_slice(&cur);
        prev = cur;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Document

#[derive(Clone, Copy, Debug)]
enum XRef {
    Free,
    Offset(u64),
    /// Object `index` inside object stream `stream`.
    InStream {
        stream: u32,
        index: u32,
    },
}

/// The objects of one decoded object stream, with their numbers.
type ObjStream = Arc<Vec<(u32, Obj)>>;

pub struct Doc {
    file: Mutex<File>,
    len: u64,
    /// Bytes of junk before `%PDF-`; some files have it and their offsets ignore it.
    header_shift: u64,
    xref: HashMap<u32, XRef>,
    pub trailer: Dict,
    cache: Mutex<HashMap<u32, Arc<Obj>>>,
    objstm: Mutex<HashMap<u32, ObjStream>>,
}

impl Doc {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut doc = Self {
            file: Mutex::new(file),
            len,
            header_shift: 0,
            xref: HashMap::new(),
            trailer: Dict::default(),
            cache: Mutex::new(HashMap::new()),
            objstm: Mutex::new(HashMap::new()),
        };
        let head = doc.read_at(0, 1024.min(len) as usize)?;
        let shift = find(&head, b"%PDF-").ok_or(Error::Syntax("not a PDF"))?;
        doc.header_shift = shift as u64;

        let tail_len = 4096.min(len);
        let tail = doc.read_at(len - tail_len, tail_len as usize)?;
        let at = rfind(&tail, b"startxref").ok_or(Error::Syntax("no startxref"))?;
        let mut lx = Lexer::new(&tail[at + 9..]);
        let start = match lx.token()? {
            Some(Tok::Obj(o)) => o.as_int().ok_or(Error::Syntax("startxref offset"))? as u64,
            _ => return Err(Error::Syntax("startxref offset")),
        };

        let mut next = Some(start);
        let mut seen = Vec::new();
        let mut first = true;
        while let Some(off) = next.take() {
            if seen.contains(&off) || seen.len() > 64 {
                break;
            }
            seen.push(off);
            let trailer = doc.read_xref_section(off).or_else(|e| match shift {
                0 => Err(e),
                s => doc.read_xref_section(off + s as u64),
            })?;
            if let Some(Obj::Int(stm)) = trailer.get("XRefStm") {
                // hybrid file: the stream carries the compressed objects
                let _ = doc.read_xref_section(*stm as u64);
            }
            next = trailer.get("Prev").and_then(Obj::as_int).map(|p| p as u64);
            if first {
                doc.trailer = trailer;
                first = false;
            }
        }
        if doc.trailer.get("Encrypt").is_some() {
            return Err(Error::Unsupported("encrypted"));
        }
        if doc.trailer.get("Root").is_none() {
            return Err(Error::Syntax("no document catalog"));
        }
        Ok(doc)
    }

    pub fn read_at(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        use std::io::{Seek, SeekFrom};
        let mut f = self.file.lock().unwrap();
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = Vec::with_capacity(len);
        (&mut *f).take(len as u64).read_to_end(&mut buf)?;
        Ok(buf)
    }

    /// Calls `f` on a window of the file starting at `offset`, growing the window while
    /// `f` runs out of bytes.
    fn with_window<T>(
        &self,
        offset: u64,
        mut f: impl FnMut(Lexer<'_>, &[u8]) -> Result<T>,
    ) -> Result<T> {
        let mut size = 4096usize;
        loop {
            let left = self.len.saturating_sub(offset) as usize;
            let buf = self.read_at(offset, size.min(left))?;
            match f(Lexer::window(&buf, size >= left), &buf) {
                Err(Error::Eof) if size < left && size < 64 << 20 => size *= 4,
                r => return r,
            }
        }
    }

    /// Parse the xref table or stream at `off`, adding entries that later sections have
    /// not already set. Returns its trailer.
    fn read_xref_section(&mut self, off: u64) -> Result<Dict> {
        let is_table = self.read_at(off, 4)? == b"xref";
        if is_table {
            let (entries, trailer) = self.with_window(off, |mut lx, _| {
                lx.token()?; // "xref"
                let mut entries = Vec::new();
                loop {
                    match lx.token()?.ok_or(Error::Eof)? {
                        Tok::Word(b"trailer") => break,
                        Tok::Obj(Obj::Int(first)) => {
                            let count = lx.object()?.as_int().ok_or(Error::Syntax("xref"))?;
                            for i in 0..count {
                                let o = lx.object()?.as_int().ok_or(Error::Syntax("xref"))?;
                                let _gen = lx.object()?;
                                let kind = match lx.token()?.ok_or(Error::Eof)? {
                                    Tok::Word(w) => w.first().copied(),
                                    _ => None,
                                };
                                let e = match kind {
                                    Some(b'n') => XRef::Offset(o as u64),
                                    _ => XRef::Free,
                                };
                                entries.push(((first + i) as u32, e));
                            }
                        }
                        _ => return Err(Error::Syntax("xref table")),
                    }
                }
                let t = match lx.object()? {
                    Obj::Dict(d) => d,
                    _ => return Err(Error::Syntax("trailer")),
                };
                Ok((entries, t))
            })?;
            for (n, e) in entries {
                self.xref.entry(n).or_insert(e);
            }
            Ok(trailer)
        } else {
            let (_, obj) = self.parse_indirect_at(off)?;
            let Obj::Stream(dict, data) = obj else {
                return Err(Error::Syntax("xref stream"));
            };
            let raw = self.stream_raw(&data)?;
            let bytes = decode_flate_chain(&dict, raw, self)?;
            let w: Vec<usize> = dict
                .get("W")
                .and_then(Obj::as_array)
                .ok_or(Error::Syntax("xref W"))?
                .iter()
                .map(|o| o.as_int().unwrap_or(0).max(0) as usize)
                .collect();
            if w.len() < 3 || w.iter().any(|&x| x > 8) {
                return Err(Error::Syntax("xref W"));
            }
            let size = dict.get("Size").and_then(Obj::as_int).unwrap_or(0);
            let index: Vec<i64> = match dict.get("Index").and_then(Obj::as_array) {
                Some(a) => a.iter().filter_map(Obj::as_int).collect(),
                None => vec![0, size],
            };
            let rec = w[0] + w[1] + w[2];
            let field = |b: &[u8]| b.iter().fold(0u64, |a, &x| a << 8 | x as u64);
            let mut pos = 0;
            for pair in index.chunks(2) {
                let [first, count] = pair else { break };
                for i in 0..*count {
                    let Some(r) = bytes.get(pos..pos + rec) else {
                        break;
                    };
                    pos += rec;
                    let t = if w[0] == 0 { 1 } else { field(&r[..w[0]]) };
                    let a = field(&r[w[0]..w[0] + w[1]]);
                    let b = field(&r[w[0] + w[1]..]);
                    let e = match t {
                        1 => XRef::Offset(a),
                        2 => XRef::InStream {
                            stream: a as u32,
                            index: b as u32,
                        },
                        _ => XRef::Free,
                    };
                    self.xref.entry((first + i) as u32).or_insert(e);
                }
            }
            Ok(dict)
        }
    }

    /// Parse "n g obj ... endobj" at a file offset.
    fn parse_indirect_at(&self, off: u64) -> Result<(u32, Obj)> {
        let (num, obj) = self.with_window(off, |mut lx, buf| {
            let num = lx
                .object()?
                .as_int()
                .ok_or(Error::Syntax("object number"))?;
            let _gen = lx.object()?;
            match lx.token()?.ok_or(Error::Eof)? {
                Tok::Word(b"obj") => {}
                _ => return Err(Error::Syntax("expected obj")),
            }
            let obj = lx.object()?;
            // "stream" keyword followed by EOL?
            let save = lx.pos;
            if let Obj::Dict(d) = &obj {
                if let Some(Tok::Word(b"stream")) = lx.token()? {
                    let mut p = lx.pos;
                    if buf.get(p) == Some(&b'\r') {
                        p += 1;
                    }
                    if buf.get(p) == Some(&b'\n') {
                        p += 1;
                    }
                    return Ok((
                        num,
                        Obj::Stream(
                            d.clone(),
                            StreamData::File {
                                offset: off + p as u64,
                                len: u64::MAX, // filled in below
                            },
                        ),
                    ));
                }
                lx.pos = save;
            }
            Ok((num, obj))
        })?;
        // Resolve /Length outside the window closure (it may be an indirect object).
        if let Obj::Stream(d, StreamData::File { offset, .. }) = &obj {
            let len = match d.get("Length") {
                Some(Obj::Int(l)) => Some(*l as u64),
                Some(r @ Obj::Ref(..)) => self
                    .resolve(r)
                    .ok()
                    .and_then(|o| o.as_int())
                    .map(|l| l as u64),
                _ => None,
            };
            let len = match len {
                Some(l) if offset + l <= self.len && self.endstream_near(offset + l) => l,
                _ => self.find_endstream(*offset)?,
            };
            return Ok((
                num as u32,
                Obj::Stream(
                    d.clone(),
                    StreamData::File {
                        offset: *offset,
                        len,
                    },
                ),
            ));
        }
        Ok((num as u32, obj))
    }

    fn endstream_near(&self, at: u64) -> bool {
        self.read_at(at, 32)
            .map(|b| find(&b, b"endstream").is_some())
            .unwrap_or(false)
    }

    /// Recover a stream's length by looking for `endstream` (wrong /Length values happen).
    fn find_endstream(&self, offset: u64) -> Result<u64> {
        let mut pos = offset;
        let chunk = 1 << 20;
        while pos < self.len {
            let buf = self.read_at(pos, chunk + 16)?;
            if let Some(i) = find(&buf, b"endstream") {
                let mut end = pos + i as u64;
                // drop the EOL before the keyword
                let tail = self.read_at(end.saturating_sub(2).max(offset), 2)?;
                if tail.ends_with(b"\r\n") {
                    end -= 2;
                } else if tail.ends_with(b"\n") || tail.ends_with(b"\r") {
                    end -= 1;
                }
                return Ok(end - offset);
            }
            pos += chunk as u64;
        }
        Err(Error::Syntax("stream without endstream"))
    }

    pub fn stream_raw(&self, data: &StreamData) -> Result<Vec<u8>> {
        let StreamData::File { offset, len } = data;
        if *len > 512 << 20 {
            return Err(Error::Unsupported("huge stream"));
        }
        self.read_at(*offset, *len as usize)
    }

    /// Stream bytes with Flate filters undone.
    pub fn stream_decoded(&self, obj: &Obj) -> Result<Vec<u8>> {
        let Obj::Stream(d, data) = obj else {
            return Err(Error::Syntax("expected stream"));
        };
        decode_flate_chain(d, self.stream_raw(data)?, self)
    }

    pub fn get(&self, num: u32) -> Result<Arc<Obj>> {
        if let Some(o) = self.cache.lock().unwrap().get(&num) {
            return Ok(o.clone());
        }
        let obj = match self.xref.get(&num).copied() {
            None | Some(XRef::Free) => Obj::Null,
            Some(XRef::Offset(off)) => {
                let parsed = self
                    .parse_indirect_at(off)
                    .or_else(|e| match self.header_shift {
                        0 => Err(e),
                        s => self.parse_indirect_at(off + s),
                    })?;
                parsed.1
            }
            Some(XRef::InStream { stream, index }) => {
                let objs = self.object_stream(stream)?;
                objs.get(index as usize)
                    .filter(|(n, _)| *n == num)
                    .or_else(|| objs.iter().find(|(n, _)| *n == num))
                    .map(|(_, o)| o.clone())
                    .unwrap_or(Obj::Null)
            }
        };
        let obj = Arc::new(obj);
        let mut c = self.cache.lock().unwrap();
        if c.len() > 4096 {
            c.clear();
        }
        c.insert(num, obj.clone());
        Ok(obj)
    }

    fn object_stream(&self, num: u32) -> Result<ObjStream> {
        if let Some(o) = self.objstm.lock().unwrap().get(&num) {
            return Ok(o.clone());
        }
        let stm = match self.xref.get(&num).copied() {
            Some(XRef::Offset(off)) => self.parse_indirect_at(off)?.1,
            _ => return Err(Error::Syntax("object stream location")),
        };
        let d = stm.as_dict().ok_or(Error::Syntax("object stream"))?;
        let n = d.get("N").and_then(Obj::as_int).unwrap_or(0) as usize;
        let first = d.get("First").and_then(Obj::as_int).unwrap_or(0) as usize;
        let data = self.stream_decoded(&stm)?;
        let mut lx = Lexer::new(&data);
        let mut heads = Vec::with_capacity(n);
        for _ in 0..n {
            let a = lx.object()?.as_int().unwrap_or(0) as u32;
            let b = lx.object()?.as_int().unwrap_or(0) as usize;
            heads.push((a, b));
        }
        let mut objs = Vec::with_capacity(n);
        for (a, b) in heads {
            let mut lx = Lexer::new(data.get(first + b..).unwrap_or(&[]));
            objs.push((a, lx.object().unwrap_or(Obj::Null)));
        }
        let objs = Arc::new(objs);
        self.objstm.lock().unwrap().insert(num, objs.clone());
        Ok(objs)
    }

    /// Follow references until a direct object.
    pub fn resolve(&self, o: &Obj) -> Result<Obj> {
        let mut cur = o.clone();
        for _ in 0..16 {
            match cur {
                Obj::Ref(n, _) => cur = (*self.get(n)?).clone(),
                other => return Ok(other),
            }
        }
        Err(Error::Syntax("reference loop"))
    }

    /// Resolve and expect a dictionary (or a stream's dictionary).
    pub fn dict(&self, o: &Obj) -> Result<Dict> {
        match self.resolve(o)? {
            Obj::Dict(d) | Obj::Stream(d, _) => Ok(d),
            _ => Err(Error::Syntax("expected dictionary")),
        }
    }

    /// The leaves of the page tree, with inherited attributes applied. Stops after `max`.
    pub fn pages(&self, max: usize) -> Result<Vec<Page>> {
        let root = self.dict(self.trailer.get("Root").unwrap_or(&Obj::Null))?;
        let pages = root.get("Pages").ok_or(Error::Syntax("no page tree"))?;
        let mut out = Vec::new();
        let inherit = Inherited::default();
        self.walk_pages(pages, &inherit, 0, max, &mut out)?;
        Ok(out)
    }

    fn walk_pages(
        &self,
        node: &Obj,
        inh: &Inherited,
        depth: usize,
        max: usize,
        out: &mut Vec<Page>,
    ) -> Result<()> {
        if depth > 64 {
            return Err(Error::Syntax("page tree too deep"));
        }
        let d = self.dict(node)?;
        let mut inh = inh.clone();
        if let Some(r) = d.get("Resources") {
            inh.resources = Some(r.clone());
        }
        if let Some(b) = d.get("MediaBox") {
            inh.media = self.rect(b).or(inh.media);
        }
        if let Some(b) = d.get("CropBox") {
            inh.crop = self.rect(b).or(inh.crop);
        }
        if let Some(r) = d.get("Rotate").and_then(|o| self.resolve(o).ok()?.as_int()) {
            inh.rotate = r;
        }
        let is_leaf = d.get("Type").is_some_and(|t| t.is_name("Page"))
            || (d.get("Kids").is_none() && d.get("Contents").is_some());
        if is_leaf {
            let media = inh.media.unwrap_or([0.0, 0.0, 612.0, 792.0]);
            let crop = inh.crop.map(|c| intersect(c, media)).unwrap_or(media);
            out.push(Page {
                dict: d,
                resources: inh.resources.clone(),
                rect: crop,
                rotate: inh.rotate.rem_euclid(360),
            });
            return Ok(());
        }
        let kids = self.resolve(d.get("Kids").unwrap_or(&Obj::Null))?;
        for k in kids.as_array().unwrap_or(&[]) {
            if out.len() >= max {
                break;
            }
            self.walk_pages(k, &inh, depth + 1, max, out)?;
        }
        Ok(())
    }

    fn rect(&self, o: &Obj) -> Option<[f64; 4]> {
        let a = self.resolve(o).ok()?;
        let v: Vec<f64> = a
            .as_array()?
            .iter()
            .filter_map(|x| self.resolve(x).ok()?.as_f64())
            .collect();
        let [x0, y0, x1, y1] = v[..] else { return None };
        Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
    }
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let r = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    if r[2] > r[0] && r[3] > r[1] { r } else { b }
}

#[derive(Clone, Default)]
struct Inherited {
    resources: Option<Obj>,
    media: Option<[f64; 4]>,
    crop: Option<[f64; 4]>,
    rotate: i64,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub dict: Dict,
    pub resources: Option<Obj>,
    /// Visible area (crop box within the media box), in points.
    pub rect: [f64; 4],
    /// 0, 90, 180 or 270.
    pub rotate: i64,
}

impl Page {
    pub fn width(&self) -> f64 {
        self.rect[2] - self.rect[0]
    }
    pub fn height(&self) -> f64 {
        self.rect[3] - self.rect[1]
    }
}

pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_objects() {
        let mut lx = Lexer::new(
            b"<< /Type /Page /Kids [1 0 R 2 0 R] /N 3 /R -1.5 /S (a\\)b(c)) /H <414> /E#20x true >>",
        );
        let Obj::Dict(d) = lx.object().unwrap() else {
            panic!()
        };
        assert!(d.get("Type").unwrap().is_name("Page"));
        assert_eq!(
            d.get("Kids").unwrap(),
            &Obj::Array(vec![Obj::Ref(1, 0), Obj::Ref(2, 0)])
        );
        assert_eq!(d.get("N"), Some(&Obj::Int(3)));
        assert_eq!(d.get("R"), Some(&Obj::Real(-1.5)));
        assert_eq!(d.get("S"), Some(&Obj::Str(b"a)b(c)".to_vec())));
        assert_eq!(d.get("H"), Some(&Obj::Str(vec![0x41, 0x40])));
        assert_eq!(d.get("E x"), Some(&Obj::Bool(true)));
    }

    #[test]
    fn ascii85_and_lzw() {
        assert_eq!(ascii85(b"<~87cURD]j7BEbo80~>").unwrap(), b"Hello world!");
        // "-----A---B" from the PDF spec's LZW example
        let code = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
        assert_eq!(lzw(&code, true), b"-----A---B");
        assert_eq!(
            run_length(&[2, b'a', b'b', b'c', 254, b'x', 128]),
            b"abcxxx"
        );
    }

    #[test]
    fn png_predictor_up() {
        let mut p = Dict::default();
        p.0.push((b"Predictor".to_vec(), Obj::Int(12)));
        p.0.push((b"Columns".to_vec(), Obj::Int(2)));
        let data = vec![2, 1, 2, 2, 1, 1];
        assert_eq!(unpredict(data, &p).unwrap(), vec![1, 2, 2, 3]);
    }
}

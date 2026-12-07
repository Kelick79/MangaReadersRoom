//! A quick look through a page's content stream: which XObjects it draws and where,
//! and whether it shows visible text or paints anything over the picture.

use super::syntax::{Lexer, Obj, Tok};

#[derive(Debug, Default)]
pub struct Summary {
    /// Each `Do`: the XObject's name and the box it lands in, in page space.
    pub draws: Vec<(Vec<u8>, [f64; 4])>,
    /// Every drawn XObject was placed without rotation or mirroring.
    pub upright: bool,
    pub visible_text: bool,
    pub inline_image: bool,
    /// Vector painting after the first drawn XObject (lines or fills over the picture).
    pub other_paint_after_image: bool,
}

type M = [f64; 6];

fn mul(a: &M, b: &M) -> M {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

#[derive(Clone, Copy)]
struct State {
    ctm: M,
    text_render: i64,
}

pub fn scan(content: &[u8]) -> Summary {
    let mut s = Summary {
        upright: true,
        ..Default::default()
    };
    let mut st = State {
        ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        text_render: 0,
    };
    let mut stack: Vec<State> = Vec::new();
    let mut ops: Vec<Obj> = Vec::new();
    let mut lx = Lexer::new(content);
    let num = |o: &Obj| o.as_f64().unwrap_or(0.0);
    loop {
        let t = match lx.token() {
            Ok(Some(t)) => t,
            _ => break,
        };
        let op = match t {
            Tok::Word(w) => w,
            Tok::ArrayStart => {
                // operand array (TJ, d): parse it whole
                let mut depth = 1;
                while depth > 0 {
                    match lx.token() {
                        Ok(Some(Tok::ArrayStart)) => depth += 1,
                        Ok(Some(Tok::ArrayEnd)) => depth -= 1,
                        Ok(Some(_)) => {}
                        _ => return s,
                    }
                }
                ops.push(Obj::Array(vec![]));
                continue;
            }
            Tok::DictStart => {
                // inline dictionary (BDC properties)
                let mut depth = 1;
                while depth > 0 {
                    match lx.token() {
                        Ok(Some(Tok::DictStart)) => depth += 1,
                        Ok(Some(Tok::DictEnd)) => depth -= 1,
                        Ok(Some(_)) => {}
                        _ => return s,
                    }
                }
                ops.push(Obj::Null);
                continue;
            }
            Tok::Obj(o) => {
                ops.push(o);
                continue;
            }
            Tok::ArrayEnd | Tok::DictEnd => continue,
        };
        match op {
            b"q" => stack.push(st),
            b"Q" => {
                if let Some(p) = stack.pop() {
                    st = p;
                }
            }
            b"cm" if ops.len() >= 6 => {
                let n = ops.len();
                let m: M = std::array::from_fn(|i| num(&ops[n - 6 + i]));
                st.ctm = mul(&m, &st.ctm);
            }
            b"Tr" => {
                if let Some(o) = ops.last() {
                    st.text_render = o.as_int().unwrap_or(0);
                }
            }
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                if st.text_render != 3 && st.text_render != 7 {
                    s.visible_text = true;
                }
            }
            b"Do" => {
                if let Some(Obj::Name(n)) = ops.last() {
                    let c = st.ctm;
                    let pts = [
                        (c[4], c[5]),
                        (c[0] + c[4], c[1] + c[5]),
                        (c[2] + c[4], c[3] + c[5]),
                        (c[0] + c[2] + c[4], c[1] + c[3] + c[5]),
                    ];
                    let xs = pts.map(|p| p.0);
                    let ys = pts.map(|p| p.1);
                    let bbox = [
                        xs.iter().copied().fold(f64::MAX, f64::min),
                        ys.iter().copied().fold(f64::MAX, f64::min),
                        xs.iter().copied().fold(f64::MIN, f64::max),
                        ys.iter().copied().fold(f64::MIN, f64::max),
                    ];
                    let eps = 1e-6 * (c[0].abs() + c[3].abs()).max(1.0);
                    if c[1].abs() > eps || c[2].abs() > eps || c[0] <= 0.0 || c[3] <= 0.0 {
                        s.upright = false;
                    }
                    s.draws.push((n.clone(), bbox));
                }
            }
            b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"S" | b"s" | b"sh" => {
                if !s.draws.is_empty() {
                    s.other_paint_after_image = true;
                }
            }
            b"BI" => {
                s.inline_image = true;
                return s;
            }
            _ => {}
        }
        ops.clear();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typical_scan_page() {
        let s = scan(b"q 595.2 0 0 841.9 0 0 cm /Im0 Do Q");
        assert_eq!(s.draws.len(), 1);
        assert_eq!(s.draws[0].0, b"Im0");
        let b = s.draws[0].1;
        assert!((b[2] - 595.2).abs() < 1e-9 && (b[3] - 841.9).abs() < 1e-9);
        assert!(s.upright && !s.visible_text);
    }

    #[test]
    fn ocr_layer_is_invisible() {
        let s = scan(b"q 500 0 0 700 0 0 cm /X1 Do Q BT 3 Tr /F1 12 Tf (hello) Tj ET");
        assert!(!s.visible_text);
        let s = scan(b"BT /F1 12 Tf [(he) -20 (llo)] TJ ET");
        assert!(s.visible_text);
    }

    #[test]
    fn nested_matrices() {
        let s = scan(b"q 2 0 0 2 10 10 cm q 100 0 0 50 0 0 cm /I Do Q Q");
        assert_eq!(s.draws[0].1, [10.0, 10.0, 210.0, 110.0]);
        let s = scan(b"q 100 0 0 -50 0 50 cm /I Do Q");
        assert!(!s.upright);
    }
}

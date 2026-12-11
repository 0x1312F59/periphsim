//! Frame templates.
//!
//! Text frame: `"{status},GS,{weight:+08.2}kg\r\n"`, `{{` / `}}` for literal braces,
//! `{@xor8(1..)}` / `{@len}` for computed parts (ASCII hex / decimal by default).
//!
//! Byte frame: a list of tokens, e.g.
//! `["@len:u8", "00 EE 00", "{epc:hex}", "@crc16_mcrf4xx:le"]`
//! - hex literal: `"A0 01"`, `"0xA0"`; text literal: `"text:OK\r\n"`
//! - field: `"{name}"` (ASCII), `"{name:hex}"`, `"{name:u16be}"`, `"{name:ascii:+08.2}"`, `"{name:bcd:3}"`
//! - length: `"@len:u8"` = bytes after it up to the end; `"@len(2..):u16le"` for an explicit range
//! - checksum: `"@sum8"`, `"@xor8"`, `"@lrc8"`, `"@crc16_modbus"`, `"@crc16_mcrf4xx"`, `"@crc16_ccitt"`,
//!   `"@crc16_xmodem"`, `"@crc32"`; covers everything before it unless a range is given: `"@xor8(1..)"`
//!   skips byte 0, `"@xor8(1..-1)"` also stops one byte before the checksum; output `:le`, `:be`,
//!   `:hex` (ASCII uppercase) or `:hexl`.

use std::collections::HashSet;

use crate::Error;
use crate::checksum::Algo;
use crate::field::Ctx;
use crate::fmt::Spec;
use crate::matcher::parse_hex;
use crate::value::Value;

#[derive(Clone, Debug)]
pub struct Frame {
    tokens: Vec<Token>,
}

#[derive(Clone, Debug)]
enum Token {
    Lit(Vec<u8>),
    Field { name: String, enc: Enc },
    Len { enc: LenEnc, range: Option<Span> },
    Check { algo: Algo, out: CheckOut, range: Option<Span> },
}

#[derive(Clone, Debug)]
enum Enc {
    Ascii(Spec),
    Hex,
    Int { bytes: usize, signed: bool, little: bool },
    F32 { little: bool },
    Bcd(Option<usize>),
}

#[derive(Clone, Copy, Debug)]
enum LenEnc {
    Bin { bytes: usize, little: bool },
    Ascii,
    Hex,
}

#[derive(Clone, Copy, Debug)]
enum CheckOut {
    Bin { little: bool },
    Hex { upper: bool },
}

/// `start..end`; `end` may be negative (counted from the end of the frame) or open.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: usize,
    end: Option<isize>,
}

impl Frame {
    pub fn text(template: &str, known: &HashSet<String>) -> Result<Frame, Error> {
        let mut tokens = Vec::new();
        let mut lit = Vec::new();
        let mut chars = template.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match c {
                '{' if chars.peek().map(|(_, c)| *c) == Some('{') => {
                    chars.next();
                    lit.push(b'{');
                }
                '}' if chars.peek().map(|(_, c)| *c) == Some('}') => {
                    chars.next();
                    lit.push(b'}');
                }
                '{' => {
                    let close = template[i..].find('}').ok_or_else(|| Error::new("unclosed `{` in text frame"))? + i;
                    let inner = &template[i + 1..close];
                    while chars.peek().is_some_and(|(j, _)| *j <= close) {
                        chars.next();
                    }
                    if !lit.is_empty() {
                        tokens.push(Token::Lit(std::mem::take(&mut lit)));
                    }
                    if let Some(special) = inner.strip_prefix('@') {
                        tokens.push(parse_special(special, true)?);
                    } else {
                        let (name, spec) = inner.split_once(':').unwrap_or((inner, ""));
                        check_known(name, known)?;
                        tokens
                            .push(Token::Field { name: name.trim().to_string(), enc: Enc::Ascii(Spec::parse(spec)?) });
                    }
                }
                '}' => return Err(Error::new("unmatched `}` in text frame (write `}}` for a literal brace)")),
                c => {
                    let mut buf = [0u8; 4];
                    lit.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        if !lit.is_empty() {
            tokens.push(Token::Lit(lit));
        }
        Ok(Frame { tokens })
    }

    pub fn bytes(items: &[String], known: &HashSet<String>) -> Result<Frame, Error> {
        let mut tokens = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let err = |e: Error| Error::new(format!("bytes[{i}] `{item}`: {e}"));
            let t = item.trim();
            let token = if let Some(text) = item.strip_prefix("text:") {
                Token::Lit(text.as_bytes().to_vec())
            } else if let Some(inner) = t.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
                if let Some(special) = inner.strip_prefix('@') {
                    parse_special(special, false).map_err(err)?
                } else {
                    parse_field(inner, known).map_err(err)?
                }
            } else if let Some(special) = t.strip_prefix('@') {
                parse_special(special, false).map_err(err)?
            } else {
                Token::Lit(
                    parse_hex(t)
                        .map_err(|_| err(Error::new("not a hex literal, {field}, @len/@checksum or text:...")))?,
                )
            };
            tokens.push(token);
        }
        if tokens.is_empty() {
            return Err(Error::new("`bytes` is empty"));
        }
        Ok(Frame { tokens })
    }

    pub fn render(&self, ctx: &Ctx) -> Result<Vec<u8>, Error> {
        let mut segs: Vec<Vec<u8>> = Vec::with_capacity(self.tokens.len());
        for t in &self.tokens {
            segs.push(match t {
                Token::Lit(b) => b.clone(),
                Token::Field { name, enc } => {
                    let v = ctx.get(name).ok_or_else(|| Error::new(format!("field `{name}` has no value")))?;
                    encode(v, enc).map_err(|e| Error::new(format!("{{{name}}}: {e}")))?
                }
                Token::Len { enc: LenEnc::Bin { bytes, .. }, .. } => vec![0; *bytes],
                Token::Len { .. } => Vec::new(),
                Token::Check { algo, out, .. } => match out {
                    CheckOut::Bin { .. } => vec![0; algo.width()],
                    CheckOut::Hex { .. } => vec![b'0'; algo.width() * 2],
                },
            });
        }
        // Lengths last-to-first so a variable-width ASCII length sees its tail already final.
        for i in (0..self.tokens.len()).rev() {
            if let Token::Len { enc, range } = &self.tokens[i] {
                let (start, end) = match range {
                    Some(r) => r.resolve(&segs)?,
                    None => (offset(&segs, i + 1), total(&segs)),
                };
                let n = (end - start) as u64;
                segs[i] = match enc {
                    LenEnc::Bin { bytes, little } => int_bytes(n as i64, *bytes, false, *little)
                        .map_err(|_| Error::new(format!("length {n} does not fit in {bytes} byte(s)")))?,
                    LenEnc::Ascii => n.to_string().into_bytes(),
                    LenEnc::Hex => format!("{n:02X}").into_bytes(),
                };
            }
        }
        for i in 0..self.tokens.len() {
            if let Token::Check { algo, out, range } = &self.tokens[i] {
                let (start, end) = match range {
                    Some(r) => r.resolve_before(&segs, i)?,
                    None => (0, offset(&segs, i)),
                };
                let flat: Vec<u8> = segs.concat();
                let sum = algo.compute(&flat[start..end]);
                let w = algo.width();
                segs[i] = match out {
                    CheckOut::Bin { little } => {
                        let be = sum.to_be_bytes();
                        let mut b = be[4 - w..].to_vec();
                        if *little {
                            b.reverse();
                        }
                        b
                    }
                    CheckOut::Hex { upper: true } => format!("{sum:0width$X}", width = w * 2).into_bytes(),
                    CheckOut::Hex { upper: false } => format!("{sum:0width$x}", width = w * 2).into_bytes(),
                };
            }
        }
        Ok(segs.concat())
    }
}

fn offset(segs: &[Vec<u8>], idx: usize) -> usize {
    segs[..idx].iter().map(Vec::len).sum()
}

fn total(segs: &[Vec<u8>]) -> usize {
    segs.iter().map(Vec::len).sum()
}

impl Span {
    fn parse(s: &str) -> Result<Span, Error> {
        let bad = || Error::new(format!("invalid range `({s})`, expected e.g. `(1..)` or `(1..-2)`"));
        let (a, b) = s.split_once("..").ok_or_else(bad)?;
        let start = if a.trim().is_empty() { 0 } else { a.trim().parse().map_err(|_| bad())? };
        let end = if b.trim().is_empty() { None } else { Some(b.trim().parse().map_err(|_| bad())?) };
        Ok(Span { start, end })
    }

    fn end_at(&self, len: usize, open: usize) -> usize {
        match self.end {
            None => open,
            Some(e) if e < 0 => len.saturating_sub(e.unsigned_abs()),
            Some(e) => e as usize,
        }
    }

    fn resolve(&self, segs: &[Vec<u8>]) -> Result<(usize, usize), Error> {
        let len = total(segs);
        self.checked(self.start, self.end_at(len, len), len)
    }

    /// For checksums a negative end counts back from the checksum itself:
    /// `*{@xor8(1..-1)}` covers byte 1 up to (not including) the `*`.
    fn resolve_before(&self, segs: &[Vec<u8>], idx: usize) -> Result<(usize, usize), Error> {
        let here = offset(segs, idx);
        self.checked(self.start, self.end_at(here, here), total(segs))
    }

    fn checked(&self, start: usize, end: usize, len: usize) -> Result<(usize, usize), Error> {
        if start > end || end > len {
            return Err(Error::new(format!("range {start}..{end} is outside the {len}-byte frame")));
        }
        Ok((start, end))
    }
}

fn check_known(name: &str, known: &HashSet<String>) -> Result<(), Error> {
    let name = name.trim();
    if known.contains(name) {
        Ok(())
    } else {
        let mut k: Vec<_> = known.iter().map(String::as_str).collect();
        k.sort();
        Err(Error::new(format!(
            "unknown field `{name}` (known: {})",
            if k.is_empty() { "none".into() } else { k.join(", ") }
        )))
    }
}

fn parse_field(inner: &str, known: &HashSet<String>) -> Result<Token, Error> {
    let mut parts = inner.splitn(3, ':');
    let name = parts.next().unwrap_or("").trim().to_string();
    check_known(&name, known)?;
    let enc_name = parts.next().unwrap_or("ascii");
    let arg = parts.next();
    let int = |bytes, signed, little| Enc::Int { bytes, signed, little };
    let enc = match enc_name {
        "ascii" => Enc::Ascii(Spec::parse(arg.unwrap_or(""))?),
        "hex" => Enc::Hex,
        "u8" => int(1, false, false),
        "i8" => int(1, true, false),
        "u16be" => int(2, false, false),
        "u16le" => int(2, false, true),
        "i16be" => int(2, true, false),
        "i16le" => int(2, true, true),
        "u32be" => int(4, false, false),
        "u32le" => int(4, false, true),
        "i32be" => int(4, true, false),
        "i32le" => int(4, true, true),
        "f32be" => Enc::F32 { little: false },
        "f32le" => Enc::F32 { little: true },
        "bcd" => Enc::Bcd(arg.map(|a| a.parse().map_err(|_| Error::new("bcd width must be a number"))).transpose()?),
        // `{name:+08.2}` is shorthand for ascii with a format spec.
        other => Enc::Ascii(Spec::parse(other).map_err(|_| {
            Error::new(format!(
                "unknown encoding `{other}` (ascii, hex, u8, u16be/le, i16be/le, u32be/le, i32be/le, f32be/le, bcd)"
            ))
        })?),
    };
    if arg.is_some() && !matches!(enc_name, "ascii" | "bcd") {
        return Err(Error::new(format!("encoding `{enc_name}` takes no extra argument")));
    }
    Ok(Token::Field { name, enc })
}

fn parse_special(s: &str, text: bool) -> Result<Token, Error> {
    let name_end = s.find(['(', ':']).unwrap_or(s.len());
    let name = &s[..name_end];
    let mut rest = &s[name_end..];
    let mut range = None;
    if let Some(r) = rest.strip_prefix('(') {
        let close = r.find(')').ok_or_else(|| Error::new("unclosed `(`"))?;
        range = Some(Span::parse(&r[..close])?);
        rest = &r[close + 1..];
    }
    let opt = match rest.strip_prefix(':') {
        Some(o) => Some(o),
        None if rest.is_empty() => None,
        None => return Err(Error::new(format!("unexpected `{rest}`"))),
    };
    if name == "len" {
        let enc = match opt {
            None if text => LenEnc::Ascii,
            None | Some("u8") => LenEnc::Bin { bytes: 1, little: false },
            Some("u16be") => LenEnc::Bin { bytes: 2, little: false },
            Some("u16le") => LenEnc::Bin { bytes: 2, little: true },
            Some("u32be") => LenEnc::Bin { bytes: 4, little: false },
            Some("u32le") => LenEnc::Bin { bytes: 4, little: true },
            Some("ascii") => LenEnc::Ascii,
            Some("hex") => LenEnc::Hex,
            Some(o) => {
                return Err(Error::new(format!(
                    "unknown length encoding `{o}` (u8, u16be, u16le, u32be, u32le, ascii, hex)"
                )));
            }
        };
        return Ok(Token::Len { enc, range });
    }
    let algo = Algo::from_name(name).ok_or_else(|| {
        let names: Vec<_> = Algo::ALL.iter().map(|(n, _)| *n).collect();
        Error::new(format!("unknown `@{name}` (len, {})", names.join(", ")))
    })?;
    let out = match opt {
        None if text => CheckOut::Hex { upper: true },
        None => CheckOut::Bin { little: algo.default_little_endian() },
        Some("le") => CheckOut::Bin { little: true },
        Some("be") => CheckOut::Bin { little: false },
        Some("hex") => CheckOut::Hex { upper: true },
        Some("hexl") => CheckOut::Hex { upper: false },
        Some(o) => return Err(Error::new(format!("unknown checksum output `{o}` (le, be, hex, hexl)"))),
    };
    Ok(Token::Check { algo, out, range })
}

fn encode(v: &Value, enc: &Enc) -> Result<Vec<u8>, Error> {
    match enc {
        Enc::Ascii(spec) => Ok(spec.format(v)?.into_bytes()),
        Enc::Hex => {
            let s: String = v.to_string().chars().filter(|c| !c.is_whitespace() && *c != ':' && *c != '-').collect();
            let s = s.strip_prefix("0x").unwrap_or(&s);
            let padded = if s.len() % 2 == 1 { format!("0{s}") } else { s.to_string() };
            parse_hex(&padded)
        }
        Enc::Int { bytes, signed, little } => {
            let n = v.as_i64().ok_or_else(|| Error::new(format!("`{v}` is not an integer")))?;
            int_bytes(n, *bytes, *signed, *little)
        }
        Enc::F32 { little } => {
            let x = v.as_f64().ok_or_else(|| Error::new(format!("`{v}` is not a number")))? as f32;
            Ok(if *little { x.to_le_bytes().to_vec() } else { x.to_be_bytes().to_vec() })
        }
        Enc::Bcd(width) => {
            let n = v
                .as_i64()
                .filter(|n| *n >= 0)
                .ok_or_else(|| Error::new(format!("`{v}` is not a non-negative integer")))?;
            let mut digits = n.to_string();
            if let Some(w) = width {
                if digits.len() > w * 2 {
                    return Err(Error::new(format!("{n} does not fit in {w} BCD byte(s)")));
                }
                digits = format!("{digits:0>len$}", len = w * 2);
            } else if digits.len() % 2 == 1 {
                digits.insert(0, '0');
            }
            parse_hex(&digits)
        }
    }
}

fn int_bytes(n: i64, bytes: usize, signed: bool, little: bool) -> Result<Vec<u8>, Error> {
    let bits = bytes as u32 * 8;
    let fits = if signed {
        let lim = 1i64 << (bits - 1);
        (-lim..lim).contains(&n)
    } else {
        n >= 0 && (bits >= 63 || n < (1i64 << bits))
    };
    if !fits {
        return Err(Error::new(format!("{n} does not fit in {}{bits}", if signed { "i" } else { "u" })));
    }
    let be = n.to_be_bytes();
    let mut out = be[8 - bytes..].to_vec();
    if little {
        out.reverse();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn ctx(pairs: &[(&str, Value)]) -> Ctx {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn text_frame() {
        let f = Frame::text("{s},GS,{w:+08.2}kg\r\n{{x}}", &known(&["s", "w"])).unwrap();
        let out = f.render(&ctx(&[("s", Value::Str("ST".into())), ("w", Value::Float(12.5))])).unwrap();
        assert_eq!(out, b"ST,GS,+0012.50kg\r\n{x}");
    }

    #[test]
    fn text_unknown_field() {
        let e = Frame::text("{nope}", &known(&["a"])).unwrap_err().to_string();
        assert!(e.contains("unknown field `nope`"), "{e}");
    }

    #[test]
    fn nmea_checksum_in_text() {
        let f = Frame::text("$GPGLL,5300.97914,N,00259.98174,E,125926,A*{@xor8(1..-1)}\r\n", &known(&[])).unwrap();
        assert_eq!(f.render(&Ctx::new()).unwrap(), b"$GPGLL,5300.97914,N,00259.98174,E,125926,A*28\r\n");
    }

    /// Frame layout of a HW-VX6330K in active mode: Len Adr Cmd Status EPC CRC16(LE).
    #[test]
    fn uhf_reader_frame() {
        let items: Vec<String> =
            ["@len:u8", "00 EE 00", "{epc:hex}", "@crc16_mcrf4xx:le"].iter().map(|s| s.to_string()).collect();
        let f = Frame::bytes(&items, &known(&["epc"])).unwrap();
        let out = f.render(&ctx(&[("epc", Value::Str("E2000017221101441890ABCD".into()))])).unwrap();
        assert_eq!(out.len(), 18);
        assert_eq!(out[0], 17);
        assert_eq!(&out[1..4], &[0x00, 0xEE, 0x00]);
        assert_eq!(&out[4..16], &parse_hex("E2000017221101441890ABCD").unwrap()[..]);
        let crc = Algo::Crc16Mcrf4xx.compute(&out[..16]);
        assert_eq!(out[16..], [(crc & 0xFF) as u8, (crc >> 8) as u8]);
    }

    #[test]
    fn modbus_response() {
        // 01 03 02 00 2A + CRC: the classic "read 1 holding register = 42" answer.
        let items: Vec<String> =
            ["01 03", "@len(3..-2):u8", "{v:u16be}", "@crc16_modbus"].iter().map(|s| s.to_string()).collect();
        let f = Frame::bytes(&items, &known(&["v"])).unwrap();
        let out = f.render(&ctx(&[("v", Value::Int(42))])).unwrap();
        assert_eq!(&out[..5], &[0x01, 0x03, 0x02, 0x00, 0x2A]);
        let crc = Algo::Crc16Modbus.compute(&out[..5]);
        assert_eq!(out[5..], [(crc & 0xFF) as u8, (crc >> 8) as u8]);
    }

    #[test]
    fn encodings() {
        let k = known(&["n"]);
        let r = |tok: &str, v: Value| Frame::bytes(&[tok.to_string()], &k).unwrap().render(&ctx(&[("n", v)]));
        assert_eq!(r("{n:u16le}", Value::Int(0x1234)).unwrap(), vec![0x34, 0x12]);
        assert_eq!(r("{n:i16be}", Value::Int(-2)).unwrap(), vec![0xFF, 0xFE]);
        assert_eq!(r("{n:bcd:3}", Value::Int(1234)).unwrap(), vec![0x00, 0x12, 0x34]);
        assert_eq!(r("{n:hex}", Value::Str("abc".into())).unwrap(), vec![0x0A, 0xBC]);
        assert_eq!(r("{n:05}", Value::Int(7)).unwrap(), b"00007");
        assert_eq!(r("{n:f32be}", Value::Float(1.0)).unwrap(), vec![0x3F, 0x80, 0, 0]);
        assert!(r("{n:u8}", Value::Int(300)).is_err());
        assert!(Frame::bytes(&["{n:u16be:3}".to_string()], &k).is_err());
        assert!(Frame::bytes(&["@crc99".to_string()], &k).is_err());
        assert!(Frame::bytes(&["ZZ".to_string()], &k).is_err());
    }

    #[test]
    fn ascii_hex_checksum_and_text_literal() {
        let items: Vec<String> = ["02", "text:ABC", "@sum8(1..):hex", "03"].iter().map(|s| s.to_string()).collect();
        let out = Frame::bytes(&items, &known(&[])).unwrap().render(&Ctx::new()).unwrap();
        // 0x41+0x42+0x43 = 0xC6
        assert_eq!(out, [&[0x02][..], b"ABC", b"C6", &[0x03]].concat());
    }
}

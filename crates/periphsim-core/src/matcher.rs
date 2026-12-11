//! Patterns for reply rules, matched against bytes received from a peer.

use crate::Error;

#[derive(Clone, Debug)]
pub enum Pattern {
    Any,
    Bytes(Vec<u8>),
    Regex(regex::bytes::Regex),
}

impl Pattern {
    pub fn parse(s: &str) -> Result<Pattern, Error> {
        if s == "any" {
            return Ok(Pattern::Any);
        }
        if let Some(h) = s.strip_prefix("hex:") {
            return parse_hex(h).map(Pattern::Bytes);
        }
        if let Some(r) = s.strip_prefix("regex:") {
            return regex::bytes::Regex::new(r).map(Pattern::Regex).map_err(|e| Error::new(format!("bad regex: {e}")));
        }
        let t = s.strip_prefix("text:").unwrap_or(s);
        if t.is_empty() {
            return Err(Error::new("empty match pattern (use `any` to match everything)"));
        }
        Ok(Pattern::Bytes(t.as_bytes().to_vec()))
    }

    /// Returns the end offset of the first match in `buf`.
    pub fn find(&self, buf: &[u8]) -> Option<usize> {
        match self {
            Pattern::Any => (!buf.is_empty()).then_some(buf.len()),
            Pattern::Bytes(p) => buf.windows(p.len()).position(|w| w == p.as_slice()).map(|i| i + p.len()),
            Pattern::Regex(r) => r.find(buf).map(|m| m.end()),
        }
    }
}

/// Parses `"A0 1F"`, `"a01f"`, `"0xA0 0x1F"`, `"A0-1F"` or `"A0:1F"` into bytes.
pub fn parse_hex(s: &str) -> Result<Vec<u8>, Error> {
    let mut digits = String::new();
    for tok in s.split(|c: char| c.is_whitespace() || c == ',' || c == '-' || c == ':') {
        let tok = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")).unwrap_or(tok);
        digits.push_str(tok);
    }
    if digits.is_empty() || !digits.len().is_multiple_of(2) || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::new(format!("invalid hex `{s}`")));
    }
    Ok((0..digits.len()).step_by(2).map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap()).collect())
}

pub fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&format!("{b:02X}"));
    }
    s
}

/// Printable view of bytes: `ST,GS,+0001.50kg\r\n`, non-printables as `\xNN`.
pub fn to_ascii(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len());
    for b in bytes {
        match b {
            b'\r' => s.push_str("\\r"),
            b'\n' => s.push_str("\\n"),
            b'\t' => s.push_str("\\t"),
            b'\\' => s.push_str("\\\\"),
            0x20..=0x7e => s.push(*b as char),
            _ => s.push_str(&format!("\\x{b:02X}")),
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_forms() {
        assert_eq!(parse_hex("A0 1f").unwrap(), vec![0xA0, 0x1F]);
        assert_eq!(parse_hex("0xA0 0x1F").unwrap(), vec![0xA0, 0x1F]);
        assert_eq!(parse_hex("a0:1f").unwrap(), vec![0xA0, 0x1F]);
        assert!(parse_hex("A").is_err());
        assert!(parse_hex("zz").is_err());
    }

    #[test]
    fn matching() {
        assert_eq!(Pattern::parse("P\r\n").unwrap().find(b"xxP\r\nyy"), Some(5));
        assert_eq!(Pattern::parse("hex:01 03").unwrap().find(&[0, 1, 3]), Some(3));
        assert_eq!(Pattern::parse("regex:R\\d+").unwrap().find(b"aR12b"), Some(4));
        assert_eq!(Pattern::parse("any").unwrap().find(b"z"), Some(1));
        assert_eq!(Pattern::parse("Q").unwrap().find(b"P"), None);
    }

    #[test]
    fn ascii_view() {
        assert_eq!(to_ascii(b"ST\r\n\x02"), "ST\\r\\n\\x02");
    }
}

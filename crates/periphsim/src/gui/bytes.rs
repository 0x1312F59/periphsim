//! Editable model of a binary message: the token strings of `[frames.x] bytes = [...]`
//! as typed parts, so the user fills in forms instead of writing tokens.

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Fixed bytes, as hex.
    Hex(String),
    /// Fixed ASCII text (stored unescaped).
    Text(String),
    /// A field value. `enc` is an encoding name; `arg` the ASCII format spec or BCD width.
    Field { name: String, enc: String, arg: String },
    /// Computed length. `range` is empty (= rest of the message) or `a..b`.
    Len { enc: String, range: String },
    /// Computed checksum. `out` empty = protocol default.
    Check { algo: String, out: String, range: String },
}

pub const KINDS: &[(&str, &str)] = &[
    ("hex", "Fixed bytes (hex)"),
    ("text", "Fixed text"),
    ("field", "Field value"),
    ("len", "Length"),
    ("check", "Checksum"),
];

pub const FIELD_ENCODINGS: &[(&str, &str)] = &[
    ("ascii", "Text (ASCII)"),
    ("hex", "Hex string as bytes"),
    ("u8", "Unsigned 8-bit"),
    ("u16be", "Unsigned 16-bit, big endian"),
    ("u16le", "Unsigned 16-bit, little endian"),
    ("u32be", "Unsigned 32-bit, big endian"),
    ("u32le", "Unsigned 32-bit, little endian"),
    ("i8", "Signed 8-bit"),
    ("i16be", "Signed 16-bit, big endian"),
    ("i16le", "Signed 16-bit, little endian"),
    ("i32be", "Signed 32-bit, big endian"),
    ("i32le", "Signed 32-bit, little endian"),
    ("f32be", "Float 32-bit, big endian"),
    ("f32le", "Float 32-bit, little endian"),
    ("bcd", "Packed BCD"),
];

pub const LEN_ENCODINGS: &[(&str, &str)] = &[
    ("u8", "1 byte"),
    ("u16be", "2 bytes, big endian"),
    ("u16le", "2 bytes, little endian"),
    ("u32be", "4 bytes, big endian"),
    ("u32le", "4 bytes, little endian"),
    ("ascii", "ASCII digits"),
    ("hex", "ASCII hex (2 chars)"),
];

pub const CHECKSUMS: &[(&str, &str)] = &[
    ("sum8", "Sum, 8-bit"),
    ("xor8", "XOR, 8-bit"),
    ("lrc8", "LRC, 8-bit"),
    ("crc16_modbus", "CRC-16 Modbus"),
    ("crc16_mcrf4xx", "CRC-16/MCRF4XX"),
    ("crc16_ccitt", "CRC-16 CCITT-FALSE"),
    ("crc16_xmodem", "CRC-16 XMODEM"),
    ("crc32", "CRC-32"),
];

pub const CHECK_OUTPUTS: &[(&str, &str)] = &[
    ("", "Binary (default order)"),
    ("le", "Binary, LSB first"),
    ("be", "Binary, MSB first"),
    ("hex", "Hex digits (ABC)"),
    ("hexl", "Hex digits (abc)"),
];

impl Part {
    pub fn kind(&self) -> &'static str {
        match self {
            Part::Hex(_) => "hex",
            Part::Text(_) => "text",
            Part::Field { .. } => "field",
            Part::Len { .. } => "len",
            Part::Check { .. } => "check",
        }
    }

    pub fn new_of_kind(kind: &str, first_field: Option<&str>) -> Part {
        match kind {
            "text" => Part::Text(String::new()),
            "field" => Part::Field { name: first_field.unwrap_or("").into(), enc: "ascii".into(), arg: String::new() },
            "len" => Part::Len { enc: "u8".into(), range: String::new() },
            "check" => Part::Check { algo: "xor8".into(), out: String::new(), range: String::new() },
            _ => Part::Hex("00".into()),
        }
    }

    pub fn parse(token: &str) -> Part {
        if let Some(t) = token.strip_prefix("text:") {
            return Part::Text(t.to_string());
        }
        let t = token.trim();
        let inner = t.strip_prefix('{').and_then(|r| r.strip_suffix('}'));
        if let Some(inner) = inner
            && !inner.starts_with('@')
        {
            let mut it = inner.splitn(3, ':');
            let name = it.next().unwrap_or("").trim().to_string();
            let enc = it.next().unwrap_or("ascii").to_string();
            let arg = it.next().unwrap_or("").to_string();
            // `{name:+08.2}` is ascii with a format spec.
            if !FIELD_ENCODINGS.iter().any(|(e, _)| *e == enc) {
                return Part::Field { name, enc: "ascii".into(), arg: enc };
            }
            return Part::Field { name, enc, arg };
        }
        let special = inner.and_then(|i| i.strip_prefix('@')).or_else(|| t.strip_prefix('@'));
        if let Some(s) = special {
            let name_end = s.find(['(', ':']).unwrap_or(s.len());
            let name = &s[..name_end];
            let mut rest = &s[name_end..];
            let mut range = String::new();
            if let Some(r) = rest.strip_prefix('(')
                && let Some(close) = r.find(')')
            {
                range = r[..close].to_string();
                rest = &r[close + 1..];
            }
            let opt = rest.strip_prefix(':').unwrap_or("").to_string();
            return if name == "len" {
                Part::Len { enc: if opt.is_empty() { "u8".into() } else { opt }, range }
            } else {
                Part::Check { algo: name.to_string(), out: opt, range }
            };
        }
        Part::Hex(t.to_string())
    }

    pub fn token(&self) -> String {
        let range = |r: &str| if r.trim().is_empty() { String::new() } else { format!("({})", r.trim()) };
        match self {
            Part::Hex(h) => h.clone(),
            Part::Text(t) => format!("text:{t}"),
            Part::Field { name, enc, arg } => match (enc.as_str(), arg.is_empty()) {
                ("ascii", true) => format!("{{{name}}}"),
                (_, true) => format!("{{{name}:{enc}}}"),
                _ => format!("{{{name}:{enc}:{arg}}}"),
            },
            Part::Len { enc, range: r } => format!("@len{}:{enc}", range(r)),
            Part::Check { algo, out, range: r } => {
                if out.is_empty() {
                    format!("@{algo}{}", range(r))
                } else {
                    format!("@{algo}{}:{out}", range(r))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_round_trip() {
        for tok in [
            "@len:u8",
            "00 EE 00",
            "{epc:hex}",
            "@crc16_mcrf4xx:le",
            "@len(3..-2):u8",
            "{temp:u16be}",
            "@crc16_modbus",
            "text:OK\r\n",
            "{w}",
            "{w:ascii:+08.2}",
            "{n:bcd:3}",
            "@xor8(1..):hex",
        ] {
            assert_eq!(Part::parse(tok).token(), tok, "{tok}");
        }
        assert_eq!(
            Part::parse("{w:+08.2}"),
            Part::Field { name: "w".into(), enc: "ascii".into(), arg: "+08.2".into() }
        );
    }
}

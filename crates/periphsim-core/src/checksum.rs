//! Checksums commonly found in peripheral protocols.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algo {
    /// 8-bit wrapping sum.
    Sum8,
    /// 8-bit XOR (NMEA, many scale indicators).
    Xor8,
    /// Two's complement of the 8-bit sum (Modbus ASCII LRC).
    Lrc8,
    /// CRC-16/MODBUS (poly 0x8005 reflected, init 0xFFFF).
    Crc16Modbus,
    /// CRC-16/MCRF4XX (poly 0x1021 reflected, init 0xFFFF): common in UHF RFID readers.
    Crc16Mcrf4xx,
    /// CRC-16/CCITT-FALSE (poly 0x1021, init 0xFFFF).
    Crc16Ccitt,
    /// CRC-16/XMODEM (poly 0x1021, init 0x0000).
    Crc16Xmodem,
    /// CRC-32/ISO-HDLC (zip, ethernet).
    Crc32,
}

impl Algo {
    pub const ALL: &[(&str, Algo)] = &[
        ("sum8", Algo::Sum8),
        ("xor8", Algo::Xor8),
        ("lrc8", Algo::Lrc8),
        ("crc16_modbus", Algo::Crc16Modbus),
        ("crc16_mcrf4xx", Algo::Crc16Mcrf4xx),
        ("crc16_ccitt", Algo::Crc16Ccitt),
        ("crc16_xmodem", Algo::Crc16Xmodem),
        ("crc32", Algo::Crc32),
    ];

    pub fn from_name(name: &str) -> Option<Algo> {
        Self::ALL.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)
    }

    pub fn width(self) -> usize {
        match self {
            Algo::Sum8 | Algo::Xor8 | Algo::Lrc8 => 1,
            Algo::Crc32 => 4,
            _ => 2,
        }
    }

    /// Byte order used when the profile does not say `:le` / `:be`.
    pub fn default_little_endian(self) -> bool {
        matches!(self, Algo::Crc16Modbus | Algo::Crc16Mcrf4xx)
    }

    pub fn compute(self, data: &[u8]) -> u32 {
        match self {
            Algo::Sum8 => data.iter().fold(0u8, |a, b| a.wrapping_add(*b)) as u32,
            Algo::Xor8 => data.iter().fold(0u8, |a, b| a ^ b) as u32,
            Algo::Lrc8 => (data.iter().fold(0u8, |a, b| a.wrapping_add(*b))).wrapping_neg() as u32,
            Algo::Crc16Modbus => crc16_reflected(data, 0xA001, 0xFFFF) as u32,
            Algo::Crc16Mcrf4xx => crc16_reflected(data, 0x8408, 0xFFFF) as u32,
            Algo::Crc16Ccitt => crc16_msb(data, 0x1021, 0xFFFF) as u32,
            Algo::Crc16Xmodem => crc16_msb(data, 0x1021, 0x0000) as u32,
            Algo::Crc32 => {
                let mut crc = 0xFFFF_FFFFu32;
                for b in data {
                    crc ^= *b as u32;
                    for _ in 0..8 {
                        crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                    }
                }
                !crc
            }
        }
    }
}

fn crc16_reflected(data: &[u8], poly: u16, init: u16) -> u16 {
    let mut crc = init;
    for b in data {
        crc ^= *b as u16;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ poly } else { crc >> 1 };
        }
    }
    crc
}

fn crc16_msb(data: &[u8], poly: u16, init: u16) -> u16 {
    let mut crc = init;
    for b in data {
        crc ^= (*b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ poly } else { crc << 1 };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    // Standard check values over the ASCII string "123456789".
    #[test]
    fn check_values() {
        let d = b"123456789";
        assert_eq!(Algo::Crc16Modbus.compute(d), 0x4B37);
        assert_eq!(Algo::Crc16Mcrf4xx.compute(d), 0x6F91);
        assert_eq!(Algo::Crc16Ccitt.compute(d), 0x29B1);
        assert_eq!(Algo::Crc16Xmodem.compute(d), 0x31C3);
        assert_eq!(Algo::Crc32.compute(d), 0xCBF4_3926);
        assert_eq!(Algo::Sum8.compute(d), 0xDD);
        assert_eq!(Algo::Xor8.compute(d), 0x31);
        assert_eq!(Algo::Lrc8.compute(d), 0x23);
    }

    #[test]
    fn nmea_xor() {
        let s = b"GPGLL,5300.97914,N,00259.98174,E,125926,A";
        assert_eq!(Algo::Xor8.compute(s), 0x28);
    }
}

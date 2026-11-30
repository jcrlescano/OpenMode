//! EDID base blocks (VESA E-EDID 1.3/1.4): the monitor's maker, product,
//! serial and name. Only the first 128-byte block is read.

/// What a monitor says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edid {
    /// Three-letter PNP id, e.g. `GSM` (LG) or `MSI`.
    pub maker: String,
    pub product: u16,
    /// The numeric serial, if the monitor sets one (0 means none).
    pub serial: Option<u32>,
    /// The serial-number text descriptor (tag 0xFF), if any.
    pub serial_text: Option<String>,
    /// The monitor name descriptor (tag 0xFC), if any.
    pub name: Option<String>,
    pub week: u8,
    /// Year of manufacture (or model year when `week` is 0xFF).
    pub year: u16,
}

/// Why a blob isn't a usable EDID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdidError {
    Short(usize),
    BadHeader,
    BadChecksum,
}

impl std::fmt::Display for EdidError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Short(n) => write!(f, "EDID is {n} bytes, want at least 128"),
            Self::BadHeader => f.write_str("EDID header is wrong"),
            Self::BadChecksum => f.write_str("EDID checksum is wrong"),
        }
    }
}

const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];

impl Edid {
    pub fn parse(bytes: &[u8]) -> Result<Self, EdidError> {
        let b: &[u8; 128] = bytes
            .get(..128)
            .and_then(|b| b.try_into().ok())
            .ok_or(EdidError::Short(bytes.len()))?;
        if b[..8] != HEADER {
            return Err(EdidError::BadHeader);
        }
        if b.iter().fold(0u8, |a, &x| a.wrapping_add(x)) != 0 {
            return Err(EdidError::BadChecksum);
        }
        let m = u16::from_be_bytes([b[8], b[9]]);
        let letter = |shift: u16| char::from(b'@' + ((m >> shift) & 0x1F) as u8);
        let maker: String = [letter(10), letter(5), letter(0)].into_iter().collect();
        let serial = u32::from_le_bytes([b[12], b[13], b[14], b[15]]);
        let mut e = Self {
            maker,
            product: u16::from_le_bytes([b[10], b[11]]),
            serial: (serial != 0).then_some(serial),
            serial_text: None,
            name: None,
            week: b[16],
            year: 1990 + u16::from(b[17]),
        };
        for d in b[54..126].chunks_exact(18) {
            // Display descriptors start with three zero bytes; timings don't.
            if d[..3] != [0, 0, 0] {
                continue;
            }
            let text = || descriptor_text(&d[5..18]);
            match d[3] {
                0xFC => e.name = text(),
                0xFF => e.serial_text = text(),
                _ => {}
            }
        }
        Ok(e)
    }

    /// The id Windows uses for this model, e.g. `GSM5C8C`.
    pub fn pnp_id(&self) -> String {
        format!("{}{:04X}", self.maker, self.product)
    }
}

/// Descriptor text: up to 13 bytes, ended by a line feed, padded with spaces.
fn descriptor_text(raw: &[u8]) -> Option<String> {
    let end = raw.iter().position(|&c| c == 0x0A).unwrap_or(raw.len());
    let s: String = raw[..end]
        .iter()
        .map(|&c| {
            if c.is_ascii_graphic() || c == b' ' {
                char::from(c)
            } else {
                '?'
            }
        })
        .collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up EDID: maker `ABC`, product 0x1234, serial 7, name and serial text.
    fn sample() -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[..8].copy_from_slice(&HEADER);
        // A=1, B=2, C=3: 0 00001 00010 00011
        b[8..10].copy_from_slice(&0b0000_0100_0100_0011u16.to_be_bytes());
        b[10..12].copy_from_slice(&0x1234u16.to_le_bytes());
        b[12..16].copy_from_slice(&7u32.to_le_bytes());
        b[16] = 10;
        b[17] = 33;
        // First descriptor: a timing (non-zero), then name, serial text.
        b[54] = 0x01;
        let name = [
            0, 0, 0, 0xFC, 0, b'T', b'E', b'S', b'T', b' ', b'M', b'O', b'N', 0x0A, b' ', b' ',
            b' ', b' ',
        ];
        b[72..90].copy_from_slice(&name);
        let sn = [
            0, 0, 0, 0xFF, 0, b'S', b'N', b'1', b'2', 0x0A, b' ', b' ', b' ', b' ', b' ', b' ',
            b' ', b' ',
        ];
        b[90..108].copy_from_slice(&sn);
        let sum = b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
        b[127] = 0u8.wrapping_sub(sum);
        b
    }

    #[test]
    fn parses_identity() {
        let e = Edid::parse(&sample()).unwrap();
        assert_eq!(e.maker, "ABC");
        assert_eq!(e.pnp_id(), "ABC1234");
        assert_eq!(e.serial, Some(7));
        assert_eq!(e.name.as_deref(), Some("TEST MON"));
        assert_eq!(e.serial_text.as_deref(), Some("SN12"));
        assert_eq!((e.week, e.year), (10, 2023));
    }

    #[test]
    fn rejects_broken_blobs() {
        let mut b = sample();
        assert_eq!(Edid::parse(&b[..100]), Err(EdidError::Short(100)));
        b[127] ^= 1;
        assert_eq!(Edid::parse(&b), Err(EdidError::BadChecksum));
        b[0] = 1;
        assert_eq!(Edid::parse(&b), Err(EdidError::BadHeader));
    }

    fn fixture(text: &str) -> Vec<u8> {
        text.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn parses_the_lg_ultragear() {
        let b = fixture(include_str!(
            "../../../tests/fixtures/display/lg-ultragear-gsm5c8c.edid.hex"
        ));
        assert_eq!(b.len(), 256, "base block plus one extension");
        let e = Edid::parse(&b).unwrap();
        assert_eq!(e.pnp_id(), "GSM5C8C");
        assert_eq!(e.name.as_deref(), Some("LG ULTRAGEAR"));
        assert_eq!(e.serial_text.as_deref(), Some("405NTFA14219"));
        assert_eq!(e.serial, Some(0x954B));
        assert_eq!((e.week, e.year), (5, 2024));
    }

    #[test]
    fn parses_the_msi_mag342cqr() {
        let b = fixture(include_str!(
            "../../../tests/fixtures/display/msi-mag342cqr-msi3db6.edid.hex"
        ));
        let e = Edid::parse(&b).unwrap();
        assert_eq!(e.pnp_id(), "MSI3DB6");
        assert_eq!(e.name.as_deref(), Some("MSI MAG342CQR"));
        assert_eq!(e.serial_text.as_deref(), Some("DB6H262301799"));
        assert_eq!(e.serial, None);
        assert_eq!((e.week, e.year), (13, 2022));
    }
}

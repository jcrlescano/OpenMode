//! Minimal HID report-descriptor walker: which report ids exist, in which
//! direction, and how long each report is. Enough to know what bytes an
//! interface accepts (`op desc`); not a full HID parser.

/// Direction of a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReportKind {
    Input,
    Output,
    Feature,
}

/// One report declared by the descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportInfo {
    pub kind: ReportKind,
    /// 0 when the collection uses no report ids.
    pub id: u8,
    /// Payload length in bytes, not counting the report-id byte.
    pub len: usize,
    /// Usage page in effect for the report's first main item.
    pub usage_page: u32,
}

/// Lists every (kind, id) report with its total length, in descriptor order.
pub fn reports(desc: &[u8]) -> Vec<ReportInfo> {
    let mut out: Vec<ReportInfo> = Vec::new();
    let mut bits: Vec<((ReportKind, u8), usize)> = Vec::new();
    let mut size: u32 = 0;
    let mut count: u32 = 0;
    let mut id: u8 = 0;
    let mut page: u32 = 0;
    // Global-item stack for Push/Pop.
    let mut stack: Vec<(u32, u32, u8, u32)> = Vec::new();

    let mut i = 0;
    while i < desc.len() {
        let prefix = desc[i];
        if prefix == 0xFE {
            // Long item: [0xFE, size, tag, data…]
            let n = desc.get(i + 1).copied().unwrap_or(0) as usize;
            i += 3 + n;
            continue;
        }
        let n = match prefix & 0x03 {
            3 => 4,
            s => s as usize,
        };
        let data = desc.get(i + 1..i + 1 + n).unwrap_or(&[]);
        let value = data
            .iter()
            .rev()
            .fold(0u32, |acc, &b| (acc << 8) | u32::from(b));
        match prefix & 0xFC {
            0x04 => page = value,                        // Usage Page
            0x74 => size = value,                        // Report Size
            0x94 => count = value,                       // Report Count
            0x84 => id = value as u8,                    // Report ID
            0xA4 => stack.push((size, count, id, page)), // Push
            0xB4 => {
                if let Some((s, c, r, p)) = stack.pop() {
                    (size, count, id, page) = (s, c, r, p);
                }
            }
            tag @ (0x80 | 0x90 | 0xB0) => {
                let kind = match tag {
                    0x80 => ReportKind::Input,
                    0x90 => ReportKind::Output,
                    _ => ReportKind::Feature,
                };
                let add = (size as usize) * (count as usize);
                match bits.iter_mut().find(|(k, _)| *k == (kind, id)) {
                    Some((_, b)) => *b += add,
                    None => {
                        bits.push(((kind, id), add));
                        out.push(ReportInfo {
                            kind,
                            id,
                            len: 0,
                            usage_page: page,
                        });
                    }
                }
            }
            _ => {}
        }
        i += 1 + n;
    }
    for r in &mut out {
        let b = bits
            .iter()
            .find(|(k, _)| *k == (r.kind, r.id))
            .map_or(0, |(_, b)| *b);
        r.len = b.div_ceil(8);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_collection_with_two_ids() {
        // Usage Page (0xFF00), Usage (1), Collection (Application),
        //   Report ID (0x10), Report Size (8), Report Count (6), Usage (1), Input,
        //   Usage (1), Output,
        //   Report ID (0x11), Report Count (19), Usage (2), Input, Usage (2), Output,
        // End Collection
        let desc = [
            0x06, 0x00, 0xFF, 0x09, 0x01, 0xA1, 0x01, //
            0x85, 0x10, 0x75, 0x08, 0x95, 0x06, 0x09, 0x01, 0x81, 0x00, 0x09, 0x01, 0x91, 0x00,
            0x85, 0x11, 0x95, 0x13, 0x09, 0x02, 0x81, 0x00, 0x09, 0x02, 0x91, 0x00, //
            0xC0,
        ];
        let r = reports(&desc);
        assert_eq!(r.len(), 4);
        assert_eq!(
            r[0],
            ReportInfo {
                kind: ReportKind::Input,
                id: 0x10,
                len: 6,
                usage_page: 0xFF00
            }
        );
        assert_eq!(
            (r[1].kind, r[1].id, r[1].len),
            (ReportKind::Output, 0x10, 6)
        );
        assert_eq!(
            (r[3].kind, r[3].id, r[3].len),
            (ReportKind::Output, 0x11, 19)
        );
    }

    #[test]
    fn no_report_id_and_bit_fields() {
        // Report Size (1) x Count (3) + Size (5) x Count (1) = 1 byte input, id 0.
        let desc = [
            0x05, 0x01, 0x75, 0x01, 0x95, 0x03, 0x81, 0x02, 0x75, 0x05, 0x95, 0x01, 0x81, 0x03,
        ];
        let r = reports(&desc);
        assert_eq!(
            r,
            vec![ReportInfo {
                kind: ReportKind::Input,
                id: 0,
                len: 1,
                usage_page: 1
            }]
        );
    }

    #[test]
    fn captured_cloud_iii_s_descriptors() {
        let text = include_str!("../../../tests/fixtures/hyperx/cloud-iii-s-06be-descriptors.txt");
        let mut seen = Vec::new();
        for line in text
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        {
            let (collection, hex) = line.split_once(' ').unwrap();
            let bytes: Vec<u8> = hex
                .split_whitespace()
                .map(|b| u8::from_str_radix(b, 16).unwrap())
                .collect();
            for r in reports(&bytes) {
                seen.push((collection.to_owned(), r.kind, r.id, r.len + 1));
            }
        }
        let has = |c: &str, k, id, len| seen.contains(&(c.to_owned(), k, id, len));
        // The vendor control page: output 0x06, input 0x07, 62 bytes on the wire.
        assert!(has("FF13:0001", ReportKind::Output, 0x06, 62));
        assert!(has("FF13:0001", ReportKind::Input, 0x07, 62));
        assert!(has("FFC0:0202", ReportKind::Output, 0x09, 32));
        assert!(has("01C0:0001", ReportKind::Output, 0x0D, 64));
        assert!(has("170F:0202", ReportKind::Input, 0x1F, 8));
        assert_eq!(seen.len(), 10);
    }

    #[test]
    fn push_pop_and_truncated_input() {
        let desc = [
            0x75, 0x08, 0x95, 0x02, 0xA4, 0x95, 0x10, 0xB4, 0x81, 0x00, 0x95,
        ];
        let r = reports(&desc);
        assert_eq!(r[0].len, 2);
    }
}

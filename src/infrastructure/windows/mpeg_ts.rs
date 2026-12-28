use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

const PROBE_BYTES: usize = 4096;
const SYNC_BYTE: u8 = 0x47;

pub(crate) fn has_ts_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ts"))
}

/// Check for MPEG transport packets in the prefix of a regular file.
pub(crate) fn probe(path: &Path) -> io::Result<bool> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
    }
    let mut prefix = Vec::with_capacity(PROBE_BYTES);
    file.take(PROBE_BYTES as u64).read_to_end(&mut prefix)?;
    Ok(has_transport_packets(&prefix))
}

/// Returns false for TypeScript and unreadable files.
pub fn is_mpeg_ts_file(path: &Path) -> bool {
    probe(path).unwrap_or(false)
}

fn has_transport_packets(prefix: &[u8]) -> bool {
    // Repeated lines of source can put 'G' (0x47) and plausible header
    // bits at exactly the packet stride. A text-only prefix is not a stream.
    // The last UTF-8 character may straddle the probe boundary.
    if !prefix
        .iter()
        .any(|&b| b.is_ascii_control() && !b.is_ascii_whitespace())
        && std::str::from_utf8(prefix)
            .err()
            .is_none_or(|error| error.error_len().is_none())
    {
        return false;
    }
    // Standard, timestamp-prefixed (M2TS), and error-corrected TS packets.
    for (offset, &byte) in prefix.iter().enumerate() {
        if byte != SYNC_BYTE {
            continue;
        }
        if [188, 192, 204].into_iter().any(|stride| {
            (0..3).all(|packet| {
                let start = offset + packet * stride;
                prefix.get(start..start + 4).is_some_and(|header| {
                    // Adaptation field control 00 is reserved.
                    header[0] == SYNC_BYTE && header[3] & 0x30 != 0
                })
            })
        }) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_transport_packet_layouts_with_prefix_offsets() {
        for (stride, offset) in [(188, 0), (188, 256), (192, 4), (204, 0)] {
            let mut bytes = vec![0; stride * 3 + offset];
            for packet in bytes[offset..].chunks_exact_mut(stride) {
                packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
            }
            assert!(has_transport_packets(&bytes), "stride {stride}");
            assert!(!has_transport_packets(&bytes[..offset + stride * 2]));
        }
    }

    #[test]
    fn rejects_typescript_starting_with_the_sync_byte() {
        assert!(!has_transport_packets(b"Graph.draw();"));
        let mut bytes = vec![0; 188 * 3];
        for packet in bytes.as_chunks_mut::<188>().0 {
            packet[0] = SYNC_BYTE;
        }
        assert!(!has_transport_packets(&bytes));
    }

    #[test]
    fn repeated_typescript_lines_can_match_all_three_sync_headers() {
        for stride in [188, 192, 204] {
            let line = format!("{:width$}\n", "Graph.draw(); // café", width = stride - 2);
            assert_eq!(line.len(), stride);
            let mut source = line.repeat(4).into_bytes();
            source.push(0xc3);
            assert!(!has_transport_packets(&source));
        }
    }
}

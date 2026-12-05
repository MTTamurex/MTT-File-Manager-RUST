//! Directory security ids, persisted beside the binary snapshot so a service
//! restart does not re-read one MFT record per directory before the first
//! scoped request.
//!
//! Layout (`MTTSID01`), HMAC-authenticated like the snapshot:
//!   [Header]   — 40 bytes: magic, journal id, last USN, volume serial, count
//!   [Entries]  — count × 12 bytes (8-byte directory FRN + 4-byte security id)
//!   [HMAC-SHA256]
//!
//! The file is bound to one snapshot by (journal id, last USN, volume serial):
//! the USN replay after that checkpoint re-queues every directory whose
//! security changed. A file that does not match is ignored, so the ids are
//! read again in the background.

use std::io::{BufWriter, Write};
use std::path::PathBuf;

use super::super::integrity::{self, HMAC_OUTPUT_SIZE};
use super::{read_u32_le, read_u64_le, write_authenticated_chunk};
use crate::file_index::VolumeIndex;

const MAGIC: &[u8; 8] = b"MTTSID01";
const HEADER_SIZE: usize = 40;
const ENTRY_SIZE: usize = 12;

pub(super) fn path(drive_letter: char) -> PathBuf {
    super::super::data_dir().join(format!("security_ids_{drive_letter}.bin"))
}

fn header(index: &VolumeIndex, count: usize) -> [u8; HEADER_SIZE] {
    let mut header = [0u8; HEADER_SIZE];
    header[0..8].copy_from_slice(MAGIC);
    header[8..16].copy_from_slice(&index.journal_id.to_le_bytes());
    header[16..24].copy_from_slice(&index.last_usn.to_le_bytes());
    header[24..28].copy_from_slice(&index.volume_serial.to_le_bytes());
    header[32..40].copy_from_slice(&(count as u64).to_le_bytes());
    header
}

/// Write the ids of `index`, which was just saved as a snapshot.
pub(super) fn save(index: &VolumeIndex) -> Result<(), String> {
    let path = path(index.drive_letter);
    let tmp_path = path.with_extension("bin.tmp");
    let key = integrity::machine_key().map_err(|e| format!("HMAC key unavailable: {e}"))?;
    let mut hmac = integrity::HmacSha256::new(&key).map_err(|e| format!("HMAC init: {e}"))?;
    let mut entries: Vec<(u64, u32)> = index
        .dir_security_ids
        .iter()
        .map(|(&frn, &id)| (frn, id))
        .collect();
    entries.sort_unstable();

    let file =
        std::fs::File::create(&tmp_path).map_err(|e| format!("create security id file: {e}"))?;
    let mut writer = BufWriter::new(file);
    write_authenticated_chunk(&mut writer, &mut hmac, &header(index, entries.len()))?;
    for (frn, id) in entries {
        let mut entry = [0u8; ENTRY_SIZE];
        entry[0..8].copy_from_slice(&frn.to_le_bytes());
        entry[8..12].copy_from_slice(&id.to_le_bytes());
        write_authenticated_chunk(&mut writer, &mut hmac, &entry)?;
    }
    let tag = hmac.finalize().map_err(|e| format!("HMAC compute: {e}"))?;
    writer
        .write_all(&tag)
        .map_err(|e| format!("write security id HMAC: {e}"))?;
    let file = writer
        .into_inner()
        .map_err(|e| format!("flush security id file: {e}"))?;
    file.sync_all()
        .map_err(|e| format!("sync security id file: {e}"))?;
    drop(file);
    std::fs::rename(&tmp_path, &path).map_err(|e| format!("rename security id file: {e}"))
}

/// Restore the ids saved with the snapshot `index` was loaded from. Returns
/// how many were restored; a missing, stale or invalid file restores none.
pub(super) fn restore(index: &mut VolumeIndex) -> Result<usize, String> {
    let path = path(index.drive_letter);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(format!("read security id file: {error}")),
    };
    if bytes.len() < HEADER_SIZE + HMAC_OUTPUT_SIZE || bytes[0..8] != *MAGIC {
        return Err("security id file has a bad header".to_string());
    }
    let (payload, stored_tag) = bytes.split_at(bytes.len() - HMAC_OUTPUT_SIZE);
    let key = integrity::machine_key().map_err(|e| format!("HMAC key unavailable: {e}"))?;
    let mut hmac = integrity::HmacSha256::new(&key).map_err(|e| format!("HMAC init: {e}"))?;
    hmac.update(payload)?;
    if !integrity::ct_eq(stored_tag, &hmac.finalize()?) {
        return Err("security id file failed HMAC verification".to_string());
    }

    let count = read_u64_le(payload, 32, "security id count")? as usize;
    if Some(payload.len()) != count.checked_mul(ENTRY_SIZE).map(|n| n + HEADER_SIZE) {
        return Err("security id file size does not match its count".to_string());
    }
    if payload[..HEADER_SIZE] != header(index, count) {
        // Saved with another snapshot (or a failed save after a newer one).
        return Ok(0);
    }

    let mut restored = 0;
    for entry in payload[HEADER_SIZE..].as_chunks::<ENTRY_SIZE>().0 {
        let frn = read_u64_le(entry, 0, "security id frn")?;
        let id = read_u32_le(entry, 8, "security id")?;
        if index
            .records
            .get(&frn)
            .is_some_and(|record| record.is_dir())
        {
            index.dir_security_ids.insert(frn, id);
            restored += 1;
        }
    }
    Ok(restored)
}

#[cfg(test)]
#[path = "security_ids_tests.rs"]
mod tests;

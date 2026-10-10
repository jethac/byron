//! Minimal deterministic ZIP (store-only, method 0) writer for OOXML
//! packaging. Hand-rolled so byron-formats gains no new dependencies and
//! the workspace lock stays untouched; output bytes are fully deterministic
//! (fixed DOS timestamp, no extra fields, no data descriptors).

use anyhow::{bail, Result};

const LOCAL_SIG: u32 = 0x0403_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;
/// 2.0 — the minimum version that supports directories and stored entries.
const VERSION_NEEDED: u16 = 20;
/// DOS date/time for 1980-01-01 00:00:00 (the earliest representable).
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x0021;

pub(crate) struct ZipWriter {
    out: Vec<u8>,
    central: Vec<CentralEntry>,
}

struct CentralEntry {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
}

impl ZipWriter {
    pub(crate) fn new() -> Self {
        Self {
            out: Vec::new(),
            central: Vec::new(),
        }
    }

    /// Add one stored (uncompressed) entry. Names must be unique, ASCII-safe
    /// OOXML part names.
    pub(crate) fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        if self.central.iter().any(|e| e.name == name) {
            bail!("duplicate ZIP entry {name:?}");
        }
        if name.len() > u16::MAX as usize {
            bail!("ZIP entry name too long: {name:?}");
        }
        let size = u32::try_from(data.len())
            .map_err(|_| anyhow::anyhow!("ZIP entry {name:?} exceeds the 4 GiB archive limit"))?;
        let offset = u32::try_from(self.out.len())
            .map_err(|_| anyhow::anyhow!("ZIP archive exceeds the 4 GiB limit"))?;
        let crc = crc32(data);

        le32(&mut self.out, LOCAL_SIG);
        le16(&mut self.out, VERSION_NEEDED);
        le16(&mut self.out, 0); // flags: none (names are ASCII)
        le16(&mut self.out, 0); // method 0: stored
        le16(&mut self.out, DOS_TIME);
        le16(&mut self.out, DOS_DATE);
        le32(&mut self.out, crc);
        le32(&mut self.out, size); // compressed == stored size
        le32(&mut self.out, size);
        le16(&mut self.out, name.len() as u16);
        le16(&mut self.out, 0); // extra length
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(data);

        self.central.push(CentralEntry {
            name: name.to_string(),
            crc,
            size,
            offset,
        });
        Ok(())
    }

    /// Finalise: append the central directory and EOCD record.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        let cd_offset = self.out.len() as u32;
        let entries = self.central.len();
        for e in &self.central {
            le32(&mut self.out, CENTRAL_SIG);
            le16(&mut self.out, VERSION_NEEDED); // version made by
            le16(&mut self.out, VERSION_NEEDED);
            le16(&mut self.out, 0); // flags
            le16(&mut self.out, 0); // method: stored
            le16(&mut self.out, DOS_TIME);
            le16(&mut self.out, DOS_DATE);
            le32(&mut self.out, e.crc);
            le32(&mut self.out, e.size);
            le32(&mut self.out, e.size);
            le16(&mut self.out, e.name.len() as u16);
            le16(&mut self.out, 0); // extra length
            le16(&mut self.out, 0); // comment length
            le16(&mut self.out, 0); // disk number start
            le16(&mut self.out, 0); // internal attributes
            le32(&mut self.out, 0); // external attributes
            le32(&mut self.out, e.offset);
            self.out.extend_from_slice(e.name.as_bytes());
        }
        let cd_size = self.out.len() as u32 - cd_offset;
        le32(&mut self.out, EOCD_SIG);
        le16(&mut self.out, 0); // disk number
        le16(&mut self.out, 0); // central directory disk
        le16(&mut self.out, entries as u16);
        le16(&mut self.out, entries as u16);
        le32(&mut self.out, cd_size);
        le32(&mut self.out, cd_offset);
        le16(&mut self.out, 0); // comment length
        self.out
    }
}

fn le16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn le32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// CRC-32 (IEEE 802.3, reflected polynomial 0xEDB88320), table-driven.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

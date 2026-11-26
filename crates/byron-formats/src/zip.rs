//! Minimal deterministic ZIP reader and writer (stored method 0 + RFC 1951
//! DEFLATE method 8 decompression) for OOXML / DOCX packaging. Hand-rolled so
//! byron-formats gains no new dependencies and the workspace lock stays
//! untouched.

use anyhow::{bail, Result};
use std::collections::BTreeMap;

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

/// Read all entries from a ZIP archive (supports stored method 0 and raw
/// DEFLATE method 8). Verifies CRC-32 and enforces `max_uncompressed_bytes`
/// per entry and across the archive to guard against zip bombs.
pub(crate) fn read_zip_entries(
    bytes: &[u8],
    max_uncompressed_bytes: usize,
) -> Result<BTreeMap<String, Vec<u8>>> {
    if bytes.len() < 22 {
        bail!("ZIP archive is too short");
    }
    // Locate EOCD record from the end (comment may be up to 65535 bytes).
    let search_start = bytes.len().saturating_sub(22 + 65535);
    let mut eocd_pos = None;
    for pos in (search_start..=bytes.len() - 22).rev() {
        if rd32(bytes, pos)? == EOCD_SIG {
            let comment_len = rd16(bytes, pos + 20)? as usize;
            if pos + 22 + comment_len == bytes.len() {
                eocd_pos = Some(pos);
                break;
            }
        }
    }
    let eocd = eocd_pos.ok_or_else(|| anyhow::anyhow!("ZIP End-of-Central-Directory not found"))?;
    let entry_count = rd16(bytes, eocd + 10)? as usize;
    let cd_size = rd32(bytes, eocd + 12)? as usize;
    let cd_offset = rd32(bytes, eocd + 16)? as usize;
    if cd_offset
        .checked_add(cd_size)
        .is_none_or(|end| end > bytes.len())
    {
        bail!("ZIP central directory extends past end of file");
    }

    let mut entries = BTreeMap::new();
    let mut total_uncompressed = 0usize;
    let mut pos = cd_offset;
    for _ in 0..entry_count {
        if pos + 46 > cd_offset + cd_size {
            bail!("truncated ZIP central directory header");
        }
        if rd32(bytes, pos)? != CENTRAL_SIG {
            bail!("bad ZIP central directory signature at offset {pos}");
        }
        let method = rd16(bytes, pos + 10)?;
        let expected_crc = rd32(bytes, pos + 16)?;
        let comp_size = rd32(bytes, pos + 20)? as usize;
        let uncomp_size = rd32(bytes, pos + 24)? as usize;
        let name_len = rd16(bytes, pos + 28)? as usize;
        let extra_len = rd16(bytes, pos + 30)? as usize;
        let comment_len = rd16(bytes, pos + 32)? as usize;
        let local_offset = rd32(bytes, pos + 42)? as usize;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        if name_end + extra_len + comment_len > cd_offset + cd_size {
            bail!("ZIP central directory entry extends past central directory");
        }
        let name = String::from_utf8(bytes[name_start..name_end].to_vec())
            .map_err(|_| anyhow::anyhow!("ZIP entry name is not valid UTF-8"))?;
        pos = name_end + extra_len + comment_len;

        if uncomp_size > max_uncompressed_bytes {
            bail!("ZIP entry {name:?} exceeds size limit ({uncomp_size} bytes)");
        }
        total_uncompressed = total_uncompressed.saturating_add(uncomp_size);
        if total_uncompressed > max_uncompressed_bytes {
            bail!("ZIP archive uncompressed size exceeds limit");
        }

        // Read local header to find exact payload offset.
        if local_offset + 30 > bytes.len() {
            bail!("ZIP local header for {name:?} out of bounds");
        }
        if rd32(bytes, local_offset)? != LOCAL_SIG {
            bail!("bad ZIP local header signature for {name:?}");
        }
        let l_name_len = rd16(bytes, local_offset + 26)? as usize;
        let l_extra_len = rd16(bytes, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + l_name_len + l_extra_len;
        let data_end = data_start
            .checked_add(comp_size)
            .ok_or_else(|| anyhow::anyhow!("ZIP entry size overflow"))?;
        if data_end > bytes.len() {
            bail!("ZIP entry {name:?} payload extends past end of file");
        }
        let raw = &bytes[data_start..data_end];
        let decoded = match method {
            0 => raw.to_vec(),
            8 => inflate_raw(raw, max_uncompressed_bytes)?,
            other => bail!("unsupported ZIP compression method {other} for {name:?}"),
        };
        if decoded.len() != uncomp_size {
            bail!(
                "ZIP entry {name:?} size mismatch: expected {uncomp_size}, got {}",
                decoded.len()
            );
        }
        let actual_crc = crc32(&decoded);
        if actual_crc != expected_crc {
            bail!(
                "ZIP entry {name:?} CRC-32 mismatch (expected {expected_crc:#010x}, got {actual_crc:#010x})"
            );
        }
        entries.insert(name, decoded);
    }
    Ok(entries)
}

fn rd16(b: &[u8], i: usize) -> Result<u16> {
    if i + 2 > b.len() {
        bail!("unexpected EOF reading u16 at {i}");
    }
    Ok(u16::from_le_bytes([b[i], b[i + 1]]))
}

fn rd32(b: &[u8], i: usize) -> Result<u32> {
    if i + 4 > b.len() {
        bail!("unexpected EOF reading u32 at {i}");
    }
    Ok(u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]))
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

// ------------------------------------------------- RFC 1951 raw Inflate ----

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn ensure(&mut self, n: u32) -> Result<()> {
        while self.bit_count < n {
            if self.byte_pos >= self.data.len() {
                bail!("unexpected EOF in DEFLATE stream");
            }
            self.bit_buf |= (self.data[self.byte_pos] as u64) << self.bit_count;
            self.byte_pos += 1;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u32) -> Result<u32> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_count % 8;
        self.bit_buf >>= drop;
        self.bit_count -= drop;
    }

    fn read_u16_aligned(&mut self) -> Result<u16> {
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }

    fn read_bytes_aligned(&mut self, len: usize, out: &mut Vec<u8>) -> Result<()> {
        self.align_byte();
        let mut remaining = len;
        while remaining > 0 && self.bit_count >= 8 {
            out.push((self.bit_buf & 0xff) as u8);
            self.bit_buf >>= 8;
            self.bit_count -= 8;
            remaining -= 1;
        }
        if self.byte_pos + remaining > self.data.len() {
            bail!("unexpected EOF in stored DEFLATE block");
        }
        out.extend_from_slice(&self.data[self.byte_pos..self.byte_pos + remaining]);
        self.byte_pos += remaining;
        Ok(())
    }
}

struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn from_lengths(lengths: &[u8]) -> Result<Self> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len as usize >= 16 {
                bail!("invalid Huffman code length {len}");
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        let mut sum = 0u16;
        for bits in 1..16 {
            offsets[bits] = sum;
            sum += counts[bits];
        }
        let mut symbols = vec![0u16; sum as usize];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize] as usize;
                symbols[idx] = sym as u16;
                offsets[len as usize] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for bits in 1..=15 {
            code |= br.read_bits(1)? as i32;
            let count = self.counts[bits] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        bail!("invalid Huffman code in DEFLATE stream")
    }
}

/// Decompress a raw RFC 1951 DEFLATE stream (ZIP method 8).
pub(crate) fn inflate_raw(input: &[u8], max_out: usize) -> Result<Vec<u8>> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u32; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u32; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut br = BitReader::new(input);
    let mut out = Vec::new();

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        match btype {
            0 => {
                br.align_byte();
                let len = br.read_u16_aligned()?;
                let nlen = br.read_u16_aligned()?;
                if len != !nlen {
                    bail!("corrupt stored DEFLATE block length");
                }
                if out.len() + len as usize > max_out {
                    bail!("DEFLATE output exceeds size limit");
                }
                br.read_bytes_aligned(len as usize, &mut out)?;
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    let mut lit_lens = [0u8; 288];
                    lit_lens[..144].fill(8);
                    lit_lens[144..256].fill(9);
                    lit_lens[256..280].fill(7);
                    lit_lens[280..288].fill(8);
                    let dist_lens = [5u8; 32];
                    (
                        Huffman::from_lengths(&lit_lens)?,
                        Huffman::from_lengths(&dist_lens)?,
                    )
                } else {
                    let hlit = br.read_bits(5)? as usize + 257;
                    let hdist = br.read_bits(5)? as usize + 1;
                    let hclen = br.read_bits(4)? as usize + 4;
                    let mut cl_lens = [0u8; 19];
                    for &idx in &CL_ORDER[..hclen] {
                        cl_lens[idx] = br.read_bits(3)? as u8;
                    }
                    let cl_tree = Huffman::from_lengths(&cl_lens)?;
                    let mut lens = Vec::with_capacity(hlit + hdist);
                    while lens.len() < hlit + hdist {
                        let sym = cl_tree.decode(&mut br)?;
                        match sym {
                            0..=15 => lens.push(sym as u8),
                            16 => {
                                let prev = *lens
                                    .last()
                                    .ok_or_else(|| anyhow::anyhow!("bad repeat code 16"))?;
                                let rep = br.read_bits(2)? as usize + 3;
                                for _ in 0..rep {
                                    lens.push(prev);
                                }
                            }
                            17 => {
                                let rep = br.read_bits(3)? as usize + 3;
                                lens.resize(lens.len() + rep, 0);
                            }
                            18 => {
                                let rep = br.read_bits(7)? as usize + 11;
                                lens.resize(lens.len() + rep, 0);
                            }
                            _ => bail!("invalid code-length symbol {sym}"),
                        }
                    }
                    if lens.len() != hlit + hdist {
                        bail!("DEFLATE code lengths overshot table");
                    }
                    (
                        Huffman::from_lengths(&lens[..hlit])?,
                        Huffman::from_lengths(&lens[hlit..])?,
                    )
                };

                loop {
                    let sym = lit_tree.decode(&mut br)?;
                    if sym < 256 {
                        if out.len() >= max_out {
                            bail!("DEFLATE output exceeds size limit");
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let li = (sym - 257) as usize;
                        if li >= LEN_BASE.len() {
                            bail!("invalid DEFLATE length symbol {sym}");
                        }
                        let length = LEN_BASE[li] as usize + br.read_bits(LEN_EXTRA[li])? as usize;
                        let di = dist_tree.decode(&mut br)? as usize;
                        if di >= DIST_BASE.len() {
                            bail!("invalid DEFLATE distance symbol {di}");
                        }
                        let dist = DIST_BASE[di] as usize + br.read_bits(DIST_EXTRA[di])? as usize;
                        if dist == 0 || dist > out.len() {
                            bail!("invalid DEFLATE back-reference distance {dist}");
                        }
                        if out.len() + length > max_out {
                            bail!("DEFLATE output exceeds size limit");
                        }
                        for _ in 0..length {
                            let b = out[out.len() - dist];
                            out.push(b);
                        }
                    }
                }
            }
            _ => bail!("invalid DEFLATE block type {btype}"),
        }
        if bfinal != 0 {
            break;
        }
    }

    Ok(out)
}

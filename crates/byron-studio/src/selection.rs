use anyhow::{bail, Context, Result};
use byron_core::{Chunk, Position, Span};

fn byte_index(text: &str, target: u32) -> Result<usize> {
    let mut units = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((byte, ch)) = characters.next() {
        if units == target {
            return Ok(byte);
        }
        units += ch.len_utf16() as u32;
        if units > target {
            bail!("Selection splits a Unicode character");
        }
        // HTML textarea API values normalize CRLF to one LF. Selection
        // offsets use that value; saved prose and byte spans remain verbatim.
        if ch == '\r' && characters.peek().is_some_and(|(_, next)| *next == '\n') {
            characters.next();
        }
    }
    if units == target {
        Ok(text.len())
    } else {
        bail!("Selection is outside the saved scene")
    }
}

pub fn locate(text: &str, chunks: &[Chunk], start: u32, end: u32) -> Result<(Span, Position)> {
    if end <= start {
        bail!("Select some prose before adding a marker");
    }
    let from = byte_index(text, start)?;
    let until = byte_index(text, end)?;
    let mut source = 0;
    for chunk in chunks {
        let mut chunk_from = None;
        let mut chunk_until = None;
        // Map only paragraph-edge whitespace normalization, never guess by
        // matching a repeated phrase to a different occurrence.
        for (offset, ch) in chunk.text.char_indices() {
            loop {
                let original = text[source..]
                    .chars()
                    .next()
                    .context("Saved chunk differs from scene; save again")?;
                if original == ch {
                    break;
                }
                if !original.is_whitespace() {
                    bail!("Saved chunk differs from scene; save again");
                }
                source += original.len_utf8();
            }
            if source == from {
                chunk_from = Some(offset);
            }
            source += ch.len_utf8();
            if source == until {
                chunk_until = Some(offset + ch.len_utf8());
            }
        }
        if let (Some(byte_start), Some(byte_end)) = (chunk_from, chunk_until) {
            if byte_start < byte_end {
                return Ok((
                    Span {
                        chunk: chunk.id.clone(),
                        byte_start,
                        byte_end,
                    },
                    chunk.position,
                ));
            }
        }
    }
    bail!("Select text within one prose chunk, excluding trimmed paragraph-edge whitespace")
}

/// The reverse of [`locate`]: where a span of a chunk lies in the scene's
/// saved text, as a byte range. `None` when the chunk is not one of the
/// scene's, or the chunks no longer match the text.
pub fn scene_range(text: &str, chunks: &[Chunk], span: &Span) -> Option<(usize, usize)> {
    let mut source = 0;
    for chunk in chunks {
        let wanted = chunk.id == span.chunk;
        let (mut from, mut until) = (None, None);
        for (offset, ch) in chunk.text.char_indices() {
            loop {
                let original = text[source..].chars().next()?;
                if original == ch {
                    break;
                }
                if !original.is_whitespace() {
                    return None;
                }
                source += original.len_utf8();
            }
            if wanted && offset == span.byte_start {
                from = Some(source);
            }
            source += ch.len_utf8();
            if wanted && offset + ch.len_utf8() == span.byte_end {
                until = Some(source);
            }
        }
        if wanted {
            return from.zip(until);
        }
    }
    None
}

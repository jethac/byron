use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Ordinal over reading order. Comparable; the unit of scope (TDD §3.1).
///
/// `para` is set only on chunks and markers, never on canon items — enforced
/// by construction: canon constructors go through [`Position::new`], which
/// leaves `para` unset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Position {
    pub book: u16,
    pub chapter: u32,
    pub scene: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub para: Option<u32>,
}

impl Position {
    /// Position on a canon item (book.chapter.scene). `para` stays `None`.
    pub fn new(book: u16, chapter: u32, scene: u16) -> Self {
        Self {
            book,
            chapter,
            scene,
            para: None,
        }
    }

    /// Position on prose (book.chapter.scene.para).
    pub fn para_pos(book: u16, chapter: u32, scene: u16, para: u32) -> Self {
        Self {
            book,
            chapter,
            scene,
            para: Some(para),
        }
    }

    /// End of a chapter: the position that includes every scene in `chapter`.
    /// Used for scope bounds like `Reader(chapter 40)` meaning all of ch. 40.
    pub fn end_of_chapter(book: u16, chapter: u32) -> Self {
        Self {
            book,
            chapter,
            scene: u16::MAX,
            para: Some(u32::MAX),
        }
    }

    /// Start of a chapter.
    pub fn chapter_start(book: u16, chapter: u32) -> Self {
        Self::new(book, chapter, 0)
    }

    /// Zero-padded, lexicographically sortable key. A `para`-less position is
    /// a strict prefix of its paragraph children, so `None < Some(p)` holds
    /// for string ordering too.
    pub fn sort_key(&self) -> String {
        match self.para {
            Some(p) => format!(
                "{:04}.{:08}.{:04}.{:08}",
                self.book, self.chapter, self.scene, p
            ),
            None => format!("{:04}.{:08}.{:04}", self.book, self.chapter, self.scene),
        }
    }

    /// `b.c.s[.p]` parse. Two components `c.s` default `book` to 1;
    /// a bare `c` means the whole chapter (end-of-chapter bound).
    pub fn parse(s: &str) -> Result<Self> {
        let parts: Vec<&str> = s.trim().split('.').collect();
        let num = |p: &str| -> Result<u64> {
            p.parse::<u64>()
                .map_err(|_| Error::BadPosition(s.to_string()))
        };
        let small = |p: &str| -> Result<u16> {
            u16::try_from(num(p)?).map_err(|_| Error::BadPosition(s.to_string()))
        };
        let large = |p: &str| -> Result<u32> {
            u32::try_from(num(p)?).map_err(|_| Error::BadPosition(s.to_string()))
        };
        match parts.as_slice() {
            [c] => Ok(Self::end_of_chapter(1, large(c)?)),
            [c, s2] => Ok(Self::new(1, large(c)?, small(s2)?)),
            [b, c, s2] => Ok(Self::new(small(b)?, large(c)?, small(s2)?)),
            [b, c, s2, p] => Ok(Self::para_pos(small(b)?, large(c)?, small(s2)?, large(p)?)),
            _ => Err(Error::BadPosition(s.to_string())),
        }
    }

    /// Component-wise `self <= upto`.
    pub fn within(&self, upto: &Position) -> bool {
        self.sort_key() <= upto.sort_key()
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.para {
            Some(p) => write!(f, "{}.{}.{}.{}", self.book, self.chapter, self.scene, p),
            None => write!(f, "{}.{}.{}", self.book, self.chapter, self.scene),
        }
    }
}

/// In-world time: a free-form, author-defined ordered label carried on facts
/// and events. Never used by any scope predicate (TDD §3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryTime(pub String);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering() {
        let a = Position::new(1, 3, 0);
        let b = Position::new(1, 3, 1);
        let c = Position::para_pos(1, 3, 1, 4);
        let d = Position::new(1, 40, 0);
        assert!(a < b && b < c && c < d);
        assert!(Position::new(2, 1, 0) > d);
    }

    #[test]
    fn roundtrip() {
        for s in ["1.40.2", "1.40.2.7", "2.0.0"] {
            let p = Position::parse(s).unwrap();
            assert_eq!(p.to_string(), s);
            assert_eq!(Position::parse(&p.to_string()).unwrap(), p);
        }
    }

    #[test]
    fn sort_keys_prefix() {
        let ch40 = Position::end_of_chapter(1, 40);
        let inside = Position::para_pos(1, 40, 200, 9);
        let beyond = Position::new(1, 41, 0);
        assert!(inside.within(&ch40));
        assert!(!beyond.within(&ch40));
    }

    #[test]
    fn canon_positions_have_no_para() {
        let p = Position::new(1, 1, 1);
        assert_eq!(p.para, None);
    }
}

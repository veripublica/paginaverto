//! Page numbers printed with something around them: `- 12 -`, `X 12 X`,
//! `~ 12 ~`. A bare number is dropped wherever it stands; a dressed one only
//! once the book shows the same dress, with rising numbers, at the top or the
//! bottom of many pages. Its letters are too few for a running head.
//!
//! The dress is also cut where it was read into the page's first or last
//! paragraph, so that a sentence broken across the page joins again.

use std::collections::{HashMap, HashSet};

use crate::text::{Marked, Page, TextBlock, squash};

/// A dressed page number is at most this many characters.
const MAX_CHARS: usize = 40;

/// Its dress has at most this many words.
const MAX_WORDS: usize = 6;

/// Its number has at most this many digits.
const MAX_DIGITS: usize = 5;

/// A dress counts once it is seen this many times,
const MIN_HITS: usize = 3;

/// on at least one page in this many,
const PAGES_PER_HIT: usize = 4;

/// and its numbers rise between at least this share of neighbours (2 in 3).
const RISING: (usize, usize) = (2, 3);

/// A page number's dress: the text before and after the number.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Dress {
    before: String,
    after: String,
}

/// The dresses a book's page numbers wear. Empty when none qualifies, or when
/// the caller keeps them.
#[derive(Debug, Default)]
pub(crate) struct Folios {
    dresses: HashSet<Dress>,
}

/// What the dress makes of a block at the edge of its page.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Trim {
    /// Nothing to do.
    Keep,
    /// The block is a page number and goes.
    Drop,
    /// A page number was read into the block: this is what is left.
    Cut(Marked),
}

/// The dresses of this book's page numbers. A whole first or last block of a
/// page finds a dress; a dress glued to the front of a first block or the end
/// of a last one counts too.
pub(crate) fn find(pages: &[Page]) -> Folios {
    let mut hits: HashMap<Dress, Vec<(usize, u32)>> = HashMap::new();
    for (n, page) in pages.iter().enumerate() {
        for block in edges(&page.blocks) {
            if let Some((dress, number)) = whole(block.str()) {
                hits.entry(dress).or_default().push((n, number));
            }
        }
    }
    let dresses: Vec<Dress> = hits.keys().cloned().collect();
    for (n, page) in pages.iter().enumerate() {
        let (Some(first), Some(last)) = (page.blocks.first(), page.blocks.last()) else {
            continue;
        };
        let (first, last) = (squash(first.str()), squash(last.str()));
        for dress in &dresses {
            let glued = leading(&first, dress)
                .map(|(number, _)| number)
                .into_iter()
                .chain(trailing(&last, dress).map(|(number, _)| number));
            for number in glued {
                hits.get_mut(dress)
                    .expect("a found dress")
                    .push((n, number));
            }
        }
    }
    let dresses = hits
        .into_iter()
        .filter(|(_, on)| qualifies(on, pages.len()))
        .map(|(dress, _)| dress)
        .collect();
    Folios { dresses }
}

impl Folios {
    /// What to do with a page's block, first and last saying where it sits.
    pub fn trim(&self, block: &TextBlock, first: bool, last: bool) -> Trim {
        if self.dresses.is_empty() || !(first || last) {
            return Trim::Keep;
        }
        if whole(block.str()).is_some_and(|(dress, _)| self.dresses.contains(&dress)) {
            return Trim::Drop;
        }
        let text = block.text.squashed();
        for dress in &self.dresses {
            if first && let Some((_, end)) = leading(&text.text, dress) {
                return Trim::Cut(text.without(std::slice::from_ref(&(0..end))));
            }
            if last && let Some((_, start)) = trailing(&text.text, dress) {
                return Trim::Cut(text.without(std::slice::from_ref(&(start..text.text.len()))));
            }
        }
        Trim::Keep
    }
}

/// A page's first and last block, once each.
fn edges(blocks: &[TextBlock]) -> impl Iterator<Item = &TextBlock> {
    let last = (blocks.len() > 1).then(|| blocks.last()).flatten();
    blocks.first().into_iter().chain(last)
}

/// A short line holding one number and something more: its dress and number.
fn whole(s: &str) -> Option<(Dress, u32)> {
    let t = squash(s);
    if t.chars().count() > MAX_CHARS {
        return None;
    }
    let mut runs = digit_runs(&t);
    let (start, end) = runs.next()?;
    if runs.next().is_some() || end - start > MAX_DIGITS {
        return None;
    }
    let (before, after) = (&t[..start], &t[end..]);
    // A bare number is another rule's.
    if before.is_empty() && after.is_empty() {
        return None;
    }
    if before.split_whitespace().count() + after.split_whitespace().count() > MAX_WORDS {
        return None;
    }
    let dress = Dress {
        before: before.to_string(),
        after: after.to_string(),
    };
    Some((dress, t[start..end].parse().ok()?))
}

/// The byte ranges of each run of ASCII digits.
fn digit_runs(t: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let bytes = t.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + bytes[at..].iter().position(u8::is_ascii_digit)?;
        let len = bytes[start..]
            .iter()
            .position(|b| !b.is_ascii_digit())
            .unwrap_or(bytes.len() - start);
        at = start + len;
        Some((start, at))
    })
}

/// A number in this dress opening squashed text, a space and more after it:
/// the number, and where the rest starts.
fn leading(t: &str, dress: &Dress) -> Option<(u32, usize)> {
    let rest = t.strip_prefix(dress.before.as_str())?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > MAX_DIGITS {
        return None;
    }
    let after = rest[digits..].strip_prefix(dress.after.as_str())?;
    let more = after.strip_prefix(' ')?;
    if more.is_empty() {
        return None;
    }
    // A dress that ends in a digit cannot be told from the next words.
    if dress.after.is_empty() && more.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some((rest[..digits].parse().ok()?, t.len() - more.len()))
}

/// A number in this dress closing squashed text, after a space: the number,
/// and where that space is.
fn trailing(t: &str, dress: &Dress) -> Option<(u32, usize)> {
    let rest = t.strip_suffix(dress.after.as_str())?;
    let digits = rest.bytes().rev().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > MAX_DIGITS {
        return None;
    }
    let number = &rest[rest.len() - digits..];
    let before = rest[..rest.len() - digits].strip_suffix(dress.before.as_str())?;
    let kept = before.strip_suffix(' ')?;
    if kept.is_empty() || (dress.before.is_empty() && kept.ends_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    Some((number.parse().ok()?, kept.len()))
}

/// Seen often enough, on enough of the pages, and rising: page numbers, not a
/// numbered title or a list.
fn qualifies(on: &[(usize, u32)], pages: usize) -> bool {
    let mut on = on.to_vec();
    on.sort();
    let distinct: HashSet<usize> = on.iter().map(|&(n, _)| n).collect();
    if on.len() < MIN_HITS || distinct.len() * PAGES_PER_HIT < pages {
        return false;
    }
    let pairs = on.len() - 1;
    let rising = on.windows(2).filter(|w| w[1].1 > w[0].1).count();
    rising * RISING.1 >= pairs * RISING.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dress(before: &str, after: &str) -> Dress {
        Dress {
            before: before.into(),
            after: after.into(),
        }
    }

    #[test]
    fn a_dressed_number_has_its_dress() {
        assert_eq!(whole("- 12 -"), Some((dress("- ", " -"), 12)));
        assert_eq!(whole("  X  7 X "), Some((dress("X ", " X"), 7)));
        assert_eq!(whole("~ 103 ~"), Some((dress("~ ", " ~"), 103)));
    }

    #[test]
    fn not_dressed_numbers() {
        assert_eq!(whole("12"), None, "bare");
        assert_eq!(whole("- 123456 -"), None, "too many digits");
        assert_eq!(whole("12 - 13"), None, "two numbers");
        assert_eq!(whole("- -"), None, "no number");
        assert_eq!(
            whole("one two three four five six seven 12"),
            None,
            "too many words"
        );
    }

    #[test]
    fn glued_at_the_front_or_the_end() {
        let d = dress("- ", " -");
        assert_eq!(leading("- 12 - went on", &d), Some((12, 7)));
        assert_eq!(leading("- 12 -", &d), None, "nothing after it");
        assert_eq!(leading("- 12 -went on", &d), None, "no space");
        assert_eq!(trailing("the end - 12 -", &d), Some((12, 7)));
        assert_eq!(trailing("- 12 -", &d), None, "nothing before it");
    }

    #[test]
    fn rising_on_enough_pages() {
        let rising: Vec<_> = (0..10).map(|n| (n, n as u32 + 1)).collect();
        assert!(qualifies(&rising, 40));
        assert!(!qualifies(&rising, 41), "fewer than a quarter of the pages");
        assert!(!qualifies(&rising[..2], 2), "too few");
        let falling: Vec<_> = (0..10).map(|n| (n, 20 - n as u32)).collect();
        assert!(!qualifies(&falling, 10));
    }
}

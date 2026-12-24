//! How much of the file lopdf would read to load every object its
//! cross-reference table names. lopdf 0.45 parses an object once for every
//! entry that points at it, and never asks whether two objects share bytes,
//! so a table can name one large object thousands of times, and streams can
//! lie inside each other: a 100 KB file took 900 MB.
//!
//! Which table lopdf ends up with depends on the trailers it follows, so all
//! of them are read, wherever they are, and every place an object could start
//! counts once even if no table names it. In a correct file that adds up to
//! about the file's size.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use lopdf::{Document, LoadOptions, Object, ObjectId, Stream};

use crate::lengths::{Found, Length, MAX_NESTING_DEPTH, Parser, headers, suffix_ids};

/// Integers by object number: what a stream's `/Length` may point at.
pub(crate) type Integers = HashMap<u32, Vec<i64>>;

/// The bytes loading would read, as far as the file alone tells.
pub(crate) struct Reads {
    pub total: usize,
    /// Streams whose length is in no plain object: where the data starts, the
    /// object number of the length, and how often the stream is read.
    pending: Vec<(usize, u32, usize)>,
}

impl Reads {
    /// Add the streams whose lengths turned out to be in object streams.
    pub fn resolve(&mut self, pdf_len: usize, compressed: &Integers) {
        for &(data, id, times) in &self.pending {
            let longest = compressed
                .get(&id)
                .into_iter()
                .flatten()
                .filter_map(|&n| in_file(data, n, pdf_len))
                .max();
            self.total = self
                .total
                .saturating_add(longest.unwrap_or(0).saturating_mul(times));
        }
    }
}

/// `n` as a length of data at `data`, if the file is long enough for it.
fn in_file(data: usize, n: i64, pdf_len: usize) -> Option<usize> {
    let n = usize::try_from(n).ok()?;
    (data.checked_add(n)? <= pdf_len).then_some(n)
}

struct Place {
    run: Range<usize>,
    body: usize,
    /// Where its value ends, a stream's data not included.
    end: usize,
    /// A stream's data, and its length.
    stream: Option<(usize, Length)>,
}

/// Add up what loading reads, stopping soon after it passes `max`.
pub(crate) fn reads(pdf: &[u8], max: usize, max_stream: usize) -> Reads {
    // lopdf counts offsets from the header.
    let base = pdf.windows(5).position(|w| w == b"%PDF-").unwrap_or(0);
    let pdf = &pdf[base..];
    let mut out = Reads {
        total: 0,
        pending: Vec::new(),
    };

    let mut entries: HashSet<(u32, u32)> = HashSet::new();
    let mut places: Vec<Place> = Vec::new();
    let mut integers: HashMap<u32, Vec<(i64, bool)>> = HashMap::new();
    let mut parsed = 0usize;
    for header in headers(pdf) {
        let mut parser = Parser::new(pdf, header.body);
        let mut found = Found::default();
        let mut stream = None;
        if parser.at(b"<<") {
            if parser
                .dictionary(MAX_NESTING_DEPTH, Some(&mut found))
                .is_some()
                && let Some(data) = stream_data(pdf, &parser)
            {
                if let (true, Length::Number(n)) = (found.has_widths, found.length)
                    && let Some(n) = in_file(data, n, pdf.len())
                {
                    // These may lie inside each other as well.
                    parsed = parsed.saturating_add(n);
                    if parsed > max {
                        out.total = parsed;
                        return out;
                    }
                    stream_entries(&pdf[header.body..data + n], max_stream, &mut entries);
                }
                stream = Some((data, found.length));
            }
        } else if parser.direct_object(MAX_NESTING_DEPTH).is_some()
            && let Some(n) = number(&pdf[header.body..parser.pos])
        {
            let exact = parse_u32(&pdf[header.run.clone()]);
            for id in suffix_ids(&pdf[header.run.clone()]) {
                integers.entry(id).or_default().push((n, exact == Some(id)));
            }
        }
        parsed = parsed.saturating_add(parser.pos - header.body);
        if parsed > max {
            out.total = parsed;
            return out;
        }
        places.push(Place {
            run: header.run,
            body: header.body,
            end: parser.pos,
            stream,
        });
    }
    table_entries(pdf, &mut entries);

    // How many objects each place is read for.
    let mut offsets: HashMap<usize, usize> = HashMap::new();
    for (_, offset) in entries {
        if (offset as usize) < pdf.len() {
            *offsets.entry(offset as usize).or_default() += 1;
        }
    }
    let mut times = vec![0usize; places.len()];
    for (offset, n) in offsets {
        let at = Parser::new(pdf, offset).space(offset);
        out.total = out.total.saturating_add((at - offset).saturating_mul(n));
        if out.total > max {
            return out;
        }
        let next = places.partition_point(|p| p.run.start <= at);
        if let Some(k) = next.checked_sub(1)
            && places[k].run.contains(&at)
        {
            times[k] += n;
        }
    }

    for (k, place) in places.iter().enumerate() {
        let times = times[k].max(1);
        let mut size = place.end - place.run.start;
        if let Some((data, length)) = place.stream {
            // Where the length is wrong, lopdf looks no further than the next
            // object.
            let to_next = || {
                places
                    .get(k + 1)
                    .map_or(pdf.len(), |p| p.run.start)
                    .saturating_sub(place.body)
            };
            size += match length {
                Length::Number(n) => in_file(data, n, pdf.len()).unwrap_or_else(to_next),
                Length::Reference(id) => match integers.get(&id) {
                    // A number read from the end of a longer one is only
                    // believed where the data does end there.
                    Some(all) => all
                        .iter()
                        .filter_map(|&(n, exact)| {
                            in_file(data, n, pdf.len())
                                .filter(|&n| exact || ends_stream(&pdf[data + n..]))
                        })
                        .max()
                        .unwrap_or_else(to_next),
                    None => {
                        out.pending.push((data, id, times));
                        0
                    }
                },
                Length::Missing => 0,
            };
        }
        out.total = out.total.saturating_add(size.saturating_mul(times));
        if out.total > max {
            break;
        }
    }
    out
}

/// Where a stream's data starts, with the parser right after the dictionary.
fn stream_data(pdf: &[u8], parser: &Parser<'_>) -> Option<usize> {
    let mut at = parser.space(parser.pos);
    at += pdf[at..].strip_prefix(b"stream").map(|_| 6)?;
    at += pdf[at..]
        .iter()
        .take_while(|c| matches!(c, b' ' | b'\t'))
        .count();
    match &pdf[at..] {
        [b'\r', b'\n', ..] => Some(at + 2),
        [b'\r' | b'\n', ..] => Some(at + 1),
        _ => None,
    }
}

fn ends_stream(rest: &[u8]) -> bool {
    let rest = rest
        .strip_prefix(b"\r\n")
        .or_else(|| rest.strip_prefix(b"\n"))
        .or_else(|| rest.strip_prefix(b"\r"))
        .unwrap_or(rest);
    rest.starts_with(b"endstream")
}

fn parse_u32(digits: &[u8]) -> Option<u32> {
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// The number an object's text starts with. lopdf takes a real as a length
/// too.
pub(crate) fn number(text: &[u8]) -> Option<i64> {
    let end = text
        .iter()
        .position(|c| !matches!(c, b'0'..=b'9' | b'+' | b'-' | b'.'))
        .unwrap_or(text.len());
    // `5 0 R` starts with a number and is none.
    if text.trim_ascii_end().ends_with(b"R") {
        return None;
    }
    let text = std::str::from_utf8(&text[..end]).ok()?;
    text.parse()
        .ok()
        .or_else(|| text.parse::<f64>().ok().map(|n| n as i64))
}

/// The entries of every `xref` table in the file, as object number and offset.
fn table_entries(pdf: &[u8], out: &mut HashSet<(u32, u32)>) {
    for (at, _) in pdf.windows(4).enumerate().filter(|(_, w)| w == b"xref") {
        let mut pos = at + 4;
        let next = |pos: &mut usize| {
            let start = *pos
                + pdf[*pos..]
                    .iter()
                    .take_while(|c| c.is_ascii_whitespace())
                    .count();
            let end = start
                + pdf[start..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
            *pos = end;
            std::str::from_utf8(&pdf[start..end])
                .ok()?
                .parse::<u64>()
                .ok()
        };
        let mut id = 0u64;
        while let (Some(first), Some(_)) = (next(&mut pos), next(&mut pos)) {
            let space = pdf[pos..]
                .iter()
                .take_while(|c| c.is_ascii_whitespace())
                .count();
            match pdf.get(pos + space) {
                Some(kind @ (b'n' | b'f')) => {
                    if let (b'n', Ok(id), Ok(offset)) =
                        (kind, u32::try_from(id), u32::try_from(first))
                    {
                        out.insert((id, offset));
                    }
                    id = id.saturating_add(1);
                    pos += space + 1;
                }
                // Not an entry but the head of a section.
                _ => id = first,
            }
        }
    }
}

/// The entries of a cross-reference stream, `object` being its dictionary and
/// data. lopdf decodes it, from a PDF that holds nothing else.
fn stream_entries(object: &[u8], max_stream: usize, out: &mut HashSet<(u32, u32)>) {
    let mut pdf = b"%PDF-1.5\n1 0 obj\n".to_vec();
    pdf.extend_from_slice(object);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!(
            "xref\n0 2\n0000000000 65535 f \n0000000009 00000 n \n\
             trailer\n<< /Size 2 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .as_bytes(),
    );
    let mut options = LoadOptions::with_filter(untyped);
    options.max_decompressed_size = Some(max_stream);
    let Ok(doc) = Document::load_mem_with_options(&pdf, options) else {
        return;
    };
    if let Ok(stream) = doc.get_object((1, 0)).and_then(Object::as_stream) {
        rows(stream, max_stream, out);
    }
}

/// Keep lopdf from unpacking what calls itself an object stream.
fn untyped(id: ObjectId, object: &mut Object) -> Option<(ObjectId, Object)> {
    if let Object::Stream(stream) = object {
        stream.dict.remove(b"Type");
    }
    // Only the `Some` matters to lopdf here.
    Some((id, Object::Null))
}

/// Read a cross-reference stream's rows as lopdf does.
fn rows(stream: &Stream, max_stream: usize, out: &mut HashSet<(u32, u32)>) -> Option<()> {
    let content = stream.get_plain_content_with_limit(max_stream).ok()?;
    let array = |key: &[u8]| -> Option<Vec<i64>> {
        let array = stream.dict.get(key).ok()?.as_array().ok()?;
        array.iter().map(|n| n.as_i64().ok()).collect()
    };
    let widths = array(b"W")?;
    let [kind, offset, generation] = *widths.first_chunk::<3>()?;
    if [kind, offset, generation]
        .iter()
        .any(|w| !(0..=8).contains(w))
    {
        return None;
    }
    let (kind, offset) = (kind as usize, offset as usize);
    let mut rows = content.chunks_exact((kind + offset + generation as usize).max(1));
    let size = stream.dict.get(b"Size").and_then(Object::as_i64).ok()?;
    let big_endian = |bytes: &[u8]| bytes.iter().fold(0u32, |n, &b| (n << 8) | u32::from(b));
    let sections = array(b"Index").unwrap_or_else(|| vec![0, size]);
    for section in sections.as_chunks::<2>().0 {
        for j in 0..section[1] {
            let row = rows.next()?;
            if kind == 0 || big_endian(&row[..kind]) == 1 {
                let id = section[0].wrapping_add(j) as u32;
                out.insert((id, big_endian(&row[kind..kind + offset])));
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_kept_in_object_streams_are_added_later() {
        // Ten streams, each holding the ones after it, their lengths nowhere
        // in the file itself.
        let mut pdf = b"%PDF-1.5\n".to_vec();
        for id in 1..=10 {
            pdf.extend(format!("{id} 0 obj\n<< /Length {} 0 R >>\nstream\n", id + 100).bytes());
        }
        pdf.extend([b'A'; 10_000]);
        pdf.extend(b"\nendstream\nendobj\n");
        let mut reads = reads(&pdf, usize::MAX, 1 << 20);
        assert!(reads.total < pdf.len());
        // One of them longer than the file, which cannot be.
        let lengths: Integers = (101..=110)
            .map(|id| (id, vec![10_000, if id == 101 { 99_999 } else { 5 }]))
            .collect();
        reads.resolve(pdf.len(), &lengths);
        assert!((100_000..101_000).contains(&reads.total), "{}", reads.total);
    }

    #[test]
    fn numbers_that_can_be_lengths() {
        assert_eq!(number(b"42 "), Some(42));
        assert_eq!(number(b"42. %x\n"), Some(42));
        assert_eq!(number(b"4 0 R"), None);
        assert_eq!(number(b"/Name"), None);
    }

    #[test]
    fn every_section_of_a_table_is_read() {
        let mut out = HashSet::new();
        table_entries(
            b"xref\n0 2\n0000000000 65535 f \n0000000009 00000 n \n7 1\n0000000020 00000 n\n\
              trailer << >>\nstartxref\n9\n%%EOF\nxref\r\n1 1\r\n0000000300 00000 n\r\ntrailer",
            &mut out,
        );
        assert_eq!(out, HashSet::from([(1, 9), (7, 20), (1, 300)]));
    }
}

//! Guards against small files that lopdf turns into gigabytes, past every
//! limit on what a stream may decode to. No lopdf release fixes these yet.
//!
//! - An object stream lists its objects by offset, and lopdf parses one object
//!   for every entry, so thousands of entries can name the same large object
//!   (GHSA-9m8p-vcxv-fcwq).
//! - In an encrypted file, lopdf copies every object up to the next `endobj`
//!   before it tries the password, so thousands of objects can share one
//!   (GHSA-8vv4-5gpm-x2m7).
//! - A `/ToUnicode` CMap maps ranges of codes, and lopdf walks every code of
//!   every range, up to four billion for a line of text (GHSA-j8wj-j538-pqvm).
//! - The cross-reference table can name one object many times, and objects can
//!   lie inside each other: see [`overlap`](crate::overlap).
//!
//! In a correct file objects do not overlap, so what lopdf copies or parses
//! adds up to no more than there is. A few times that is let through.

use std::collections::{HashMap, HashSet};

use lopdf::{Dictionary, Document, EncryptionState, LoadOptions, Object, ObjectId, Stream};

use crate::Error;
use crate::lengths::{Found, MAX_NESTING_DEPTH, Parser, headers};
use crate::overlap::{self, Integers};
use crate::text::{cmap_cost, fonts};

/// What the ranges of one CMap may expand to. Mapping every 2-byte code takes
/// 65,536, every Unicode character 1,114,112.
const MAX_CMAP_COST: u64 = 2 << 20;

/// The same for all the fonts of one page, since lopdf holds them together:
/// 64 fonts that each map every 2-byte code.
const MAX_PAGE_CMAP_COST: u64 = 4 << 20;

/// `/First` and `/Encrypt` with their first letter changed.
const HELD_FIRST: &[u8] = b"Xirst";
const HELD_ENCRYPT: &[u8] = b"Xncrypt";

/// The most that `len` bytes may be copied or parsed into.
fn budget(len: usize) -> usize {
    len.saturating_mul(4).saturating_add(1 << 16)
}

/// Refuse a PDF whose objects lopdf would multiply while loading it.
/// `max_stream` is what one stream may decode to.
pub(crate) fn check(
    pdf: &[u8],
    max_stream: usize,
    open_error: impl Fn(lopdf::Error) -> Error,
) -> Result<(), Error> {
    let encrypts = encrypt_names(pdf);
    if !encrypts.is_empty() && raw_copies_exceed(pdf, budget(pdf.len())) {
        return Err(Error::Open(
            "its encrypted objects overlap: reading them would take many times the file's size"
                .into(),
        ));
    }
    let max_reads = budget(pdf.len());
    let mut reads = overlap::reads(pdf, max_reads, max_stream);
    if reads.total > max_reads {
        return Err(objects_shared());
    }
    let firsts = object_stream_firsts(pdf);
    if firsts.is_empty() {
        return Ok(());
    }

    // lopdf unpacks object streams while it loads, and also to look up a
    // stream's length. Without `/First` it can do neither, and without
    // `/Encrypt` it takes its ordinary path, so a copy lacking both loads
    // safely and shows the object streams as they are.
    let mut copy = pdf.to_vec();
    for at in firsts.into_iter().chain(encrypts) {
        hold(&mut copy, at);
    }
    let mut options = LoadOptions::with_filter(keep_held);
    options.max_decompressed_size = Some(max_stream);
    let mut doc = Document::load_mem_with_options(&copy, options).map_err(open_error)?;
    drop(copy);

    let state = doc.trailer.remove(HELD_ENCRYPT).and_then(|encrypt| {
        doc.trailer.set("Encrypt", encrypt);
        doc.authenticate_password("").ok()?;
        EncryptionState::decode(&doc, "").ok()
    });
    let mut integers = Integers::new();
    for (&id, object) in &mut doc.objects {
        let Object::Stream(stream) = object else {
            continue;
        };
        if stream.content.is_empty()
            && let Ok(Object::Reference(length)) = stream.dict.get(b"Length")
            && matches!(
                doc.reference_table.get(length.0),
                Some(lopdf::xref::XrefEntry::Compressed { .. })
            )
        {
            return Err(Error::Open(
                "an object stream keeps its own length in an object stream".into(),
            ));
        }
        // An encrypted file's are looked at both ways: lopdf reads some before
        // it has the key.
        let mut multiplies = objects_overlap(stream, max_stream, &mut integers);
        if let Some(state) = &state
            && lopdf::encryption::decrypt_object(state, id, object).is_ok()
            && let Object::Stream(stream) = object
        {
            multiplies |= objects_overlap(stream, max_stream, &mut integers);
        }
        if multiplies {
            return Err(Error::Open(
                "the objects in an object stream overlap: reading them would take many \
                 times its size"
                    .into(),
            ));
        }
    }
    reads.resolve(pdf.len(), &integers);
    if reads.total > max_reads {
        return Err(objects_shared());
    }
    Ok(())
}

fn objects_shared() -> Error {
    Error::Open(
        "its objects share the same bytes: reading them would take many times the file's size"
            .into(),
    )
}

/// Keep what the check needs: the held object streams, and everything that is
/// not a stream, the encryption dictionary among it.
fn keep_held(id: ObjectId, object: &mut Object) -> Option<(ObjectId, Object)> {
    if let Object::Stream(stream) = object {
        if !stream.dict.has(HELD_FIRST) {
            return None;
        }
        // lopdf drops what is typed as an object stream and does not unpack.
        if stream.dict.has_type(b"ObjStm") {
            stream.dict.remove(b"Type");
        }
    }
    // Only the `Some` matters to lopdf here.
    Some((id, Object::Null))
}

/// Change the first letter of the name at `at` to an X, escaped or not.
fn hold(pdf: &mut [u8], at: usize) {
    if pdf[at] == b'#' {
        pdf[at + 1..at + 3].copy_from_slice(b"58");
    } else {
        pdf[at] = b'X';
    }
}

/// Where each name `/Encrypt` starts, after the slash.
fn encrypt_names(pdf: &[u8]) -> Vec<usize> {
    pdf.windows(2)
        .enumerate()
        .filter(|(_, w)| matches!(w, [b'/', b'E' | b'#']))
        .filter(|&(i, _)| Parser::new(pdf, i).name().as_deref() == Some(b"Encrypt"))
        .map(|(i, _)| i + 1)
        .collect()
}

/// Where the name `/First` starts, after the slash, in the dictionary of every
/// stream that has one: the object streams.
fn object_stream_firsts(pdf: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    for header in headers(pdf) {
        let mut parser = Parser::new(pdf, header.body);
        let mut found = Found::default();
        if parser
            .dictionary(MAX_NESTING_DEPTH, Some(&mut found))
            .is_some()
        {
            parser.skip_space();
            if parser.at(b"stream") {
                out.append(&mut found.firsts);
            }
        }
    }
    out
}

/// Do the copies lopdf makes of an encrypted file's objects, each up to the
/// next `endobj` or the end of the file, add up to more than `max`?
fn raw_copies_exceed(pdf: &[u8], max: usize) -> bool {
    const END: &[u8] = b"endobj";
    let mut end = 0;
    let mut total = 0usize;
    for header in headers(pdf) {
        if end < header.body + END.len() {
            end = pdf[header.body..]
                .windows(END.len())
                .position(|w| w == END)
                .map_or(pdf.len(), |p| header.body + p + END.len());
        }
        total = total.saturating_add(end - header.run.start);
        if total > max {
            return true;
        }
    }
    false
}

/// Would parsing an object stream's objects read far more than it holds? The
/// index is read as lopdf reads it. One that does not decode, lopdf drops.
/// The numbers among the objects go into `integers`.
fn objects_overlap(stream: &Stream, max_stream: usize, integers: &mut Integers) -> bool {
    let Ok(content) = stream.get_plain_content_with_limit(max_stream) else {
        return false;
    };
    let Some(first) = stream
        .dict
        .get(HELD_FIRST)
        .and_then(Object::as_i64)
        .ok()
        .and_then(|n| usize::try_from(n).ok())
    else {
        return false;
    };
    let Some(index) = content
        .get(..first)
        .and_then(|b| std::str::from_utf8(b).ok())
    else {
        return false;
    };
    let max = budget(content.len());
    let mut read = 0usize;
    let mut numbers = index.split_whitespace().map(|n| n.parse::<u32>().ok());
    while let (Some(id), Some(offset)) = (numbers.next(), numbers.next()) {
        let (Some(id), Some(offset)) = (id, offset) else {
            continue;
        };
        // Wraps on 32-bit targets, as it does in lopdf.
        let offset = first.wrapping_add(offset as usize);
        let Some(rest) = content.get(offset..) else {
            continue;
        };
        let space = rest.iter().take_while(|c| c.is_ascii_whitespace()).count();
        let mut parser = Parser::new(&content, offset + space);
        let parsed = parser.direct_object(MAX_NESTING_DEPTH);
        if parsed.is_some()
            && let Some(n) = overlap::number(&content[offset + space..parser.pos])
        {
            integers.entry(id).or_default().push(n);
        }
        read = read.saturating_add(parser.pos - offset);
        if read > max {
            return true;
        }
    }
    false
}

/// Refuse a document with a `/ToUnicode` CMap, or a page of them, that expands
/// to more codes than any real font has.
pub(crate) fn check_cmaps(doc: &Document) -> Result<(), Error> {
    let mut targets = HashSet::new();
    for object in doc.objects.values() {
        to_unicode_targets(object, &mut targets);
    }
    let mut costs: HashMap<ObjectId, u64> = HashMap::new();
    for id in targets {
        let Ok(Object::Stream(stream)) = doc.get_object(id) else {
            continue;
        };
        let content = stream
            .decompressed_content()
            .or_else(|_| stream.get_plain_content());
        let cost = content.map_or(0, |c| cmap_cost(&c));
        if cost > MAX_CMAP_COST {
            return Err(Error::Open(format!(
                "a font's /ToUnicode map covers {cost} codes, more than any font has"
            )));
        }
        costs.insert(id, cost);
    }
    let cost = |font: &Dictionary| match font.get(b"ToUnicode") {
        Ok(Object::Reference(id)) => costs.get(id).copied().unwrap_or(0),
        _ => 0,
    };
    for page in doc.get_pages().into_values() {
        let ours: u64 = fonts(doc, page).iter().map(|(_, font)| cost(font)).sum();
        let theirs: u64 = doc
            .get_page_fonts(page)
            .map_or(0, |fonts| fonts.values().map(|font| cost(font)).sum());
        let cost = ours.max(theirs);
        if cost > MAX_PAGE_CMAP_COST {
            return Err(Error::Open(format!(
                "the /ToUnicode maps of one page's fonts cover {cost} codes"
            )));
        }
    }
    Ok(())
}

/// The objects that `/ToUnicode` entries point at, at any depth.
fn to_unicode_targets(object: &Object, out: &mut HashSet<ObjectId>) {
    let dict = match object {
        Object::Dictionary(dict) => dict,
        Object::Stream(stream) => &stream.dict,
        Object::Array(items) => {
            for item in items {
                to_unicode_targets(item, out);
            }
            return;
        }
        _ => return,
    };
    for (key, value) in dict.iter() {
        match value {
            Object::Reference(id) if key == b"ToUnicode" => {
                out.insert(*id);
            }
            _ => to_unicode_targets(value, out),
        }
    }
}

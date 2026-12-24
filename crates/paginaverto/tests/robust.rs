//! Limits, cancel, progress and threads, on PDFs generated here.

use std::sync::{Arc, Mutex};

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use paginaverto::{
    Block, BlockKind, Cancel, Error, Input, LimitKind, Limits, Options, Progress, read,
};

/// A generated PDF, with `extra` adding to each page's dictionary.
fn pdf(pages: usize, extra: impl Fn(&mut Document, &mut lopdf::Dictionary)) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let mut kids = Vec::new();
    for n in 0..pages {
        // Differs from page to page in its letters, or it reads as a running head.
        let word = |k: usize| char::from(b'a' + ((n / 26usize.pow(k as u32)) % 26) as u8);
        let mark = format!("{}{}{}", word(0), word(1), word(2));
        let text =
            format!("{mark} says something long enough to count as a text layer {mark} ").repeat(4);
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 12.into()]),
                Operation::new("Td", vec![72.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(text)]),
                Operation::new("ET", vec![]),
            ],
        };
        let c = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let mut page = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => c,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        };
        extra(&mut doc, &mut page);
        kids.push(doc.add_object(page).into());
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// A stream of `bytes` zeros, deflated to almost nothing.
fn bomb(bytes: usize) -> Stream {
    let mut s = Stream::new(dictionary! {}, vec![b' '; bytes]);
    s.compress().unwrap();
    assert!(s.content.len() < bytes / 100);
    s
}

fn with_limits(limits: Limits) -> Options {
    let mut o = Options::default();
    o.limits = limits;
    o
}

fn text(book: &paginaverto::Document) -> Vec<String> {
    book.blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Paragraph { .. }))
        .map(Block::text)
        .collect()
}

fn refused(pdf: &[u8], limits: Limits, what: LimitKind) {
    match read(Input::Bytes(pdf), &with_limits(limits)) {
        Err(Error::LimitExceeded { what: got, .. }) => assert_eq!(got, what),
        other => panic!("expected {what:?}, got {other:?}"),
    }
}

#[test]
fn the_defaults_read_an_ordinary_pdf() {
    read(Input::Bytes(&pdf(3, |_, _| {})), &Options::default()).unwrap();
}

#[test]
fn too_large_a_file_is_refused() {
    let bytes = pdf(1, |_, _| {});
    let mut limits = Limits::default();
    limits.max_file_bytes = bytes.len() as u64 - 1;
    refused(&bytes, limits, LimitKind::FileBytes);
    limits.max_file_bytes = bytes.len() as u64;
    read(Input::Bytes(&bytes), &with_limits(limits)).unwrap();
}

#[test]
fn too_many_pages_are_refused() {
    let bytes = pdf(3, |_, _| {});
    let mut limits = Limits::default();
    limits.max_pages = 2;
    refused(&bytes, limits, LimitKind::Pages);
    limits.max_pages = 3;
    read(Input::Bytes(&bytes), &with_limits(limits)).unwrap();
}

#[test]
fn a_decompression_bomb_is_refused_without_decoding_it_all() {
    let bytes = pdf(1, |doc, page| {
        let id = doc.add_object(bomb(4 << 20));
        page.set("Unused", id);
    });
    let mut limits = Limits::default();
    limits.max_stream_bytes = 1 << 20;
    refused(&bytes, limits, LimitKind::StreamBytes);
    limits.max_stream_bytes = 4 << 20;
    read(Input::Bytes(&bytes), &with_limits(limits)).unwrap();
}

#[test]
fn a_stream_listed_many_times_counts_every_time() {
    let bytes = pdf(1, |doc, page| {
        let id = doc.add_object(bomb(1 << 20));
        page.set("Contents", vec![Object::Reference(id); 20]);
    });
    let mut limits = Limits::default();
    limits.max_page_content_bytes = 10 << 20;
    refused(&bytes, limits, LimitKind::PageContentBytes);
}

#[test]
fn a_bomb_in_an_object_stream_is_refused_while_loading() {
    // Object streams are decoded during the load, before any check of ours.
    let mut doc = Document::load_mem(&pdf(1, |_, _| {})).unwrap();
    let padding = doc.add_object(Object::string_literal(" ".repeat(4 << 20)));
    doc.trailer.set("Padding", padding);
    let mut bytes = Vec::new();
    doc.save_modern(&mut bytes).unwrap();
    read(Input::Bytes(&bytes), &Options::default()).unwrap();

    let mut limits = Limits::default();
    limits.max_stream_bytes = 1 << 20;
    match read(Input::Bytes(&bytes), &with_limits(limits)) {
        Err(Error::LimitExceeded { what, .. }) => assert_eq!(what, LimitKind::StreamBytes),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn image(width: i64, height: i64) -> Stream {
    Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => width, "Height" => height,
            "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray",
        },
        vec![0; 16],
    )
}

fn with_image(width: i64, height: i64) -> Vec<u8> {
    pdf(1, |doc, _| {
        doc.add_object(image(width, height));
    })
}

#[test]
fn too_many_pixels_are_refused() {
    let mut limits = Limits::default();
    limits.max_image_pixels = 1000;
    refused(&with_image(1000, 2), limits, LimitKind::ImagePixels);
}

#[test]
fn absurd_image_sizes_do_not_overflow() {
    let huge = 1i64 << 40;
    refused(
        &with_image(huge, huge),
        Limits::default(),
        LimitKind::ImagePixels,
    );
    read(Input::Bytes(&with_image(-huge, huge)), &Options::default()).unwrap();
}

#[test]
fn deep_nesting_does_not_abort() {
    // A stack overflow could not be caught, so reaching the end is the test.
    let deep = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
    let bytes = pdf(4, |doc, page| {
        let id = doc.add_object(Stream::new(dictionary! {}, deep.clone().into_bytes()));
        page.set("Contents", id);
    });
    let mut opts = Options::default();
    opts.threads = Some(2);
    let _ = read(Input::Bytes(&bytes), &opts);
}

#[test]
fn deep_nesting_in_an_object_does_not_abort() {
    // The same length as the string it replaces, so the offsets stay right.
    let depth = 100_000;
    let bytes = pdf(1, |doc, page| {
        let id = doc.add_object(Object::string_literal("x".repeat(2 * depth - 2)));
        page.set("Deep", id);
    });
    let at = bytes.windows(9).position(|w| w == b"xxxxxxxxx").unwrap() - 1;
    let mut bytes = bytes;
    let nested = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    bytes[at..at + 2 * depth].copy_from_slice(nested.as_bytes());
    let _ = read(Input::Bytes(&bytes), &Options::default());
}

/// Streams 1..=n, each taking its `/Length` from the next: lopdf follows
/// such a chain with no bound on its depth (GHSA-4597-5x94-x3xg).
fn length_chain(n: usize) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for id in 1..=n {
        offsets.push(out.len());
        let length = if id == n {
            "1".to_string()
        } else {
            format!("{} 0 R", id + 1)
        };
        out.extend(
            format!("{id} 0 obj\n<< /Length {length} >>\nstream\nA\nendstream\nendobj\n").bytes(),
        );
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", n + 1).bytes());
    for at in offsets {
        out.extend(format!("{at:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            n + 1
        )
        .bytes(),
    );
    out
}

#[test]
fn a_chain_of_stream_lengths_is_refused_without_aborting() {
    // 5,000 links overflow an 8 MiB stack inside lopdf 0.45: reaching the
    // asserts is most of the test.
    let bytes = length_chain(5_000);
    let opts = Options::default();
    assert!(matches!(
        read(Input::Bytes(&bytes), &opts),
        Err(Error::Open(_))
    ));
    assert!(matches!(
        paginaverto::inspect(Input::Bytes(&bytes), &opts),
        Err(Error::Open(_))
    ));
    let file = std::env::temp_dir().join(format!("paginaverto-chain-{}.pdf", std::process::id()));
    std::fs::write(&file, &bytes).unwrap();
    let from_disk = read(Input::Path(&file), &opts);
    std::fs::remove_file(&file).unwrap();
    assert!(matches!(from_disk, Err(Error::Open(_))));
}

/// Refused as `Error::Open` by `read` and by `inspect`, for this reason.
fn refused_as_open(pdf: &[u8], why: &str) {
    let opts = Options::default();
    for error in [
        read(Input::Bytes(pdf), &opts).err(),
        paginaverto::inspect(Input::Bytes(pdf), &opts).err(),
    ] {
        match error {
            Some(Error::Open(message)) => assert!(message.contains(why), "{message}"),
            other => panic!("expected {why:?}, got {other:?}"),
        }
    }
}

/// An object stream of `n` entries, the offset of each given by `at`, in front
/// of one string of `size` bytes with `space` spaces before it. lopdf saves no
/// object stream it is given, so the type is misspelled until `spelled`.
fn object_stream(n: usize, space: usize, size: usize, at: impl Fn(usize) -> usize) -> Stream {
    let index: String = (0..n).map(|k| format!("{} {} ", 1000 + k, at(k))).collect();
    let body = format!("{index}{}({})", " ".repeat(space), "A".repeat(size));
    let mut s = Stream::new(
        dictionary! { "Type" => "XbjStm", "N" => n as i64, "First" => index.len() as i64 },
        body.into_bytes(),
    );
    s.compress().unwrap();
    s
}

fn spelled(mut pdf: Vec<u8>) -> Vec<u8> {
    let at = pdf.windows(7).position(|w| w == b"/XbjStm").unwrap();
    pdf[at + 1] = b'O';
    pdf
}

fn with_object_stream(n: usize, space: usize, size: usize, at: fn(usize) -> usize) -> Vec<u8> {
    spelled(pdf(1, |doc, _| {
        doc.add_object(object_stream(n, space, size, at));
    }))
}

/// The document, encrypted with an empty user password.
fn encrypted(mut doc: Document, modern: bool) -> Vec<u8> {
    let id = || Object::string_literal("0123456789abcdef");
    doc.trailer.set("ID", vec![id(), id()]);
    let state = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
        document: &doc,
        owner_password: "owner",
        user_password: "",
        key_length: 128,
        permissions: lopdf::Permissions::all(),
    })
    .unwrap();
    doc.encrypt(&state).unwrap();
    let mut out = Vec::new();
    if modern {
        doc.save_modern(&mut out).unwrap();
    } else {
        doc.save_to(&mut out).unwrap();
    }
    out
}

#[test]
fn an_object_stream_naming_one_object_many_times_is_refused() {
    // GHSA-9m8p-vcxv-fcwq: 300 entries for one string of 30 kB.
    let bytes = with_object_stream(300, 0, 30_000, |_| 0);
    assert!(bytes.len() < 5_000);
    refused_as_open(&bytes, "object stream overlap");
    // Different offsets, but each only skips more of the space before it.
    let bytes = with_object_stream(300, 300, 30_000, |k| k);
    refused_as_open(&bytes, "object stream overlap");
    // One entry, whatever the size, is how it should be.
    let bytes = with_object_stream(1, 0, 3_000_000, |_| 0);
    read(Input::Bytes(&bytes), &Options::default()).unwrap();
}

#[test]
fn an_escaped_first_key_hides_no_object_stream() {
    let mut bytes = with_object_stream(300, 0, 30_000, |_| 0);
    // As long as before, so the offsets stay right.
    let at = bytes
        .windows(12)
        .position(|w| w == b"/Type/ObjStm")
        .unwrap();
    bytes[at..at + 12].copy_from_slice(b"            ");
    let first = bytes.windows(6).position(|w| w == b"/First").unwrap();
    bytes.copy_within(at + 12..first, at + 10);
    bytes[first - 2..first + 6].copy_from_slice(b"/#46irst");
    refused_as_open(&bytes, "object stream overlap");
}

#[test]
fn an_overlapping_object_stream_is_refused_when_encrypted_too() {
    let mut doc = Document::load_mem(&pdf(1, |_, _| {})).unwrap();
    doc.add_object(object_stream(300, 0, 30_000, |_| 0));
    let bytes = spelled(encrypted(doc, false));
    refused_as_open(&bytes, "object stream overlap");
}

#[test]
fn an_ordinary_encrypted_pdf_is_read() {
    let plain = pdf(30, |_, _| {});
    let want = text(&read(Input::Bytes(&plain), &Options::default()).unwrap());
    for modern in [false, true] {
        let bytes = encrypted(Document::load_mem(&plain).unwrap(), modern);
        let got = text(&read(Input::Bytes(&bytes), &Options::default()).unwrap());
        assert_eq!(got, want, "modern {modern}");
    }
}

#[test]
fn encrypted_objects_sharing_one_end_are_refused() {
    // GHSA-8vv4-5gpm-x2m7: lopdf copies each object up to the next `endobj`
    // before it looks at the password.
    let build = |n: usize, key: &str| {
        let mut out = b"%PDF-1.5\n".to_vec();
        let mut offsets = vec![out.len()];
        let zeros = "0".repeat(64);
        out.extend(
            format!(
                "1 0 obj\n<< /Filter /Standard /V 2 /R 3 /Length 128 /P -4 \
                 /O <{zeros}> /U <{zeros}> >>\nendobj\n"
            )
            .bytes(),
        );
        for id in 2..=n {
            offsets.push(out.len());
            out.extend(format!("{id} 0 obj\n1\n").bytes());
        }
        out.extend(vec![b' '; 100_000]);
        out.extend(b"\nendobj\n");
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", n + 1).bytes());
        for at in offsets {
            out.extend(format!("{at:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 2 0 R {key} 1 0 R /ID [<01> <01>] >>\n\
                 startxref\n{xref}\n%%EOF\n",
                n + 1
            )
            .bytes(),
        );
        out
    };
    refused_as_open(&build(400, "/Encrypt"), "encrypted objects overlap");
    refused_as_open(&build(400, "/#45ncryp#74"), "encrypted objects overlap");
    // Not encrypted, nothing is copied, and the load is not refused for it.
    match read(Input::Bytes(&build(400, "/Other")), &Options::default()) {
        Err(Error::Open(message)) => assert!(!message.contains("overlap"), "{message}"),
        other => drop(other),
    }
}

/// A PDF whose page has `fonts` fonts, all with this `/ToUnicode` CMap body.
fn with_cmap(fonts: usize, body: &str) -> Vec<u8> {
    let cmap = format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{body}\n\
         endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n"
    );
    pdf(1, |doc, page| {
        let cmap = doc.add_object(Stream::new(dictionary! {}, cmap.clone().into_bytes()));
        let mut dict = lopdf::Dictionary::new();
        for n in 1..=fonts {
            let font = dictionary! {
                "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
                "ToUnicode" => cmap,
            };
            dict.set(format!("F{n}"), doc.add_object(font));
        }
        page.set("Resources", dictionary! { "Font" => dict });
    })
}

#[test]
fn a_cmap_of_billions_of_codes_is_refused() {
    // GHSA-j8wj-j538-pqvm: lopdf would walk every one of them.
    let range = |line: &str| format!("1 beginbfrange\n{line}\nendbfrange");
    for line in [
        "<00000000> <FFFFFFFF> <0041>",
        "<00000000> <FFFFFFFF> [<0041> <0042>]",
        "<0000> <0001> <0041> %>\n<00000000> <FFFFFFFF> <0041>",
    ] {
        refused_as_open(&with_cmap(1, &range(line)), "/ToUnicode");
    }
    // Few codes, but each with a target of 256 units.
    let wide = format!("<0000> <FFFF> <{}>", "0041".repeat(256));
    refused_as_open(&with_cmap(1, &range(&wide)), "/ToUnicode");
}

#[test]
fn a_cmap_of_every_code_is_read_until_a_page_has_too_many() {
    let every = "1 beginbfrange\n<0000> <FFFF> <0000>\nendbfrange";
    read(Input::Bytes(&with_cmap(8, every)), &Options::default()).unwrap();
    refused_as_open(&with_cmap(65, every), "one page's fonts");
}

#[test]
fn a_range_at_the_top_of_the_codes_does_not_overflow() {
    let top = "2 beginbfrange\n<FFFFFFFF> <FFFFFFFF> <0041>\n\
               <FFFFFFFF> <FFFFFFFF> [<0041> <0042>]\nendbfrange";
    // The map says nothing about the page's text, so this is the right answer.
    assert_eq!(
        read(Input::Bytes(&with_cmap(1, top)), &Options::default()).unwrap_err(),
        Error::UndecodableFonts
    );
}

/// A PDF from raw objects, and a table that lists `entries`, from object 1 on.
fn raw_pdf(objects: &[u8], entries: &[usize]) -> Vec<u8> {
    let mut out = objects.to_vec();
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", entries.len() + 1).bytes());
    for at in entries {
        out.extend(format!("{at:010} 00000 n \n").bytes());
    }
    let size = entries.len() + 1;
    out.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes(),
    );
    out
}

/// A catalog without pages, and where it starts.
fn catalog() -> (Vec<u8>, usize) {
    let mut out = b"%PDF-1.5\n".to_vec();
    let at = out.len();
    out.extend(b"1 0 obj\n<< /Type /Catalog >>\nendobj\n");
    (out, at)
}

const SHARED: &str = "share the same bytes";

/// Neither `read` nor `inspect` finds shared bytes in it.
fn not_shared(pdf: &[u8]) {
    let opts = Options::default();
    for error in [
        read(Input::Bytes(pdf), &opts).err(),
        paginaverto::inspect(Input::Bytes(pdf), &opts).err(),
    ] {
        let message = error.map(|e| e.to_string()).unwrap_or_default();
        assert!(!message.contains(SHARED), "{message}");
    }
}

#[test]
fn a_table_naming_one_object_many_times_is_refused() {
    let (mut objects, root) = catalog();
    let big = objects.len();
    objects.extend(format!("2 0 obj\n[ {}]\nendobj\n", "1 ".repeat(50_000)).bytes());
    let mut entries = vec![root];
    entries.extend([big; 300]);
    refused_as_open(&raw_pdf(&objects, &entries), SHARED);
    not_shared(&raw_pdf(&objects, &[root, big]));
    // Junk before the header moves every offset.
    let mut shifted = b"junk\n".to_vec();
    shifted.extend(raw_pdf(&objects, &entries));
    refused_as_open(&shifted, SHARED);
    // Unused entries that some writers leave pointing at the header.
    let mut entries = vec![root, big];
    entries.extend([0; 300]);
    not_shared(&raw_pdf(&objects, &entries));
}

#[test]
fn a_table_kept_in_a_stream_is_counted_too() {
    let build = |copies: usize| {
        let (mut out, root) = catalog();
        let big = out.len();
        out.extend(format!("2 0 obj\n[ {}]\nendobj\n", "1 ".repeat(50_000)).bytes());
        let xref = out.len();
        let mut rows = vec![0; 5];
        for at in std::iter::once(root).chain(std::iter::repeat_n(big, copies)) {
            rows.push(1);
            rows.extend((at as u32).to_be_bytes());
        }
        let mut table = Stream::new(
            dictionary! {
                "Size" => copies as i64 + 2, "Root" => Object::Reference((1, 0)),
                "W" => vec![1.into(), 4.into(), 0.into()],
            },
            rows,
        );
        table.compress().unwrap();
        // Its dictionary, as lopdf writes it. Typed `XRef`, it would not.
        let mut doc = Document::with_version("1.5");
        let data = table.content.clone();
        doc.add_object(table);
        let mut saved = Vec::new();
        doc.save_to(&mut saved).unwrap();
        let start = saved.windows(2).position(|w| w == b"<<").unwrap();
        let end = saved.windows(6).position(|w| w == b"stream").unwrap();
        out.extend(b"9 0 obj\n");
        out.extend(&saved[start..end]);
        out.extend(b"stream\n");
        out.extend(data);
        out.extend(format!("\nendstream\nendobj\nstartxref\n{xref}\n%%EOF\n").bytes());
        out
    };
    let bytes = build(3_000);
    assert!(bytes.len() < 110_000);
    refused_as_open(&bytes, SHARED);
    not_shared(&build(1));
}

#[test]
fn objects_lying_inside_each_other_are_refused() {
    let tail = "A".repeat(100_000);
    // Each stream's data holds all the streams after it.
    let nested = |n: usize, by_reference: bool| {
        let (mut out, root) = catalog();
        let mut entries = vec![root];
        let head = |id: usize, length: usize| {
            if by_reference {
                format!("{id} 0 obj\n<< /Length {} 0 R >>\nstream\n", id + n)
            } else {
                format!("{id} 0 obj\n<< /Length {length:07} >>\nstream\n")
            }
        };
        let sizes: Vec<usize> = (2..n + 2).map(|id| head(id, 0).len()).collect();
        let mut lengths = Vec::new();
        for id in 2..n + 2 {
            let length = sizes[id - 1..].iter().sum::<usize>() + tail.len();
            lengths.push(length);
            entries.push(out.len());
            out.extend(head(id, length).bytes());
        }
        out.extend(tail.bytes());
        out.extend(b"\nendstream\nendobj\n");
        if by_reference {
            for (id, length) in (n + 2..).zip(lengths) {
                entries.push(out.len());
                out.extend(format!("{id} 0 obj\n{length}\nendobj\n").bytes());
            }
        }
        raw_pdf(&out, &entries)
    };
    for by_reference in [false, true] {
        refused_as_open(&nested(300, by_reference), SHARED);
        not_shared(&nested(1, by_reference));
    }
    // Headers in one comment, all in front of the same value.
    let (mut out, root) = catalog();
    let mut entries = vec![root];
    for id in 2..302 {
        entries.push(out.len());
        out.extend(format!("{id} 0 obj %").bytes());
    }
    out.extend(format!("\n({tail})\nendobj\n").bytes());
    refused_as_open(&raw_pdf(&out, &entries), SHARED);
}

#[test]
fn cancelled_before_it_starts() {
    let opts = Options::default();
    opts.cancel.cancel();
    assert_eq!(
        read(Input::Bytes(&pdf(3, |_, _| {})), &opts).unwrap_err(),
        Error::Cancelled
    );
}

#[test]
fn cancelled_halfway_stops_reading() {
    for threads in [1, 4] {
        let cancel = Cancel::new();
        let seen = Arc::new(Mutex::new(0));
        let mut opts = Options::default();
        opts.threads = Some(threads);
        opts.cancel = cancel.clone();
        let count = seen.clone();
        opts.progress = Some(Progress::new(move |p| {
            *count.lock().unwrap() = p.done;
            if p.done == 5 {
                cancel.cancel();
            }
        }));
        assert_eq!(
            read(Input::Bytes(&pdf(400, |_, _| {})), &opts).unwrap_err(),
            Error::Cancelled
        );
        assert!(*seen.lock().unwrap() < 400, "threads {threads}");
    }
}

#[test]
fn progress_counts_every_page_once() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut opts = Options::default();
    opts.threads = Some(4);
    let log = seen.clone();
    opts.progress = Some(Progress::new(move |p| log.lock().unwrap().push(p)));
    read(Input::Bytes(&pdf(50, |_, _| {})), &opts).unwrap();

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 50);
    assert!(seen.iter().enumerate().all(|(i, p)| p.done == i + 1));
    assert!(seen.iter().all(|p| p.total == 50));
    let mut pages: Vec<_> = seen.iter().map(|p| p.page).collect();
    pages.sort_unstable();
    assert_eq!(pages, (1..=50).collect::<Vec<u32>>());
}

#[test]
fn a_panicking_reporter_comes_back_as_an_error() {
    let mut opts = Options::default();
    opts.threads = Some(4);
    opts.progress = Some(Progress::new(|_| panic!("reporter failed")));
    let error = read(Input::Bytes(&pdf(50, |_, _| {})), &opts).unwrap_err();
    assert_eq!(error, Error::Internal("reporter failed".into()));
}

#[test]
fn the_thread_count_does_not_change_the_output() {
    let bytes = pdf(120, |_, _| {});
    let run = |threads| {
        let mut opts = Options::default();
        opts.threads = Some(threads);
        text(&read(Input::Bytes(&bytes), &opts).unwrap())
    };
    let one = run(1);
    let words = one.iter().map(|p| p.split(' ').count()).sum::<usize>();
    assert!(words > 120 * 40, "{words} words");
    for threads in [0, 2, 3, 8, 1000] {
        assert_eq!(run(threads), one, "threads {threads}");
    }
}

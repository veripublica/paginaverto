//! The text layer: classify the document, then pull each page's text with
//! font size and position, and its images.

use std::collections::HashMap;

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Encoding, Object, ObjectId, Stream};

use crate::document::{BlockBox, Figure, PageProblem, Run as TextRun};
use crate::parallel::Pool;
use crate::{Error, TextSource};

// ---------------------------------------------------------------------------
// The document's kind

/// Which path a document takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A real text layer: born-digital, or a scan with embedded OCR text.
    TextLayer,
    /// Image pages with (almost) no text layer: needs OCR.
    Scan,
}

/// A page counts as having text when its text-showing operators carry at
/// least this many string bytes.
pub(crate) const TEXT_FLOOR: usize = 100;

/// A text layer on at least half the pages makes the document `TextLayer`.
/// A document with no pages is a `Scan`.
pub(crate) fn classify(
    doc: &Document,
    pages: &[(u32, ObjectId)],
    pool: &Pool<'_>,
) -> Result<Kind, Error> {
    if pages.is_empty() {
        return Ok(Kind::Scan);
    }
    let with_text = pool
        .map(pages, None, |_, id| shown_bytes(doc, id) >= TEXT_FLOOR)?
        .into_iter()
        .filter(|&has_text| has_text)
        .count();
    Ok(if with_text * 2 >= pages.len() {
        Kind::TextLayer
    } else {
        Kind::Scan
    })
}

/// Bytes of string operands to `Tj`, `'`, `"` and `TJ`, undecoded. Robust
/// where decoding fails (composite fonts), so it only tells presence.
pub(crate) fn shown_bytes(doc: &Document, page_id: ObjectId) -> usize {
    let Ok(content) = Content::decode(&doc.get_page_content(page_id)) else {
        return 0;
    };
    let mut n = 0;
    for op in &content.operations {
        match op.operator.as_str() {
            "Tj" | "'" | "\"" => {
                n += op
                    .operands
                    .iter()
                    .filter_map(|o| o.as_str().ok())
                    .map(<[u8]>::len)
                    .sum::<usize>();
            }
            "TJ" => {
                if let Some(Ok(arr)) = op.operands.first().map(Object::as_array) {
                    n += arr
                        .iter()
                        .filter_map(|o| o.as_str().ok())
                        .map(<[u8]>::len)
                        .sum::<usize>();
                }
            }
            _ => {}
        }
    }
    n
}

/// A born-digital document: fewer than half its pages carry a full-page
/// image. Its images are real figures; a scan's images are the pages.
pub(crate) fn is_born_digital(doc: &Document) -> bool {
    let pages = doc.get_pages();
    if pages.is_empty() {
        return false;
    }
    let scanned = pages
        .values()
        .filter(|&&id| has_full_page_image(doc, id))
        .count();
    scanned * 2 < pages.len()
}

/// Pixels above which an image counts as a whole page.
const FULL_PAGE_PIXELS: i64 = 400_000;

/// Does the page carry an image of about a page's worth of pixels?
pub(crate) fn has_full_page_image(doc: &Document, page_id: ObjectId) -> bool {
    resources(doc, page_id)
        .is_some_and(|res| images(doc, res).any(|s| pixel_area(s) > FULL_PAGE_PIXELS))
}

// ---------------------------------------------------------------------------
// One page's text

/// A piece of text with an italic mark per character, kept through every step
/// that changes the text. The text itself never depends on the marks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Marked {
    pub text: String,
    /// One per character of `text`.
    pub italic: Vec<bool>,
}

impl Marked {
    pub fn plain(text: String) -> Marked {
        let italic = vec![false; text.chars().count()];
        Marked { text, italic }
    }

    fn push(&mut self, text: &str, italic: bool) {
        self.text.push_str(text);
        self.italic.extend(text.chars().map(|_| italic));
    }

    /// What [`squash`] does to the text. A kept space is italic only between
    /// two italic characters.
    pub fn squashed(&self) -> Marked {
        let mut out = Marked::default();
        let mut space = false;
        let mut last = false;
        for (c, &italic) in self.text.chars().zip(&self.italic) {
            if is_noncharacter(c) {
                continue;
            }
            if c.is_whitespace() {
                space = !out.text.is_empty();
                continue;
            }
            if space {
                out.text.push(' ');
                out.italic.push(last && italic);
                space = false;
            }
            out.text.push(c);
            out.italic.push(italic);
            last = italic;
        }
        out
    }

    /// Joins `other` after this one with a space between them.
    pub fn join(&mut self, other: &Marked) {
        if !self.text.is_empty() {
            let both = self.italic.last() == Some(&true) && other.italic.first() == Some(&true);
            self.text.push(' ');
            self.italic.push(both);
        }
        self.text.push_str(&other.text);
        self.italic.extend_from_slice(&other.italic);
    }

    /// The text without these byte ranges.
    pub fn without(&self, cut: &[std::ops::Range<usize>]) -> Marked {
        let mut out = Marked::default();
        let mut cut = cut.iter().peekable();
        for ((at, c), &italic) in self.text.char_indices().zip(&self.italic) {
            while cut.peek().is_some_and(|r| r.end <= at) {
                cut.next();
            }
            if !cut.peek().is_some_and(|r| r.contains(&at)) {
                out.text.push(c);
                out.italic.push(italic);
            }
        }
        out
    }

    /// The text as runs of one style each.
    pub fn runs(&self) -> Vec<TextRun> {
        let mut runs: Vec<TextRun> = Vec::new();
        for (c, &italic) in self.text.chars().zip(&self.italic) {
            match runs.last_mut() {
                Some(run) if run.italic == italic => run.text.push(c),
                _ => runs.push(TextRun {
                    text: c.to_string(),
                    italic,
                }),
            }
        }
        runs
    }
}

/// A block of a page's text, about one paragraph.
#[derive(Debug, Clone, Default)]
pub(crate) struct TextBlock {
    pub text: Marked,
    /// Where it sits, when the reading knows.
    pub place: Option<BlockBox>,
}

impl TextBlock {
    pub fn plain(text: String) -> TextBlock {
        TextBlock {
            text: Marked::plain(text),
            place: None,
        }
    }

    pub fn str(&self) -> &str {
        &self.text.text
    }
}

/// A page's text, ready for the structure step.
#[derive(Debug, Clone)]
pub(crate) struct Page {
    /// The page number, from 1.
    pub number: u32,
    /// Text blocks, about one per paragraph, whitespace-normalised.
    pub blocks: Vec<TextBlock>,
    /// No full-page image on this page: its typography is clean, so the
    /// font-size heading signal can be trusted.
    pub born_digital: bool,
    /// Letters-only texts shown in a notably large font (heading candidates).
    pub big_font: Vec<String>,
    /// The page's figures, in document order, each with where it sits when
    /// that is known: so far only for a page image kept whole.
    pub figures: Vec<(Figure, Vec<BlockBox>)>,
    /// Its visible size in points.
    pub size: (f32, f32),
    /// Where its text came from.
    pub source: TextSource,
    /// What went wrong on it.
    pub problems: Vec<PageProblem>,
    /// Page 1 is a cover: its picture. The page then has no blocks or figures.
    pub cover: Option<Figure>,
}

impl Default for Page {
    fn default() -> Page {
        Page {
            number: 1,
            blocks: Vec::new(),
            born_digital: false,
            big_font: Vec::new(),
            figures: Vec::new(),
            size: (0.0, 0.0),
            source: TextSource::None,
            problems: Vec::new(),
            cover: None,
        }
    }
}

/// Read one text-layer page. `with_figures` is decided once per document
/// (see [`is_born_digital`]).
pub(crate) fn page(
    doc: &Document,
    page_id: ObjectId,
    page_num: u32,
    with_figures: bool,
    max_image_pixels: u64,
) -> Page {
    let born_digital = !has_full_page_image(doc, page_id);
    let frame = Frame::of(doc, page_id);
    let mut big_font = Vec::new();
    let blocks = if born_digital {
        // Ours knows the page's geometry, so its lines and paragraphs are
        // the better ones; lopdf's is the fallback where ours reads badly.
        // Ours runs anyway, for the font-size signal.
        let runs = runs(doc, page_id);
        big_font = big_font_texts(&runs);
        let ours = blocks_from_runs(&runs, page_num, &frame);
        let theirs = lopdf_blocks(doc, page_id, page_num);
        if reads_worse(&ours, &theirs) {
            theirs
        } else {
            ours
        }
    } else {
        // A scan with an OCR text layer: lopdf reads those layers well; ours
        // is the fallback when it finds nothing, or when a layer placed word
        // by word comes out of lopdf one word to a line.
        let theirs = lopdf_blocks(doc, page_id, page_num);
        if theirs.is_empty() || word_by_word(&theirs) {
            let ours = blocks_from_runs(&runs(doc, page_id), page_num, &frame);
            if theirs.is_empty() || !reads_worse(&ours, &theirs) {
                ours
            } else {
                theirs
            }
        } else {
            theirs
        }
    };
    if page_num == 1
        && !born_digital
        && let Some(cover) = cover(doc, page_id, &blocks, max_image_pixels)
    {
        return Page {
            number: page_num,
            size: frame.size(),
            cover: Some(cover),
            ..Page::default()
        };
    }
    let figures: Vec<(Figure, Vec<BlockBox>)> = if with_figures {
        figures(doc, page_id, max_image_pixels)
            .into_iter()
            .map(|f| (f, Vec::new()))
            .collect()
    } else if !born_digital && blocks.is_empty() {
        // A scan with a text layer: its page images are the pages, not figures.
        // One whose layer holds no text is a cover or a plate, and its image
        // is the content, so it is kept.
        layered_figure(doc, page_id, max_image_pixels)
            .or_else(|| {
                largest_image(doc, page_id)
                    .filter(|image| is_whole_page_picture(doc, image, max_image_pixels))
                    .and_then(|image| figure(doc, image, max_image_pixels))
            })
            .map(|f| {
                let (width, height) = frame.size();
                let whole = BlockBox {
                    page: page_num,
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                };
                (f, vec![whole])
            })
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    // The image of a text-less page that is kept as a figure is not lost.
    let image_kept = !born_digital && blocks.is_empty() && !figures.is_empty();
    let (source, problems) = if !blocks.is_empty() {
        let source = if born_digital {
            TextSource::TextLayer
        } else {
            TextSource::EmbeddedOcr
        };
        (source, Vec::new())
    } else if born_digital || image_kept {
        (TextSource::None, Vec::new())
    } else {
        let format =
            largest_image(doc, page_id).and_then(|i| undecodable_format(doc, i, max_image_pixels));
        let problem = match format {
            Some(_) => PageProblem::UndecodableImage(format),
            None => PageProblem::ImageNotRead,
        };
        (TextSource::None, vec![problem])
    };
    Page {
        number: page_num,
        blocks,
        born_digital,
        big_font,
        figures,
        size: frame.size(),
        source,
        problems,
        cover: None,
    }
}

/// Text on a cover that is a picture: its OCR layer, what OCR reads on it, or
/// none. Of 14 covers in 18 local PDFs, the most held 92 characters; a page of
/// a book holds about 1,500.
const MAX_COVER_TEXT: usize = 300;

/// Page 1 as a cover: its picture, when a page image fills it, no text is drawn
/// over it (a scan's OCR layer is invisible), little text is under it, and it
/// holds more than paper. A cover made of pieces, with its lettering set in
/// fonts over them, has no one picture to give, and stays as it is.
fn cover(
    doc: &Document,
    page_id: ObjectId,
    blocks: &[TextBlock],
    max_image_pixels: u64,
) -> Option<Figure> {
    if !is_cover_text(blocks) || has_visible_text(doc, page_id) {
        return None;
    }
    cover_picture(doc, page_id, max_image_pixels)
}

/// Is this little enough text for a cover: its OCR layer, or what OCR reads?
pub(crate) fn is_cover_text(blocks: &[TextBlock]) -> bool {
    let text: usize = blocks.iter().map(|b| b.text.text.chars().count()).sum();
    text <= MAX_COVER_TEXT
}

/// The picture of a page that is one: its layers put together, or its page
/// image.
pub(crate) fn cover_picture(
    doc: &Document,
    page_id: ObjectId,
    max_image_pixels: u64,
) -> Option<Figure> {
    layered_figure(doc, page_id, max_image_pixels).or_else(|| {
        largest_image(doc, page_id)
            .filter(|image| is_whole_page_picture(doc, image, max_image_pixels))
            .and_then(|image| figure(doc, image, max_image_pixels))
    })
}

/// Does the page draw text that shows? Not text in render mode 3 (neither
/// filled nor stroked) or 7 (only a clip), nor text a full-page image is drawn
/// over afterwards: those are the two ways scans lay their OCR layer under the
/// picture. On page 1 of 18 local PDFs, 6 did the first and 1 the second; 2
/// set lettering in fonts over the picture.
fn has_visible_text(doc: &Document, page_id: ObjectId) -> bool {
    let Ok(content) = Content::decode(&doc.get_page_content(page_id)) else {
        return false;
    };
    let xobjects = resources(doc, page_id)
        .and_then(|res| res.get(b"XObject").ok())
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok());
    let covers_page = |name: &[u8]| {
        xobjects
            .and_then(|x| x.get(name).ok())
            .and_then(|o| deref(doc, o))
            .and_then(|o| o.as_stream().ok())
            .is_some_and(|s| {
                s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Image")
                    && pixel_area(s) > FULL_PAGE_PIXELS
                    && !s.dict.has(b"SMask")
                    && !s.dict.has(b"Mask")
            })
    };
    let mut mode = 0;
    let mut saved = Vec::new();
    let mut shown = false;
    for op in &content.operations {
        match op.operator.as_str() {
            "q" => saved.push(mode),
            "Q" => mode = saved.pop().unwrap_or(0),
            "Tr" => {
                mode = op
                    .operands
                    .first()
                    .and_then(|o| o.as_i64().ok())
                    .unwrap_or(0)
            }
            "Tj" | "'" | "\"" | "TJ" if mode != 3 && mode != 7 => {
                let any = |o: &Object| matches!(o, Object::String(b, _) if !b.is_empty());
                shown |= op.operands.iter().any(|o| match o {
                    Object::Array(a) => a.iter().any(any),
                    o => any(o),
                });
            }
            "Do" if op
                .operands
                .first()
                .and_then(|o| o.as_name().ok())
                .is_some_and(covers_page) =>
            {
                shown = false;
            }
            _ => {}
        }
    }
    shown
}

/// The visible part of a page, and how it is turned.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    /// `/CropBox`, else `/MediaBox`: left, bottom, right, top.
    edges: Option<[f32; 4]>,
    /// `/Rotate`, 0, 90, 180 or 270.
    turn: i64,
}

impl Frame {
    pub fn of(doc: &Document, id: ObjectId) -> Frame {
        let rect = |key: &[u8]| {
            let a = inherited(doc, id, key)?.as_array().ok()?;
            let mut out = [0.0_f32; 4];
            if a.len() != 4 {
                return None;
            }
            for (slot, v) in out.iter_mut().zip(a) {
                *slot = deref(doc, v)?.as_float().ok()?;
            }
            Some([
                out[0].min(out[2]),
                out[1].min(out[3]),
                out[0].max(out[2]),
                out[1].max(out[3]),
            ])
        };
        Frame {
            edges: rect(b"CropBox").or_else(|| rect(b"MediaBox")),
            turn: inherited(doc, id, b"Rotate")
                .and_then(|o| o.as_i64().ok())
                .unwrap_or(0)
                .rem_euclid(360),
        }
    }

    /// A page of this width and height in points, unturned: a page image's.
    #[cfg_attr(not(feature = "ocr"), allow(dead_code))]
    pub fn sized(width: f32, height: f32) -> Frame {
        Frame {
            edges: Some([0.0, 0.0, width, height]),
            turn: 0,
        }
    }

    /// The visible width and height, after the rotation.
    pub fn size(&self) -> (f32, f32) {
        let Some([x0, y0, x1, y1]) = self.edges else {
            return (0.0, 0.0);
        };
        let (w, h) = (x1 - x0, y1 - y0);
        if self.turn % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// A rectangle in the page's own space, as the reader sees it: from the
    /// top left of the visible page, after the rotation.
    fn place(&self, page: u32, x0: f32, y0: f32, x1: f32, y1: f32) -> Option<BlockBox> {
        let [left, bottom, right, top] = self.edges?;
        let turned = |x: f32, y: f32| match self.turn {
            90 => (y - bottom, x - left),
            180 => (right - x, y - bottom),
            270 => (top - y, right - x),
            _ => (x - left, top - y),
        };
        let (ax, ay) = turned(x0, y0);
        let (bx, by) = turned(x1, y1);
        Some(BlockBox {
            page,
            x: ax.min(bx),
            y: ay.min(by),
            width: (ax - bx).abs(),
            height: (ay - by).abs(),
        })
    }

    /// A rectangle in pixels of a page-filling image, on an unturned page. A
    /// turned page shows the image turned, and its reading is not to be trusted
    /// for position.
    #[cfg_attr(not(feature = "ocr"), allow(dead_code))]
    pub fn place_pixels(
        &self,
        page: u32,
        image: (i64, i64),
        (x, y, w, h): (f32, f32, f32, f32),
    ) -> Option<BlockBox> {
        let [left, bottom, right, top] = self.edges?;
        if self.turn != 0 || image.0 <= 0 || image.1 <= 0 {
            return None;
        }
        let sx = (right - left) / image.0 as f32;
        let sy = (top - bottom) / image.1 as f32;
        Some(BlockBox {
            page,
            x: x * sx,
            y: y * sy,
            width: w * sx,
            height: h * sy,
        })
    }
}

/// Are most of these blocks a single word? Text no reader would call lines.
fn word_by_word(blocks: &[TextBlock]) -> bool {
    let single = blocks
        .iter()
        .filter(|b| b.str().split_whitespace().nth(1).is_none())
        .count();
    blocks.len() >= 10 && single * 2 > blocks.len()
}

/// Should `ours` give way to `theirs`? Only for a clear reason: it lost a
/// good part of the letters, or holds clearly more missed spaces. A lower
/// glue score alone is no reason, because it does not see split words and
/// paragraphs.
fn reads_worse(ours: &[TextBlock], theirs: &[TextBlock]) -> bool {
    let (ours_glue, ours_letters) = glue_score(ours);
    let (theirs_glue, theirs_letters) = glue_score(theirs);
    // `glue_score` gives letters as a negative, for its ordering.
    let lost_letters = (-ours_letters) * 10 < (-theirs_letters) * 9;
    lost_letters || ours_glue > theirs_glue.saturating_add(GLUE_MARGIN)
}

/// How much more glued (per mille of letters) our text must read than lopdf's
/// before lopdf's is taken.
const GLUE_MARGIN: u32 = 20;

/// How badly text reads: the share (per mille) of letters in implausibly
/// long words (18+ letters: a missed space), then more letters is better.
/// Lower wins; no text at all loses to anything.
fn glue_score(blocks: &[TextBlock]) -> (u32, i64) {
    let (mut letters, mut glued) = (0usize, 0usize);
    for word in blocks.iter().flat_map(|b| b.str().split_whitespace()) {
        let n = word.chars().filter(|c| c.is_alphabetic()).count();
        letters += n;
        if n >= 18 {
            glued += n;
        }
    }
    if letters == 0 {
        return (u32::MAX, 0);
    }
    ((glued * 1000 / letters) as u32, -(letters as i64))
}

/// lopdf's own `extract_text`, one block per non-empty line. Not asked at
/// all on a page with a composite font lopdf cannot map to Unicode: it would
/// return the raw glyph codes as letters.
fn lopdf_blocks(doc: &Document, page_id: ObjectId, page_num: u32) -> Vec<TextBlock> {
    let unreadable = fonts(doc, page_id).iter().any(|(_, d)| {
        d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type0".as_slice())
            && !matches!(
                d.get_font_encoding(doc),
                Ok(Encoding::UnicodeMapEncoding(_))
            )
    });
    if unreadable {
        return Vec::new();
    }
    doc.extract_text(&[page_num])
        .unwrap_or_default()
        .lines()
        .map(squash)
        .filter(|l| !l.is_empty())
        .map(TextBlock::plain)
        .collect()
}

/// Collapse every run of whitespace to one space and trim, and drop Unicode
/// noncharacters: a symbol font's `/ToUnicode` can map glyphs to U+FFFE or
/// U+FFFF when it has no character for them, and they are no text.
pub(crate) fn squash(s: &str) -> String {
    let kept: String = s.chars().filter(|&c| !is_noncharacter(c)).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_noncharacter(c: char) -> bool {
    let c = u32::from(c);
    (0xFDD0..=0xFDEF).contains(&c) || c & 0xFFFE == 0xFFFE
}

/// Letters only, lowercased, words single-spaced: for matching text across
/// pages and against large-font runs. The four Turkish i's fold into one, so
/// that "KAPI" and "Kapı", or "BİRİNCİ" and "Birinci", match whatever the
/// language.
pub(crate) fn letters_only(s: &str) -> String {
    let mapped: String = s
        .chars()
        .map(|c| match c {
            'İ' | 'I' | 'ı' => 'i',
            c if c.is_alphabetic() => c.to_lowercase().next().unwrap_or(c),
            _ => ' ',
        })
        .collect();
    squash(&mapped)
}

// ---------------------------------------------------------------------------
// Positioned runs: our own reading of the content stream

/// One shown string with its rendered geometry.
#[derive(Debug, Clone)]
struct Run {
    text: String,
    /// Rendered size: text-space size × the matrix's vertical scale.
    font_size: f32,
    /// Device-space start x.
    x: f32,
    /// Device-space end x, from the glyphs' real widths.
    end_x: f32,
    y: f32,
    /// Shown in an italic font.
    italic: bool,
}

/// A 2D affine matrix `[a b c d e f]`, PDF's row-vector convention.
type Mat = [f32; 6];
const IDENTITY: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a` then `b`.
fn mul(a: Mat, b: Mat) -> Mat {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn translate(tx: f32, ty: f32) -> Mat {
    [1.0, 0.0, 0.0, 1.0, tx, ty]
}

fn num(o: &Object) -> f32 {
    o.as_float().unwrap_or(0.0)
}

fn mat(a: &[Object]) -> Mat {
    [
        num(&a[0]),
        num(&a[1]),
        num(&a[2]),
        num(&a[3]),
        num(&a[4]),
        num(&a[5]),
    ]
}

/// Walk the page's content stream with the graphics and text state, and
/// record every shown string.
fn runs(doc: &Document, page_id: ObjectId) -> Vec<Run> {
    let mut out = Vec::new();
    let Ok(content) = Content::decode(&doc.get_page_content(page_id)) else {
        return out;
    };
    let fonts = page_fonts(doc, page_id);

    let mut ctm = IDENTITY;
    let mut tm = IDENTITY;
    let mut tlm = IDENTITY;
    let mut ts = TextState::default();
    let mut font: Option<&Font> = None;
    let mut saved: Vec<(Mat, TextState, Option<&Font>)> = Vec::new();

    // Showing text advances the text matrix, so the next run starts where
    // this one ended.
    let show = |out: &mut Vec<Run>,
                tm: &mut Mat,
                ctm: Mat,
                ts: TextState,
                font: Option<&Font>,
                bytes: &[u8]| {
        let shown = decode(font, bytes);
        let width = ts.width(&shown);
        let italic = font.is_some_and(|f| f.italic);
        push(out, *tm, ctm, ts.size, shown.text, width, italic);
        *tm = mul(translate(width, 0.0), *tm);
    };

    for op in &content.operations {
        let a = &op.operands;
        match op.operator.as_str() {
            "q" => saved.push((ctm, ts, font)),
            "Q" => {
                if let Some((m, t, f)) = saved.pop() {
                    ctm = m;
                    ts = t;
                    font = f;
                }
            }
            "cm" if a.len() == 6 => ctm = mul(mat(a), ctm),
            "BT" => {
                tm = IDENTITY;
                tlm = IDENTITY;
            }
            "Tf" if a.len() == 2 => {
                ts.size = num(&a[1]);
                font = a[0].as_name().ok().and_then(|n| fonts.get(n));
            }
            "Td" if a.len() == 2 => {
                tlm = mul(translate(num(&a[0]), num(&a[1])), tlm);
                tm = tlm;
            }
            "TD" if a.len() == 2 => {
                ts.leading = -num(&a[1]);
                tlm = mul(translate(num(&a[0]), num(&a[1])), tlm);
                tm = tlm;
            }
            "Tm" if a.len() == 6 => {
                tm = mat(a);
                tlm = tm;
            }
            "TL" if a.len() == 1 => ts.leading = num(&a[0]),
            "Tc" if a.len() == 1 => ts.char_space = num(&a[0]),
            "Tw" if a.len() == 1 => ts.word_space = num(&a[0]),
            "Tz" if a.len() == 1 => ts.h_scale = num(&a[0]) / 100.0,
            "T*" => {
                tlm = mul(translate(0.0, -ts.leading), tlm);
                tm = tlm;
            }
            "Tj" if !a.is_empty() => {
                if let Ok(bytes) = a[0].as_str() {
                    show(&mut out, &mut tm, ctm, ts, font, bytes);
                }
            }
            "'" if !a.is_empty() => {
                tlm = mul(translate(0.0, -ts.leading), tlm);
                tm = tlm;
                if let Ok(bytes) = a[0].as_str() {
                    show(&mut out, &mut tm, ctm, ts, font, bytes);
                }
            }
            "\"" if a.len() == 3 => {
                ts.word_space = num(&a[0]);
                ts.char_space = num(&a[1]);
                tlm = mul(translate(0.0, -ts.leading), tlm);
                tm = tlm;
                if let Ok(bytes) = a[2].as_str() {
                    show(&mut out, &mut tm, ctm, ts, font, bytes);
                }
            }
            "TJ" if !a.is_empty() => {
                if let Ok(arr) = a[0].as_array() {
                    let mut text = String::new();
                    let mut width = 0.0_f32;
                    for el in arr {
                        match el {
                            Object::String(bytes, _) => {
                                let shown = decode(font, bytes);
                                width += ts.width(&shown);
                                text.push_str(&shown.text);
                            }
                            // A positive number moves the next glyph left. A
                            // large move right is a word space nothing shows.
                            Object::Integer(_) | Object::Real(_) => {
                                let em = -num(el) / 1000.0;
                                width += em * ts.size * ts.h_scale;
                                if em > WORD_GAP_EM && !text.ends_with(' ') {
                                    text.push(' ');
                                }
                            }
                            _ => {}
                        }
                    }
                    let italic = font.is_some_and(|f| f.italic);
                    push(&mut out, tm, ctm, ts.size, text, width, italic);
                    tm = mul(translate(width, 0.0), tm);
                }
            }
            _ => {}
        }
    }
    out
}

/// The text state that moves or scales glyphs. Part of the graphics state, so
/// `q` and `Q` save and restore it; `BT` does not reset it.
#[derive(Clone, Copy)]
struct TextState {
    size: f32,
    leading: f32,
    char_space: f32,
    word_space: f32,
    h_scale: f32,
}

impl Default for TextState {
    fn default() -> Self {
        TextState {
            size: 0.0,
            leading: 0.0,
            char_space: 0.0,
            word_space: 0.0,
            h_scale: 1.0,
        }
    }
}

impl TextState {
    /// How far a shown string moves the text position, in text space.
    fn width(&self, s: &Shown) -> f32 {
        (s.width_em * self.size
            + s.codes as f32 * self.char_space
            + s.word_spaces as f32 * self.word_space)
            * self.h_scale
    }
}

/// A gap wider than this (in em) between glyphs is a space between words.
const WORD_GAP_EM: f32 = 0.2;

/// Record a run at the current text position. `width` is its advance in text
/// space.
fn push(out: &mut Vec<Run>, tm: Mat, ctm: Mat, size: f32, text: String, width: f32, italic: bool) {
    if text.trim().is_empty() {
        return;
    }
    let m = mul(tm, ctm);
    let yscale = (m[2] * m[2] + m[3] * m[3]).sqrt();
    let xscale = (m[0] * m[0] + m[1] * m[1]).sqrt();
    out.push(Run {
        text,
        font_size: size * yscale,
        x: m[4],
        end_x: m[4] + width * xscale,
        y: m[5],
        italic,
    });
}

/// Paragraph blocks from positioned runs: lines clustered by y, runs joined
/// by their x gaps, lines merged into blocks at a large vertical gap or a
/// first-line indent.
fn blocks_from_runs(runs: &[Run], page: u32, frame: &Frame) -> Vec<TextBlock> {
    let mut runs: Vec<&Run> = runs.iter().filter(|r| !r.text.trim().is_empty()).collect();
    if runs.is_empty() {
        return Vec::new();
    }
    // Top to bottom. Stable, so equal y keeps stream order.
    runs.sort_by(|a, b| b.y.total_cmp(&a.y));

    let mut lines: Vec<Line> = Vec::new();
    let mut i = 0;
    while i < runs.len() {
        let y0 = runs[i].y;
        let tol = runs[i].font_size.max(1.0) * 0.6;
        let mut group: Vec<&Run> = Vec::new();
        while i < runs.len() && (y0 - runs[i].y).abs() <= tol {
            group.push(runs[i]);
            i += 1;
        }
        group.sort_by(|a, b| a.x.total_cmp(&b.x));
        // Many PDFs place each glyph or word as its own run; a space goes
        // where the gap from the previous run's real end exceeds 0.2 em, or
        // where either run shows a space at that edge.
        let mut text = Marked::default();
        let mut prev: Option<&Run> = None;
        for r in &group {
            let t = r.text.trim();
            if t.is_empty() {
                continue;
            }
            if prev.is_some_and(|p| {
                r.x - p.end_x > r.font_size * WORD_GAP_EM
                    || p.text.ends_with(char::is_whitespace)
                    || r.text.starts_with(char::is_whitespace)
            }) {
                text.push(" ", false);
            }
            text.push(t, r.italic);
            prev = Some(r);
        }
        let text = text.squashed();
        if text.text.is_empty() {
            continue;
        }
        lines.push(Line {
            y: y0,
            x: group.iter().map(|r| r.x).fold(f32::INFINITY, f32::min),
            end: group.iter().map(|r| r.end_x).fold(f32::MIN, f32::max),
            font: main_size(&group),
            top: group
                .iter()
                .map(|r| r.y + r.font_size * GLYPH_ABOVE)
                .fold(f32::MIN, f32::max),
            bottom: group
                .iter()
                .map(|r| r.y - r.font_size * GLYPH_BELOW)
                .fold(f32::INFINITY, f32::min),
            text,
        });
    }

    join_lines(
        &lines,
        |[x0, y0, x1, y1]| frame.place(page, x0, y0, x1, y1),
        |x| x,
    )
}

/// A line of text with its geometry. `y` grows upward.
struct Line {
    y: f32,
    x: f32,
    end: f32,
    font: f32,
    /// The top of the line's highest glyphs and the bottom of its lowest.
    top: f32,
    bottom: f32,
    text: Marked,
}

/// The font size most of a line's characters are set in; of two as common, the
/// larger. A large list number or one odd glyph does not make the line large.
fn main_size(runs: &[&Run]) -> f32 {
    let mut sizes: Vec<(f32, usize)> = Vec::new();
    for r in runs {
        let n = r.text.chars().filter(|c| !c.is_whitespace()).count();
        match sizes
            .iter_mut()
            .find(|(s, _)| (*s - r.font_size).abs() < 0.01)
        {
            Some((_, count)) => *count += n,
            None => sizes.push((r.font_size, n)),
        }
    }
    sizes
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(a.0.total_cmp(&b.0)))
        .map_or(0.0, |(s, _)| s)
}

/// Lines to paragraph blocks: a new block at a large vertical gap, a change of
/// font size or of capitals, a first-line indent, or a line that goes back up
/// the page (a new column). `place` turns a block's left, bottom, right and top
/// into a box. `align` readies an `x` for finding the left edge, where exact
/// positions would not line up.
fn join_lines(
    lines: &[Line],
    place: impl Fn([f32; 4]) -> Option<BlockBox>,
    align: impl Fn(f32) -> f32,
) -> Vec<TextBlock> {
    let mut gaps: Vec<f32> = lines
        .windows(2)
        .map(|w| w[0].y - w[1].y)
        .filter(|g| *g > 0.0)
        .collect();
    gaps.sort_by(f32::total_cmp);
    let median_gap = gaps.get(gaps.len() / 2).copied().unwrap_or(0.0);
    let left = body_left(lines.iter().map(|l| align(l.x)));
    let right = lines.iter().map(|l| l.end).fold(f32::MIN, f32::max);

    let mut blocks = Vec::new();
    let mut cur = Marked::default();
    // Left, bottom, right, top of what `cur` holds.
    let mut span = [f32::INFINITY, f32::INFINITY, f32::MIN, f32::MIN];
    let mut prev: Option<&Line> = None;
    for l in lines {
        // An indent of one font size is common: more than 0.6 of it counts. At
        // more than a whole one, a book indented by exactly that read as 98
        // paragraphs of 3,000 characters and more.
        let indented = l.x > left + l.font * 0.6;
        // Lines indented alike are one block (a quotation) while the one
        // before runs on to the margin; a short one ended its paragraph.
        let continues_indent =
            prev.is_some_and(|p| (p.x - l.x).abs() < l.font * 0.5 && p.end > right - l.font * 3.0);
        // A lower-case start continues a sentence, however far it is indented.
        let starts_lower = l.text.text.chars().next().is_some_and(char::is_lowercase);
        let new_block = cur.text.is_empty()
            || prev.is_some_and(|p| median_gap > 0.0 && p.y - l.y > median_gap * 1.6)
            || prev.is_some_and(|p| l.y > p.y + l.font)
            || prev.is_some_and(|p| (p.font - l.font).abs() > l.font.max(p.font) * 0.15)
            || prev.is_some_and(|p| mostly_caps(&p.text.text) != mostly_caps(&l.text.text))
            || (indented && !continues_indent && !starts_lower);
        if new_block {
            if !cur.text.is_empty() {
                blocks.push(TextBlock {
                    text: std::mem::take(&mut cur),
                    place: place(span),
                });
            }
            span = [f32::INFINITY, f32::INFINITY, f32::MIN, f32::MIN];
        }
        cur.join(&l.text);
        span = [
            span[0].min(l.x),
            span[1].min(l.bottom),
            span[2].max(l.end),
            span[3].max(l.top),
        ];
        prev = Some(l);
    }
    if !cur.text.is_empty() {
        blocks.push(TextBlock {
            text: cur,
            place: place(span),
        });
    }
    blocks
}

/// An OCR line's text and its box in pixels: left, top, width, height.
pub(crate) type OcrLine = (String, (f32, f32, f32, f32));

/// OCR's lines, each run of lines that share a column put top to bottom. ocrs
/// can give a line out of place, after the lines below it. A run is lines that
/// follow one another in OCR's order and overlap across by half the narrower:
/// the next column starts a new run, so columns keep OCR's order.
fn in_column_order(lines: &[OcrLine]) -> Vec<OcrLine> {
    let overlap = |a: &OcrLine, b: &OcrLine| {
        let (ax, aw) = (a.1.0, a.1.2);
        let (bx, bw) = (b.1.0, b.1.2);
        let shared = (ax + aw).min(bx + bw) - ax.max(bx);
        shared > 0.5 * aw.min(bw)
    };
    let mut out: Vec<OcrLine> = Vec::with_capacity(lines.len());
    let mut start = 0;
    for (i, line) in lines.iter().enumerate() {
        if i > 0 && !overlap(&lines[i - 1], line) {
            out[start..].sort_by(|a, b| a.1.1.total_cmp(&b.1.1));
            start = out.len();
        }
        out.push(line.clone());
    }
    out[start..].sort_by(|a, b| a.1.1.total_cmp(&b.1.1));
    out
}

/// OCR's lines as paragraph blocks. `lines` are in the order OCR gives them, each
/// with its box in the page image's pixels: left, top, width, height. A box's
/// height follows the letters a line happens to hold, so every line gets the
/// page's median as its font size; positions vary by a few pixels, so the left
/// edge is found to within half of it.
#[cfg_attr(not(feature = "ocr"), allow(dead_code))]
pub(crate) fn blocks_from_ocr(
    lines: &[OcrLine],
    page: u32,
    frame: &Frame,
    image: (i64, i64),
) -> Vec<TextBlock> {
    let lines = in_column_order(lines);
    let lines = lines.as_slice();
    let mut heights: Vec<f32> = lines.iter().map(|(_, b)| b.3).collect();
    heights.sort_by(f32::total_cmp);
    let font = heights
        .get(heights.len() / 2)
        .copied()
        .unwrap_or(1.0)
        .max(1.0);
    let mut joined: Vec<Line> = Vec::new();
    for (text, (x, y, w, h)) in lines {
        let line = Line {
            y: -(y + h),
            x: *x,
            end: x + w,
            font,
            top: -y,
            bottom: -(y + h),
            text: Marked::plain(text.clone()),
        };
        // OCR can see one row of text as two lines.
        match joined.last_mut() {
            Some(row) if (row.y - line.y).abs() < font * 0.5 && line.x > row.x => {
                row.text.join(&line.text);
                row.end = row.end.max(line.end);
                row.top = row.top.max(line.top);
                row.bottom = row.bottom.min(line.bottom);
            }
            _ => joined.push(line),
        }
    }
    let step = font / 2.0;
    join_lines(
        &joined,
        |[x0, y0, x1, y1]| frame.place_pixels(page, image, (x0, -y1, x1 - x0, y1 - y0)),
        |x| (x / step).round() * step,
    )
}

/// How far above and below the baseline a line's box reaches, in font sizes.
/// Fonts differ a little; this is about where most put their glyphs.
const GLYPH_ABOVE: f32 = 0.8;
const GLYPH_BELOW: f32 = 0.2;

/// At least 3 letters, and 85% of them capitals: how a heading can look.
pub(crate) fn mostly_caps(s: &str) -> bool {
    let (mut letters, mut upper) = (0usize, 0usize);
    for c in s.chars().filter(|c| c.is_alphabetic()) {
        letters += 1;
        upper += usize::from(c.is_uppercase());
    }
    letters >= 3 && upper as f32 / letters as f32 >= 0.85
}

/// The left edge of a page's text: the leftmost position that a tenth of its
/// lines (and at least two) share, so that one page number or outdented line
/// does not make everything else look indented.
fn body_left(xs: impl Iterator<Item = f32>) -> f32 {
    let xs: Vec<f32> = xs.collect();
    let min = xs.iter().copied().fold(f32::INFINITY, f32::min);
    let needed = (xs.len() / 10).max(2);
    let mut at: Vec<i32> = xs.iter().map(|x| x.round() as i32).collect();
    at.sort_unstable();
    at.chunk_by(|a, b| a == b)
        .find(|same| same.len() >= needed)
        .map_or(min, |same| same[0] as f32)
}

/// Letters-only texts of runs at least 1.3× the page's median font size.
fn big_font_texts(runs: &[Run]) -> Vec<String> {
    if runs.is_empty() {
        return Vec::new();
    }
    let mut sizes: Vec<f32> = runs.iter().map(|r| r.font_size).collect();
    sizes.sort_by(f32::total_cmp);
    let median = sizes[sizes.len() / 2].max(1.0);
    runs.iter()
        .filter(|r| r.font_size >= median * 1.3)
        .map(|r| letters_only(&r.text))
        .filter(|s| s.len() > 2)
        .collect()
}

// ---------------------------------------------------------------------------
// Fonts

/// How a font's shown bytes become Unicode.
enum Decoder<'a> {
    /// A simple (1-byte) font, through lopdf's encodings.
    Simple(Encoding<'a>),
    /// A font with a `/ToUnicode` CMap, parsed here.
    Cmap {
        map: HashMap<u32, String>,
        code_len: usize,
    },
}

/// A page font: its decoder and per-code glyph widths in em.
struct Font<'a> {
    decoder: Decoder<'a>,
    widths: HashMap<u32, f32>,
    default_width: f32,
    italic: bool,
}

/// The page's fonts by resource name. A font that is neither decodable by
/// CMap nor by lopdf's encodings is left out (its text then decodes as
/// UTF-8, lossily).
fn page_fonts<'a>(doc: &'a Document, page_id: ObjectId) -> HashMap<Vec<u8>, Font<'a>> {
    let mut out = HashMap::new();
    for (name, dict) in fonts(doc, page_id) {
        let subtype = dict
            .get(b"Subtype")
            .and_then(Object::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .unwrap_or_default();
        // The font's own /ToUnicode is authoritative. A simple font reads one
        // byte per code whatever the CMap declares; Type0 uses its width.
        let decoder = if let Some((map, inferred)) = to_unicode(doc, dict) {
            let code_len = if subtype == "Type0" { inferred } else { 1 };
            Decoder::Cmap { map, code_len }
        } else if let Ok(enc) = dict.get_font_encoding(doc) {
            Decoder::Simple(enc)
        } else {
            continue;
        };
        let (widths, default_width) = widths(doc, dict, &subtype);
        out.insert(
            name,
            Font {
                decoder,
                widths,
                default_width,
                italic: is_italic(doc, dict),
            },
        );
    }
    out
}

/// Is this an italic font? By its name, or by what its descriptor says: a
/// slant, or the italic flag. A composite font's descriptor is its descendant's.
fn is_italic(doc: &Document, font: &Dictionary) -> bool {
    let name = font
        .get(b"BaseFont")
        .and_then(Object::as_name)
        .map(|n| String::from_utf8_lossy(n).to_lowercase())
        .unwrap_or_default();
    if ["italic", "oblique", "kursiv"]
        .iter()
        .any(|w| name.contains(w))
    {
        return true;
    }
    let holder = font
        .get(b"DescendantFonts")
        .ok()
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_array().ok())
        .and_then(|a| a.first())
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok())
        .unwrap_or(font);
    let Some(descriptor) = holder
        .get(b"FontDescriptor")
        .ok()
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok())
    else {
        return false;
    };
    const ITALIC_FLAG: i64 = 1 << 6;
    let flagged = descriptor
        .get(b"Flags")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .is_some_and(|f| f & ITALIC_FLAG != 0);
    let slanted = descriptor
        .get(b"ItalicAngle")
        .ok()
        .and_then(|o| o.as_float().ok())
        .is_some_and(|a| a != 0.0);
    flagged || slanted
}

/// Shown bytes to text and advance.
fn decode(font: Option<&Font>, bytes: &[u8]) -> Shown {
    // Word spacing applies to the single-byte code 32 only.
    let single_byte_spaces = bytes.iter().filter(|&&b| b == 32).count();
    let Some(font) = font else {
        return Shown {
            text: String::from_utf8_lossy(bytes).into_owned(),
            width_em: bytes.len() as f32 * 0.5,
            codes: bytes.len(),
            word_spaces: single_byte_spaces,
        };
    };
    let width = |code: u32| {
        font.widths
            .get(&code)
            .copied()
            .unwrap_or(font.default_width)
    };
    match &font.decoder {
        Decoder::Simple(enc) => {
            let text = enc
                .bytes_to_string(bytes)
                .unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned());
            Shown {
                text,
                width_em: bytes.iter().map(|&b| width(u32::from(b))).sum(),
                codes: bytes.len(),
                word_spaces: single_byte_spaces,
            }
        }
        Decoder::Cmap { map, code_len } => {
            let n = (*code_len).max(1);
            let mut text = String::new();
            let mut adv = 0.0_f32;
            // A trailing partial code is malformed, and is dropped.
            for chunk in bytes.chunks_exact(n) {
                let code = chunk.iter().fold(0u32, |c, &b| (c << 8) | u32::from(b));
                if let Some(s) = map.get(&code) {
                    text.push_str(s);
                }
                adv += width(code);
            }
            Shown {
                text,
                width_em: adv,
                codes: bytes.len() / n,
                word_spaces: if n == 1 { single_byte_spaces } else { 0 },
            }
        }
    }
}

/// What a shown string came to.
struct Shown {
    text: String,
    /// The glyphs' own widths, in em.
    width_em: f32,
    /// Character codes shown; each takes the character spacing.
    codes: usize,
    /// Those that take the word spacing too.
    word_spaces: usize,
}

/// Per-code widths (em) and the default width: `/Widths` for a simple font,
/// the descendant's `/W` and `/DW` for Type0.
fn widths(doc: &Document, dict: &Dictionary, subtype: &str) -> (HashMap<u32, f32>, f32) {
    let mut widths = HashMap::new();
    if subtype != "Type0" {
        let first = dict
            .get(b"FirstChar")
            .ok()
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(0);
        if let Some(arr) = dict
            .get(b"Widths")
            .ok()
            .and_then(|o| deref(doc, o))
            .and_then(|o| o.as_array().ok())
        {
            for (i, w) in arr.iter().enumerate() {
                if let Ok(w) = w.as_float() {
                    widths.insert((first + i as i64) as u32, w / 1000.0);
                }
            }
        }
        return (widths, 0.5);
    }

    let Some(desc) = dict
        .get(b"DescendantFonts")
        .ok()
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_array().ok())
        .and_then(|a| a.first())
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok())
    else {
        return (widths, 0.5);
    };
    let dw = desc
        .get(b"DW")
        .ok()
        .and_then(|o| o.as_float().ok())
        .unwrap_or(1000.0)
        / 1000.0;
    if let Some(w) = desc
        .get(b"W")
        .ok()
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_array().ok())
    {
        // Two forms: `c [w1 w2 …]` and `c_first c_last w`.
        let mut i = 0;
        while i < w.len() {
            let Ok(c) = w[i].as_i64() else { break };
            if let Some(arr) = w.get(i + 1).and_then(|o| o.as_array().ok()) {
                for (j, wv) in arr.iter().enumerate() {
                    if let Ok(wf) = wv.as_float() {
                        widths.insert(c as u32 + j as u32, wf / 1000.0);
                    }
                }
                i += 2;
            } else if let (Some(last), Some(wv)) = (
                w.get(i + 1).and_then(|o| o.as_i64().ok()),
                w.get(i + 2).and_then(|o| o.as_float().ok()),
            ) {
                for code in c..=last.min(c + 65535) {
                    widths.insert(code as u32, wv / 1000.0);
                }
                i += 3;
            } else {
                break;
            }
        }
    }
    (widths, dw)
}

/// Does the font have a `/ToUnicode` CMap that parses?
pub(crate) fn has_usable_to_unicode(doc: &Document, font: &Dictionary) -> bool {
    to_unicode(doc, font).is_some()
}

/// The font's `/ToUnicode` CMap, parsed.
fn to_unicode(doc: &Document, font: &Dictionary) -> Option<(HashMap<u32, String>, usize)> {
    let stream = deref(doc, font.get(b"ToUnicode").ok()?)?.as_stream().ok()?;
    let content = stream
        .decompressed_content()
        .or_else(|_| stream.get_plain_content())
        .ok()?;
    parse_cmap(&content)
}

/// A minimal ToUnicode CMap parser: `bfchar` pairs `<src> <dst>` and
/// `bfrange` triples `<lo> <hi> <dst>` or `<lo> <hi> [<d>…]`, dst as UTF-16BE.
/// Also returns the code length in bytes, from the widest src token (two hex
/// digits a byte); 2 when no src was seen. None for an empty map.
fn parse_cmap(content: &[u8]) -> Option<(HashMap<u32, String>, usize)> {
    let toks = cmap_tokens(content);

    let mut map = HashMap::new();
    let mut src_hex = 0usize;
    let mut k = 0;
    while k < toks.len() {
        match &toks[k] {
            Tok::Word(w) if w == "beginbfchar" => {
                k += 1;
                while let (Some(Tok::Hex(src)), Some(Tok::Hex(dst))) =
                    (toks.get(k), toks.get(k + 1))
                {
                    src_hex = src_hex.max(src.len());
                    if let (Some(code), Some(text)) = (hex_u32(src), hex_string(dst)) {
                        map.insert(code, text);
                    }
                    k += 2;
                }
            }
            Tok::Word(w) if w == "beginbfrange" => {
                k += 1;
                while k + 2 < toks.len() {
                    let (Tok::Hex(lo), Tok::Hex(hi)) = (&toks[k], &toks[k + 1]) else {
                        break;
                    };
                    src_hex = src_hex.max(lo.len());
                    let (Some(lo), Some(hi)) = (hex_u32(lo), hex_u32(hi)) else {
                        break;
                    };
                    k += 2;
                    match &toks[k] {
                        Tok::Hex(dst) => {
                            if let Some(units) = hex_units(dst) {
                                for (off, code) in
                                    (lo..=hi.min(lo.saturating_add(65535))).enumerate()
                                {
                                    let mut u = units.clone();
                                    if let Some(last) = u.last_mut() {
                                        *last = last.wrapping_add(off as u16);
                                    }
                                    map.insert(code, String::from_utf16_lossy(&u));
                                }
                            }
                            k += 1;
                        }
                        Tok::Open => {
                            k += 1;
                            let mut off = 0u32;
                            while k < toks.len() {
                                k += 1;
                                let Tok::Hex(d) = &toks[k - 1] else { break };
                                if let Some(t) = hex_string(d) {
                                    map.insert(lo.wrapping_add(off), t);
                                }
                                off += 1;
                            }
                        }
                        _ => break,
                    }
                }
            }
            _ => k += 1,
        }
    }
    if map.is_empty() {
        return None;
    }
    let code_len = if src_hex == 0 { 2 } else { src_hex.div_ceil(2) };
    Some((map, code_len))
}

#[derive(Debug)]
enum Tok {
    Hex(String),
    Open,
    Close,
    Word(String),
}

fn cmap_tokens(content: &[u8]) -> Vec<Tok> {
    let s = String::from_utf8_lossy(content);
    let b = s.as_bytes();
    let mut toks: Vec<Tok> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'<' => {
                let end = b[i + 1..]
                    .iter()
                    .position(|&c| c == b'>')
                    .map_or(b.len(), |p| i + 1 + p);
                toks.push(Tok::Hex(s[i + 1..end].split_whitespace().collect()));
                i = end + 1;
            }
            b'[' => {
                toks.push(Tok::Open);
                i += 1;
            }
            b']' => {
                toks.push(Tok::Close);
                i += 1;
            }
            c if c.is_ascii_whitespace() => i += 1,
            _ => {
                let end = b[i..]
                    .iter()
                    .position(|&c| c.is_ascii_whitespace() || matches!(c, b'<' | b'[' | b']'))
                    .map_or(b.len(), |p| i + p);
                toks.push(Tok::Word(s[i..end].to_string()));
                i = end;
            }
        }
    }
    toks
}

/// What the `bfrange` entries of a CMap expand to: the codes each covers,
/// times the length of its target. Never less than what this parser or
/// lopdf's, which allows comments, would expand.
pub(crate) fn cmap_cost(content: &[u8]) -> u64 {
    let cost = range_cost(&cmap_tokens(content));
    if !content.contains(&b'%') {
        return cost;
    }
    let mut bare = Vec::with_capacity(content.len());
    let mut in_comment = false;
    for &c in content {
        match c {
            b'\r' | b'\n' => in_comment = false,
            b'%' => in_comment = true,
            _ => {}
        }
        if !in_comment {
            bare.push(c);
        }
    }
    cost.max(range_cost(&cmap_tokens(&bare)))
}

fn range_cost(toks: &[Tok]) -> u64 {
    let mut cost = 0u64;
    let mut k = 0;
    while k < toks.len() {
        let in_section = matches!(&toks[k], Tok::Word(w) if w == "beginbfrange");
        k += 1;
        while in_section && let Some([Tok::Hex(lo), Tok::Hex(hi), target]) = toks.get(k..k + 3) {
            let (Some(lo), Some(hi)) = (hex_u32(lo), hex_u32(hi)) else {
                break;
            };
            let codes = (u64::from(hi) + 1).saturating_sub(u64::from(lo));
            k += 3;
            let units = match target {
                Tok::Hex(dst) => dst.len().div_ceil(4).max(1) as u64,
                Tok::Open => {
                    while let Some(Tok::Hex(_)) = toks.get(k) {
                        k += 1;
                    }
                    k += 1;
                    1
                }
                _ => break,
            };
            cost = cost.saturating_add(codes.saturating_mul(units));
        }
    }
    cost
}

fn hex_u32(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim(), 16).ok()
}

/// A hex string as UTF-16 code units, four digits each.
fn hex_units(s: &str) -> Option<Vec<u16>> {
    let s = s.trim();
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    s.as_bytes()
        .chunks(4)
        .map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect()
}

fn hex_string(s: &str) -> Option<String> {
    hex_units(s).map(|u| String::from_utf16_lossy(&u))
}

// ---------------------------------------------------------------------------
// Resources and images

pub(crate) fn deref<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Object> {
    match o {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

/// The page's /Resources, inherited from the page tree if need be (at most
/// 16 levels up).
fn resources(doc: &Document, page_id: ObjectId) -> Option<&Dictionary> {
    let mut cur = doc.get_object(page_id).ok().and_then(|o| o.as_dict().ok());
    for _ in 0..16 {
        let dict = cur?;
        if let Some(res) = dict
            .get(b"Resources")
            .ok()
            .and_then(|o| deref(doc, o))
            .and_then(|o| o.as_dict().ok())
        {
            return Some(res);
        }
        cur = dict
            .get(b"Parent")
            .ok()
            .and_then(|p| deref(doc, p))
            .and_then(|o| o.as_dict().ok());
    }
    None
}

/// A page attribute, inherited from the page tree if need be (at most 16
/// levels up).
pub(crate) fn inherited<'a>(
    doc: &'a Document,
    page_id: ObjectId,
    key: &[u8],
) -> Option<&'a Object> {
    let mut cur = doc.get_object(page_id).ok().and_then(|o| o.as_dict().ok());
    for _ in 0..16 {
        let dict = cur?;
        if let Some(value) = dict.get(key).ok().and_then(|o| deref(doc, o)) {
            return Some(value);
        }
        cur = dict
            .get(b"Parent")
            .ok()
            .and_then(|p| deref(doc, p))
            .and_then(|o| o.as_dict().ok());
    }
    None
}

/// The page's font dictionaries by resource name.
pub(crate) fn fonts(doc: &Document, page_id: ObjectId) -> Vec<(Vec<u8>, &Dictionary)> {
    let Some(fonts) = resources(doc, page_id)
        .and_then(|r| r.get(b"Font").ok())
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok())
    else {
        return Vec::new();
    };
    fonts
        .iter()
        .filter_map(|(name, v)| Some((name.clone(), deref(doc, v)?.as_dict().ok()?)))
        .collect()
}

/// The image XObjects of a resource dictionary, in its order. Only those
/// given by reference.
fn images<'a>(doc: &'a Document, res: &'a Dictionary) -> impl Iterator<Item = &'a Stream> {
    res.get(b"XObject")
        .ok()
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok())
        .into_iter()
        .flat_map(|x| x.iter())
        .filter_map(move |(_, v)| match v {
            Object::Reference(id) => doc.get_object(*id).and_then(Object::as_stream).ok(),
            _ => None,
        })
        .filter(|s| {
            s.dict
                .get(b"Subtype")
                .ok()
                .and_then(|o| o.as_name().ok())
                .is_some_and(|n| n == b"Image")
        })
}

pub(crate) fn pixel_area(s: &Stream) -> i64 {
    let dim = |k: &[u8]| {
        s.dict
            .get(k)
            .ok()
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(0)
            .max(0)
    };
    dim(b"Width").saturating_mul(dim(b"Height"))
}

/// The page's images as figures. Indexed-colour and CMYK raw images are
/// skipped.
fn figures(doc: &Document, page_id: ObjectId, max_image_pixels: u64) -> Vec<Figure> {
    resources(doc, page_id)
        .map(|res| {
            images(doc, res)
                .filter_map(|s| figure(doc, s, max_image_pixels))
                .collect()
        })
        .unwrap_or_default()
}

/// The page's largest image; the first of equal largest wins.
pub(crate) fn largest_image(doc: &Document, page_id: ObjectId) -> Option<&Stream> {
    let res = resources(doc, page_id)?;
    let mut best: Option<(&Stream, i64)> = None;
    for s in images(doc, res) {
        let area = pixel_area(s);
        if best.is_none_or(|(_, a)| area > a) {
            best = Some((s, area));
        }
    }
    Some(best?.0)
}

/// The formats of a scan's page images, if every one of them fails to decode;
/// otherwise none, at the first page that decodes. A page without an image does
/// not count either way.
pub(crate) fn undecodable_scan(doc: &Document, max_image_pixels: u64) -> Option<Vec<String>> {
    let mut formats: Vec<String> = Vec::new();
    for id in doc.get_pages().into_values() {
        let Some(image) = largest_image(doc, id) else {
            continue;
        };
        let name = undecodable_format(doc, image, max_image_pixels)?;
        if !formats.iter().any(|f| f == name) {
            formats.push(name.to_string());
        }
    }
    (!formats.is_empty()).then_some(formats)
}

/// The image's format, if it is a coded one and does not decode.
pub(crate) fn undecodable_format(
    doc: &Document,
    image: &Stream,
    max_image_pixels: u64,
) -> Option<&'static str> {
    format_name(image).filter(|_| crate::decode::gray(doc, image, max_image_pixels).is_none())
}

/// The name of a coded image's format, to report.
pub(crate) fn format_name(image: &Stream) -> Option<&'static str> {
    match last_filter(image) {
        Some(b"JBIG2Decode") => Some("JBIG2"),
        Some(b"JPXDecode") => Some("JPEG 2000"),
        Some(b"CCITTFaxDecode") => Some("CCITT fax"),
        _ => None,
    }
}

/// With a filter chain, the last filter names the format.
pub(crate) fn last_filter(stream: &Stream) -> Option<&[u8]> {
    stream.dict.get(b"Filter").ok().and_then(|o| match o {
        Object::Name(n) => Some(n.as_slice()),
        Object::Array(a) => a.iter().filter_map(|x| x.as_name().ok()).next_back(),
        _ => None,
    })
}

/// An image stream as embeddable bytes: a DCT stream verbatim as JPEG; raw
/// 8-bit gray or RGB pixels as PNG; JBIG2, CCITT, JPEG 2000 and gray at 1, 2
/// or 4 bits decoded to PNG; anything else none.
fn figure(doc: &Document, stream: &Stream, max_image_pixels: u64) -> Option<Figure> {
    match last_filter(stream) {
        Some(b"DCTDecode") => Some(Figure {
            data: jpeg_bytes(doc, stream)?,
            media_type: "image/jpeg",
            ext: "jpg",
        }),
        Some(b"FlateDecode") | Some(b"LZWDecode") | None => {
            raw_to_png(doc, stream).or_else(|| decoded_figure(doc, stream, max_image_pixels))
        }
        _ => decoded_figure(doc, stream, max_image_pixels),
    }
}

/// Newly decodable images become figures only if they look like pictures. In
/// two books, 175 such images were looked at: rules (2,368 by 7), stray strokes,
/// specks and near-empty boxes on one side, drawings, charts, photos, a barcode
/// and icons down to 112 by 112 on the other. These keep every picture seen and
/// drop the rest but about 16 fragments of larger drawings, which nothing short
/// of reading the page tells from small pictures.
const MIN_DECODED_FIGURE_PIXELS: u64 = 10_000;
/// A gray image longer than this many times its width is a rule.
const MAX_GRAY_FIGURE_ASPECT: u32 = 8;
/// A gray image with less of it ink (darker than half) is near empty: the
/// emptiest picture seen had 2.6%, the inkiest near-empty box 1.3%.
const MIN_GRAY_FIGURE_INK: f64 = 0.015;

/// Is a text-less scan page's one image a picture of the page? Not when it has
/// a soft mask: then it is one layer of a page made of several, meaningless
/// alone ([`layered_figure`] puts those together). Not when the page is blank.
fn is_whole_page_picture(doc: &Document, image: &Stream, max_image_pixels: u64) -> bool {
    if image.dict.has(b"SMask") || image.dict.has(b"Mask") {
        return false;
    }
    crate::decode::gray(doc, image, max_image_pixels).is_some_and(|gray| has_content(&gray.pixels))
}

/// Does a page image hold more than paper? Its paper is its median gray; content
/// is what differs from that by more than 40 levels, and a page needs 3% of it.
/// Of the text-less pages measured, blank ones and ones with only a library stamp
/// or a pencilled shelf mark had at most 2%; a pale worksheet 4.8%; covers and
/// plates 10.5% and more.
/// Dark ink alone would have lost the pale worksheet.
fn has_content(gray: &[u8]) -> bool {
    let mut counts = [0usize; 256];
    for &p in gray {
        counts[usize::from(p)] += 1;
    }
    let half = gray.len() / 2;
    let mut seen = 0;
    let paper = counts
        .iter()
        .position(|&n| {
            seen += n;
            seen > half
        })
        .unwrap_or(255) as i32;
    let off: usize = counts
        .iter()
        .enumerate()
        .filter(|(level, _)| (*level as i32 - paper).abs() > 40)
        .map(|(_, n)| n)
        .sum();
    !gray.is_empty() && off as f64 >= 0.03 * gray.len() as f64
}

/// A text-less scan page built of layers, put together, if it holds more than
/// paper. Library scans build pages so: a background, and over it a colour
/// layer shown through a text mask. In 6 of the 18 PDFs measured, 34 text-less
/// pages, each looked at: 13 are now figures (covers, plates, end papers and one
/// pale worksheet); the other 21 are blank, or hold only a library stamp or a
/// shelf mark.
fn layered_figure(doc: &Document, page_id: ObjectId, max_image_pixels: u64) -> Option<Figure> {
    let res = resources(doc, page_id)?;
    let images: Vec<&Stream> = images(doc, res).collect();
    let masked = |s: &&Stream| {
        s.dict.has(b"SMask") || s.dict.get(b"Mask").is_ok_and(|m| m.as_reference().is_ok())
    };
    if !images.iter().any(masked) {
        return None;
    }
    let page = crate::decode::layered_page(doc, &images, max_image_pixels)?;
    let luma = image::DynamicImage::ImageRgb8(page.clone()).into_luma8();
    if !has_content(luma.as_raw()) {
        return None;
    }
    encoded(image::DynamicImage::ImageRgb8(page))
}

/// Is a decoded image worth a figure?
fn is_picture(image: &image::DynamicImage) -> bool {
    let (w, h) = (image.width(), image.height());
    if u64::from(w) * u64::from(h) < MIN_DECODED_FIGURE_PIXELS {
        return false;
    }
    match image {
        image::DynamicImage::ImageLuma8(gray) => {
            let ink = gray.pixels().filter(|p| p[0] < 128).count();
            w.max(h) <= MAX_GRAY_FIGURE_ASPECT * w.min(h)
                && ink as f64 >= MIN_GRAY_FIGURE_INK * f64::from(w) * f64::from(h)
        }
        _ => true,
    }
}

fn decoded_figure(doc: &Document, stream: &Stream, max_image_pixels: u64) -> Option<Figure> {
    let image = crate::decode::figure_pixels(doc, stream, max_image_pixels)?;
    if !is_picture(&image) {
        return None;
    }
    encoded(image)
}

/// JPEG quality for a newly decoded colour figure. On 9 put-together pages of a
/// library scan: 53.1 MB as PNG; at 80, 12.7 MB and 35.1 dB PSNR at worst; at
/// 90, 18.4 MB and 38.9 dB; at 95, 26.5 MB and 42.4 dB.
const COLOUR_JPEG_QUALITY: u8 = 90;

/// A newly decoded image as a figure: gray as PNG, which is small and exact for
/// bilevel and gray drawings; colour as JPEG, as the scans and photos these
/// come from are, at a quality of 90. A put-together colour page of 2,807 by
/// 3,916 pixels was a PNG of 1.95 MB.
fn encoded(image: image::DynamicImage) -> Option<Figure> {
    let mut data = Vec::new();
    match image {
        image::DynamicImage::ImageLuma8(_) => {
            image
                .write_to(
                    &mut std::io::Cursor::new(&mut data),
                    image::ImageFormat::Png,
                )
                .ok()?;
            Some(Figure {
                data,
                media_type: "image/png",
                ext: "png",
            })
        }
        image => {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, COLOUR_JPEG_QUALITY)
                .encode_image(&image.into_rgb8())
                .ok()?;
            Some(Figure {
                data,
                media_type: "image/jpeg",
                ext: "jpg",
            })
        }
    }
}

/// The JPEG inside a stream whose last filter is DCTDecode. With DCTDecode
/// alone, the stream's bytes as stored. With filters in front of it, those are
/// undone one by one, each with its own /DecodeParms entry; if that fails or
/// does not end in a JPEG, none: wrong bytes under a JPEG label are worse than
/// no figure.
fn jpeg_bytes(doc: &Document, stream: &Stream) -> Option<Vec<u8>> {
    let chain = match stream.dict.get(b"Filter").ok()? {
        Object::Array(chain) if chain.len() > 1 => chain,
        _ => return Some(stream.content.clone()),
    };
    let parms = stream
        .dict
        .get(b"DecodeParms")
        .ok()
        .and_then(|o| o.as_array().ok());
    let mut data = stream.content.clone();
    for (i, filter) in chain[..chain.len() - 1].iter().enumerate() {
        let mut dict = Dictionary::new();
        dict.set("Filter", filter.clone());
        if let Some(p) = parms
            .and_then(|p| p.get(i))
            .and_then(|p| deref(doc, p))
            .and_then(|p| p.as_dict().ok())
        {
            dict.set("DecodeParms", p.clone());
        }
        data = Stream::new(dict, data).decompressed_content().ok()?;
    }
    data.starts_with(&[0xff, 0xd8]).then_some(data)
}

/// Re-encode a raw 8-bit DeviceGray/DeviceRGB image as PNG.
fn raw_to_png(doc: &Document, stream: &Stream) -> Option<Figure> {
    let dict = &stream.dict;
    let w = dict.get(b"Width").ok()?.as_i64().ok()? as u32;
    let h = dict.get(b"Height").ok()?.as_i64().ok()? as u32;
    let bpc = dict
        .get(b"BitsPerComponent")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(8);
    if bpc != 8 || w == 0 || h == 0 {
        return None;
    }
    let comps = components(doc, dict)?;
    let data = stream.decompressed_content().ok()?;
    if data.len() < (w as usize) * (h as usize) * comps {
        return None;
    }
    let img = match comps {
        1 => image::GrayImage::from_raw(w, h, data).map(image::DynamicImage::ImageLuma8),
        3 => image::RgbImage::from_raw(w, h, data).map(image::DynamicImage::ImageRgb8),
        _ => None,
    }?;
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(Figure {
        data: png,
        media_type: "image/png",
        ext: "png",
    })
}

/// Colour components of a raw image: 1 or 3, else none (Indexed, CMYK, Lab…).
fn components(doc: &Document, dict: &Dictionary) -> Option<usize> {
    match deref(doc, dict.get(b"ColorSpace").ok()?)? {
        Object::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"CalGray" | b"G" => Some(1),
            b"DeviceRGB" | b"CalRGB" | b"RGB" => Some(3),
            _ => None,
        },
        // [/ICCBased <stream>]: the profile's /N.
        Object::Array(a)
            if a.first().and_then(|o| o.as_name().ok()) == Some(b"ICCBased".as_slice()) =>
        {
            let icc = deref(doc, a.get(1)?)?.as_stream().ok()?;
            match icc.dict.get(b"N").ok()?.as_i64().ok()? {
                1 => Some(1),
                3 => Some(3),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A large list number at the start of a line, or one odd glyph in it,
    /// does not split the paragraph the line belongs to.
    #[test]
    fn one_large_glyph_does_not_make_a_line_large() {
        let run = |text: &str, size: f32, x: f32, y: f32| Run {
            text: text.to_string(),
            font_size: size,
            x,
            end_x: x + text.chars().count() as f32 * size * 0.5,
            y,
            italic: false,
        };
        let runs = [
            run("This paragraph runs on to the next", 10.0, 72.0, 700.0),
            run("1.", 15.5, 60.0, 686.0),
            run("line and then ends here.", 10.0, 72.0, 686.0),
            run("A word set", 10.0, 72.0, 672.0),
            run("o", 20.0, 125.0, 672.0),
            run("in a larger size, still one paragraph.", 10.0, 132.0, 672.0),
        ];
        let blocks = blocks_from_runs(&runs, 1, &Frame::sized(612.0, 792.0));
        assert_eq!(blocks.len(), 1, "{blocks:?}");
    }

    #[test]
    fn a_rule_a_speck_and_an_empty_box_are_no_pictures_but_a_drawing_is() {
        let gray = |w, h, inked: &dyn Fn(u32, u32) -> bool| {
            image::DynamicImage::ImageLuma8(image::GrayImage::from_fn(w, h, |x, y| {
                image::Luma([if inked(x, y) { 0 } else { 255 }])
            }))
        };
        assert!(!is_picture(&gray(2368, 7, &|_, _| true)), "a rule");
        assert!(!is_picture(&gray(1200, 100, &|_, _| true)), "a thick rule");
        assert!(!is_picture(&gray(90, 90, &|_, _| true)), "a speck");
        assert!(is_picture(&gray(112, 112, &|x, _| x % 4 == 0)), "an icon");
        assert!(!is_picture(&gray(800, 800, &|x, y| x == y)), "nearly empty");
        assert!(
            is_picture(&gray(800, 600, &|x, y| x % 20 == 0 || y % 20 == 0)),
            "a grid"
        );
        let rgb = image::DynamicImage::ImageRgb8(image::RgbImage::new(120, 120));
        assert!(is_picture(&rgb), "colour is not judged by ink");
    }

    #[test]
    fn cmap_bfchar() {
        let cmap = b"begincmap
1 begincodespacerange <0000> <FFFF> endcodespacerange
2 beginbfchar
<0003> <0041>
<0004> <0042>
endbfchar
endcmap";
        let (map, code_len) = parse_cmap(cmap).unwrap();
        assert_eq!(code_len, 2, "4 hex digits = 2-byte codes");
        assert_eq!(map[&3], "A");
        assert_eq!(map[&4], "B");
    }

    #[test]
    fn cmap_bfrange_single_destination() {
        let (map, _) = parse_cmap(b"beginbfrange <0010> <0012> <0061> endbfrange").unwrap();
        assert_eq!(map[&0x10], "a");
        assert_eq!(map[&0x11], "b");
        assert_eq!(map[&0x12], "c");
    }

    #[test]
    fn cmap_bfrange_array() {
        let (map, _) =
            parse_cmap(b"beginbfrange <0020> <0021> [<0058> <005A>] endbfrange").unwrap();
        assert_eq!(map[&0x20], "X");
        assert_eq!(map[&0x21], "Z");
    }

    #[test]
    fn cmap_turkish_letters() {
        // ç ğ ı İ ö ş ü through bfchar, one-byte codes.
        let cmap = b"beginbfchar <01> <00E7> <02> <011F> <03> <0131> <04> <0130> \
<05> <00F6> <06> <015F> <07> <00FC> endbfchar";
        let (map, code_len) = parse_cmap(cmap).unwrap();
        assert_eq!(code_len, 1);
        let s: String = (1..=7).map(|c| map[&c].as_str()).collect();
        assert_eq!(s, "çğıİöşü");
    }

    #[test]
    fn cmap_range_at_end_of_stream() {
        let (map, code_len) = parse_cmap(b"beginbfrange <01> <02> <0061>").unwrap();
        assert_eq!(
            (map[&1].as_str(), map[&2].as_str(), code_len),
            ("a", "b", 1)
        );
    }

    fn ocr_paragraphs(lines: &[(&str, f32, f32)]) -> Vec<String> {
        let lines: Vec<_> = lines
            .iter()
            .map(|(t, x, y)| (t.to_string(), (*x, *y, 900.0, 30.0)))
            .collect();
        let frame = Frame {
            edges: Some([0.0, 0.0, 595.0, 842.0]),
            turn: 0,
        };
        blocks_from_ocr(&lines, 1, &frame, (1654, 2339))
            .into_iter()
            .map(|b| b.text.text)
            .collect()
    }

    #[test]
    fn ocr_lines_join_into_paragraphs_at_an_indent_or_a_gap() {
        // Left edges a few pixels apart, as OCR gives them.
        let got = ocr_paragraphs(&[
            ("First line of it", 262.0, 200.0),
            ("goes on here", 200.0, 244.0),
            ("And ends here too", 203.0, 288.0),
            ("Second one starts", 261.0, 332.0),
            ("and ends", 199.0, 376.0),
            ("After a gap", 201.0, 520.0),
        ]);
        assert_eq!(
            got,
            [
                "First line of it goes on here And ends here too",
                "Second one starts and ends",
                "After a gap",
            ]
        );
    }

    #[test]
    fn two_ocr_lines_on_one_row_are_one_line() {
        let got = ocr_paragraphs(&[
            ("First line", 200.0, 200.0),
            ("in two pieces", 700.0, 203.0),
            ("and on", 200.0, 244.0),
        ]);
        assert_eq!(got, ["First line in two pieces and on"]);
    }

    #[test]
    fn ocr_lines_going_back_up_the_page_are_a_new_column() {
        // Lines are 900 pixels wide: the next column starts at 1100.
        let got = ocr_paragraphs(&[
            ("End of a column", 100.0, 800.0),
            ("Top of the next", 1100.0, 200.0),
            ("and more", 1100.0, 244.0),
        ]);
        assert_eq!(got, ["End of a column", "Top of the next and more"]);
    }

    #[test]
    fn an_ocr_line_given_out_of_place_goes_back_into_its_column() {
        // ocrs gave the middle line last; it shares the column, so it goes
        // back between the other two.
        let got = ocr_paragraphs(&[
            ("The first line", 262.0, 200.0),
            ("and the last.", 200.0, 288.0),
            ("the middle one", 200.0, 244.0),
        ]);
        assert_eq!(got, ["The first line the middle one and the last."]);
    }

    #[test]
    fn an_ocr_paragraph_has_one_box_around_its_lines() {
        let frame = Frame {
            edges: Some([0.0, 0.0, 100.0, 200.0]),
            turn: 0,
        };
        let lines = [
            ("one".to_string(), (10.0, 20.0, 50.0, 10.0)),
            ("two".to_string(), (10.0, 34.0, 30.0, 10.0)),
        ];
        let got = blocks_from_ocr(&lines, 3, &frame, (200, 400));
        assert_eq!(got.len(), 1);
        let b = got[0].place.unwrap();
        assert_eq!(
            (b.page, b.x, b.y, b.width, b.height),
            (3, 5.0, 10.0, 25.0, 12.0)
        );
    }

    #[test]
    fn a_box_follows_the_page_turn() {
        let at = |turn| {
            let frame = Frame {
                edges: Some([0.0, 0.0, 100.0, 200.0]),
                turn,
            };
            let b = frame.place(1, 10.0, 20.0, 30.0, 25.0).unwrap();
            (b.x, b.y, b.width, b.height)
        };
        assert_eq!(at(0), (10.0, 175.0, 20.0, 5.0));
        assert_eq!(at(90), (20.0, 10.0, 5.0, 20.0));
        assert_eq!(at(180), (70.0, 20.0, 20.0, 5.0));
        assert_eq!(at(270), (175.0, 70.0, 5.0, 20.0));
    }

    #[test]
    fn hex_helpers() {
        assert_eq!(hex_units("0041").unwrap(), vec![0x41]);
        assert_eq!(hex_string("00660069").as_deref(), Some("fi"));
        assert_eq!(hex_u32("00ff"), Some(255));
        assert!(hex_units("zz").is_none());
    }

    #[test]
    fn empty_cmap_is_none() {
        assert!(parse_cmap(b"begincmap endcmap").is_none());
    }

    #[test]
    fn glued_text_scores_worse() {
        let block = |s: &str| vec![TextBlock::plain(s.to_string())];
        let spaced = block("At year end 2022, Berkshire was the largest owner");
        let glued = block("Atyearend2022,Berkshirewasthelargestowner");
        assert!(glue_score(&spaced) < glue_score(&glued));
        let more = block("At year end 2022, Berkshire was the largest owner of");
        assert!(glue_score(&more) < glue_score(&spaced));
        assert!(glue_score(&glued) < glue_score(&[]));
    }

    #[test]
    fn letters_only_folds_every_capital_and_the_turkish_i() {
        assert_eq!(letters_only("İSTANBUL, 12 Ekim"), "istanbul ekim");
        assert_eq!(letters_only("ÇAĞ"), "çağ");
        assert_eq!(letters_only("KAPI"), letters_only("Kapı"));
        assert_eq!(letters_only("BİRİNCİ"), letters_only("Birinci"));
    }

    #[test]
    fn marked_text_squashes_as_plain_text_does() {
        for s in [
            "  a  b\t\nc ",
            "",
            "   ",
            "a\u{FFFE} \u{FFFF}b",
            "Öğ  renci",
        ] {
            let m = Marked::plain(s.to_string()).squashed();
            assert_eq!(m.text, squash(s));
            assert_eq!(m.italic.len(), m.text.chars().count());
        }
    }

    #[test]
    fn a_space_is_italic_only_between_italics() {
        let mut m = Marked::default();
        m.push("a", true);
        m.push("  ", false);
        m.push("b", true);
        m.push(" ", false);
        m.push("c", false);
        let runs = m.squashed().runs();
        let got: Vec<_> = runs.iter().map(|r| (r.text.as_str(), r.italic)).collect();
        assert_eq!(got, [("a b", true), (" c", false)]);
    }

    #[test]
    fn cuts_keep_the_marks_in_step() {
        let mut m = Marked::default();
        m.push("Öğ-", true);
        m.push(" ren", false);
        let cut = m.without(std::slice::from_ref(&(4..6)));
        assert_eq!(cut.text, "Öğren");
        assert_eq!(cut.italic, [true, true, false, false, false]);
    }

    #[test]
    fn squash_drops_noncharacters() {
        assert_eq!(squash("a\u{FFFE}b \u{FFFF}  c\u{FDD0}"), "ab c");
        assert_eq!(squash("Öğrenci \u{1F600}"), "Öğrenci \u{1F600}");
    }

    #[test]
    fn body_left_ignores_a_lone_outdented_line() {
        let xs = [40.0, 72.0, 72.0, 72.0, 90.0, 72.0];
        assert_eq!(body_left(xs.into_iter()), 72.0);
    }

    #[test]
    fn body_left_falls_back_to_the_minimum() {
        assert_eq!(body_left([90.0, 72.0].into_iter()), 72.0);
    }
}

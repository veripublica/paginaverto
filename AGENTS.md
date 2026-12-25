# paginaverto: detail for code agents and maintainers

`README.md` is the short introduction. This file holds the detail and is kept
true at every release. Past changes: `CHANGELOG.md`. API docs:
<https://docs.rs/paginaverto>.

Figures below name the versions they were measured on. Current version: 0.1.4.

## Scope

paginaverto reads PDFs and page images and turns them into a structured document. It ships as a
Rust library (crates `paginaverto` and `paginaverto-ocr`) and a WebAssembly
package (`@veripublica/paginaverto-wasm`), released together under one version.
It also ships a CLI (below), with binaries for eight targets. The web page at
<https://veripublica.github.io/paginaverto/> runs the WebAssembly build; the
file never leaves the browser.

0.1 was a parity release: it did what
[epublift](https://github.com/ePubLift/epublift)'s PDF import did in cli-v4.5.1.
From 0.2.0 the output changes, and every change is measured
([Measurements](#measurements)). epublift builds on it.

What it reads into a `Document`, metadata, pages, and headings, paragraphs and
figures in reading order, from three kinds of PDF, and from page images:

1. **Born-digital,** with a text layer. Simple fonts and composite (Type0/CID)
   fonts with a `/ToUnicode` map are read. Word spaces come from the fonts' real
   glyph widths.
2. **A scan with an embedded OCR text layer.** That layer is reused as it is.
3. **A pure scan.** The page images go through OCR, behind the `ocr` feature:
   [ocrs](https://github.com/robertknight/ocrs) finds the lines, and
   PaddlePaddle's PP-OCRv5 Latin model reads them. Every image format a PDF
   holds decodes, JBIG2, JPEG 2000 and CCITT fax included.
4. **Page images:** a PNG, JPEG or TIFF file, or a folder of them, read the
   same way.

It then removes running heads and feet and page numbers, joins words split by a
line-break hyphen, and finds the headings. A page number printed with something
around it (`- 12 -`, `X 12 X`) goes once the same dress recurs at the top or
bottom of at least a quarter of the pages with rising numbers; where it was read
into the page's first or last paragraph it is cut out, and a sentence broken
across the page joins again. `Options::keep_decorated_page_numbers` keeps them. Chapters start where the PDF's own
outline says, when it is a real table of contents. Otherwise a heading is what
looks like one (capitals, or a large font on a born-digital page), and a printed
table of contents, if the book has one, tells the chapters from the subheadings.

Where it is going: lists, captions and footnotes linked to where they are
referenced, figures at their positions, language and reading direction on each
part, and alphabets beyond Latin. The format already has room for them.

Rules the code follows:

- **Errors are values.** `read` catches panics in dependencies and returns
  `Error::Internal`.
- **No network and no global state; the API is `Send`.** OCR models come from
  the caller as bytes.
- **The default build never pulls ocrs or rten.** CI checks it.
- **The seam between the two crates is positioned text:** OCR yields `Line`s, so
  the PDF side and the structure step never depend on the OCR engine.

## What it declines to do

- Building an EPUB: that is epublift's job.
- Editing or writing PDFs.
- AI-based conversion and cloud services. It works offline.
- Downloading models.
- Claiming a language it has not measured. A language counts as supported once
  it has a test set and a measured character error rate, stated separately for
  the text-layer path and the OCR path. None does yet. English and Turkish come
  first.

## Install

```toml
[dependencies]
paginaverto = "0.2"
# With OCR for scans:
# paginaverto = { version = "0.2", features = ["ocr"] }
```

On crates.io from 0.1.2; 0.1.0 and 0.1.1 are git tags only. The JavaScript
package is `@veripublica/paginaverto-wasm` on npm. It reads text layers only.

## API

```rust
pub fn read(input: Input<'_>, opts: &Options) -> Result<Document, Error>;

enum Input<'a> { Path(&'a Path), Bytes(&'a [u8]) }
#[non_exhaustive] struct Options {
    language: Option<String>, ocr: Ocr, limits: Limits,
    threads: Option<usize>, cancel: Cancel, progress: Option<Progress>,
    keep_decorated_page_numbers: bool,
}
enum Ocr { Off, Models { detection: Vec<u8>, recognition: Vec<u8> } }
#[non_exhaustive] struct Document {
    language: Option<String>, metadata: Metadata, pages: Vec<Page>, blocks: Vec<Block>,
}
impl Document { fn chapters(&self) -> Vec<Chapter<'_>>; }
struct Chapter<'a> { title: Option<String>, blocks: &'a [Block] }
struct Metadata {
    info: BTreeMap<String, String>, xmp: Option<String>,
    catalog_lang: Option<String>, outline: Vec<OutlineEntry>,
}
struct OutlineEntry { level: u32, title: String, page: Option<u32> }
struct Page {
    number: u32, width: f32, height: f32,
    text_source: TextSource, problems: Vec<PageProblem>,
}
enum TextSource { TextLayer, EmbeddedOcr, Ocr, None }
enum PageProblem { OcrFailed, UndecodableImage(Option<&'static str>), ImageNotRead }
struct Block { id: String, kind: BlockKind, boxes: Vec<BlockBox>, confidence: Option<f32> }
impl Block { fn text(&self) -> String; fn runs(&self) -> &[Run]; fn level(&self) -> Option<u32>; }
enum BlockKind { Heading { level: u32, runs: Vec<Run> }, Paragraph { runs: Vec<Run> }, Figure(Figure) }
struct Run { text: String, italic: bool }
struct BlockBox { page: u32, x: f32, y: f32, width: f32, height: f32 }
struct Figure { data: Vec<u8>, media_type: &'static str, ext: &'static str }
#[non_exhaustive] enum Error {
    Open(String), ScanNeedsOcr, LanguageRequired, Models(String),
    UndecodableImages(Vec<String>), OcrFoundNothing, UndecodableFonts, NoText,
    QualityGate, LimitExceeded { what: LimitKind, limit: u64 }, Cancelled,
    Internal(String),
}
```

A scan's checks come in this order: images that fail to decode
(`UndecodableImages`, naming their formats, when every page's image fails),
then OCR off, then language missing, then models.

```rust
use paginaverto::{Input, Options, read};

let doc = read(Input::Path("book.pdf".as_ref()), &Options::default())?;
for chapter in doc.chapters() {
    println!("{:?}", chapter.title);
    for block in chapter.blocks {
        println!("{}", block.text()); // empty for a figure
    }
}
for page in doc.pages.iter().filter(|p| !p.problems.is_empty()) {
    println!("page {}: {:?}", page.number, page.problems);
}
```

### The document

Blocks are one flat list in reading order; a chapter is the span after a heading
of level 1. Rules that hold across the Rust types and the CLI's file:

- **Pages** are numbered from 1. `text_source` is `text_layer`, `embedded_ocr`,
  `ocr` or `none`. `embedded_ocr` did not go through ocrs or its alphabet.
- **A page that cannot be read does not fail the document.** `problems` holds
  `ocr_failed`, `undecodable_images`, or `image_not_read`: a page with only an
  image, in a document read from its text layer, where OCR does not run. Whole
  documents are still refused, as `Error` lists.
- **Boxes** are in PDF points from the visible page's top left, after its
  rotation, one per page a block touches. For text they follow the font's size
  rather than the drawn glyphs. An empty list means the position is not known:
  a figure, a title only the outline holds, a page read through lopdf (most
  embedded OCR layers), and OCR on a turned page.
- **Heading levels.** With a real outline, an entry found on its page or the next
  is a heading at its level. A top-level entry found on neither still starts a
  chapter, with the outline's title, at the top of its page. A single entry at the
  top gives way to the level below it. A heading the outline does not know sits
  below every level it has. Without an outline, a heading that a printed table of
  contents lists is level 1 and one it does not list is level 2; with no such page
  every heading is level 1. A heading other than an outline entry needs 400
  characters of body after it, or it stays a paragraph.
- **An outline is a table of contents** when at least half its entries have a page
  and at least half have distinct titles. Scanning software writes one entry per
  page named after its number; those are ignored and still given raw in `metadata`.
- **Italics** come from the font: its name, its slant or its italic flag. Text read
  through lopdf or OCR has none.
- **The cover.** Page 1 is a cover, `cover` its picture, when a page image fills
  it with no text drawn over it and under 300 characters of text under it, in a
  PDF with a text layer; in a scan read by OCR, when a page image fills it and
  OCR reads under 300 characters on it. Nothing of page 1 is then in `blocks`. The picture is
  the PDF's own JPEG where it is one, a page put together from its layers as a
  JPEG at quality 90, or a decoded image as a PNG; its size is the PDF's. A
  scan's OCR layer is no text drawn over it: it is invisible (render mode 3), or
  the picture is drawn over it. On 18 local PDFs, 12 covers were found and each
  looked at, with no false one; 2 covers set their lettering in fonts over the
  picture and are not found. Page images given as files have no cover yet. The
  reader decides what to make of
  it: paginaverto neither resizes nor re-encodes it for a target.
- **`language`** is the option, else the catalog's `/Lang`, else none. Nothing is
  guessed. **`confidence`** is always `None`: ocrs gives only a character and a
  rectangle.

Not produced yet, though the format has room: `footnote`, `list`, `caption` and
`table` blocks, figure boxes, and language or direction below the document.

The CLI's file has the same shape as JSON. `schema_version` (`SCHEMA_VERSION`, 1)
rises only for a breaking change; new kinds and fields do not raise it. A reader
shows a kind it does not know as a paragraph, from its `runs`.

```json
{
  "schema_version": 1,
  "producer": { "tool": "paginaverto", "version": "0.2.0" },
  "language": "tr",
  "metadata": {
    "info": { "Title": "…" }, "xmp": null, "catalog_lang": "tr",
    "outline": [ { "level": 1, "title": "…", "page": 7 } ]
  },
  "pages": [
    { "number": 7, "width": 419.5, "height": 595.3, "text_source": "text_layer", "problems": [] }
  ],
  "blocks": [
    { "id": "b1", "kind": "heading", "level": 1, "runs": [ { "text": "…" } ],
      "boxes": [ { "page": 7, "x": 72.0, "y": 90.5, "width": 200.0, "height": 18.0 } ],
      "confidence": null },
    { "id": "b2", "kind": "paragraph",
      "runs": [ { "text": "…" }, { "text": "…", "italic": true } ],
      "boxes": [], "confidence": null },
    { "id": "b3", "kind": "figure", "file": "figures/fig001.jpg",
      "media_type": "image/jpeg", "boxes": [] }
  ],
  "cover": { "file": "figures/cover.jpg", "media_type": "image/jpeg" }
}
```

### OCR: reading scans and page images

paginaverto never downloads anything. To read scans, you download two model
files once, put them in one folder, and from then on everything works offline.

**1. Download the two files** into one folder, say `models/`:

| Save it as | Size | Download from | SHA-256 |
| --- | ---: | --- | --- |
| `text-detection.onnx` | 2.5 MB | <https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx> | `a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe` |
| `latin_PP-OCRv5_mobile_rec.onnx` | 8.0 MB | <https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx/resolve/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f/inference.onnx> | `7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498` |

The second file is called `inference.onnx` where it is published. Save it under
the name in the first column.

```sh
mkdir models
curl -L -o models/text-detection.onnx \
  https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx
curl -L -o models/latin_PP-OCRv5_mobile_rec.onnx \
  https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx/resolve/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f/inference.onnx
```

**2. Check them,** if you like: `shasum -a 256 models/*` on macOS or Linux,
`certutil -hashfile <file> SHA256` on Windows. The command-line tool checks them
itself and refuses a file whose SHA-256 differs.

**3. Use them.** Copy the folder to any machine you want, with or without a
network:

```sh
paginaverto -i scan.pdf --language tr --ocr-models models/
paginaverto -i page.png --language tr --ocr-models models/
paginaverto -i pages/ --language tr --ocr-models models/      # a folder of images
```

**What they read:** text in the Latin alphabet, which includes Turkish, English,
Spanish, French, German and most European languages. Only Turkish and English
are measured so far (see [Measurements](#measurements)). In code,
`paginaverto::recognises("tr")` says whether a language's letters are all in
the model: true for 51 languages and `sr-Latn`, false for other scripts and for
Azerbaijani, Vietnamese and Uzbek. Other alphabets
(Cyrillic, Arabic, Greek, Chinese, …) need other models, which paginaverto does
not take yet.

**Licences:** the detection model is CC BY-SA 4.0 (from ocrs), the recognition
model Apache-2.0 (from PaddlePaddle). If you pass them on, keep their licences
with them.

**Older model files** still work. ocrs's own `text-recognition.onnx` (or
`.rten`) reads ASCII only and gives the same text as paginaverto 0.2. If a folder
holds both, the Latin model is used.

**Input:** a PDF, or page images: PNG, JPEG or TIFF (every page of a
multi-page TIFF), or a folder of them, read in natural name order (`page2`
before `page10`). The format is found from the file's bytes. Each image is one
page, sized from its resolution, or taken at 300 dpi if it states none.

**From the library,** with the `ocr` feature:

```rust
let mut opts = paginaverto::Options::default();
opts.language = Some("tr".into());
opts.ocr = paginaverto::Ocr::Models {
    detection: std::fs::read("models/text-detection.onnx")?,
    recognition: std::fs::read("models/latin_PP-OCRv5_mobile_rec.onnx")?,
};
let doc = paginaverto::read(paginaverto::Input::Path("scan.pdf".as_ref()), &opts)?;
```

`ONNX_MODELS[0]` and `LATIN_RECOGNITION` give the names and SHA-256 above, and
`MODEL_BASE_URL` and `LATIN_RECOGNITION_URL` where to fetch them; check the
SHA-256 before loading. Which recognition model it is, is found from the model
itself.

For tests and tools, `Block::paragraph`, `Block::heading`, `Block::figure`,
`Run::new` and `Figure::new` build a document by hand, starting from
`Document::default()`.

`inspect(input, &opts)` returns an `Inspection`: whether `read` would treat the
document as a scan, each page's size and text source, and the fonts in use that
have no usable `/ToUnicode`. It needs no OCR.

### Command line

Build with the `cli` feature (it also turns on `ocr`):
`cargo install --locked paginaverto --features cli`. It follows CLI.md v0.7.

```sh
paginaverto -i book.pdf                 # convert, the default: writes book.zip
paginaverto convert -i scan.pdf --language tr --ocr-models models/ -o scan.zip
paginaverto inspect -i book.pdf
paginaverto inspect -i a.pdf -i b.pdf --format json
```

`convert` takes one input and writes a zip of `document.json` and `figures/`
(with `figures/cover.jpg` or `.png` when there is a cover):
`-o`, `-f`, `--language`, `--ocr-models <DIR>` (the `.onnx` files, else the
`.rten`, refused unless their SHA-256 matches), `--threads`, `--format`. It never
replaces a file without `-f`, never writes over its input, and a partial file
never takes the output's name. On a terminal, stderr counts the pages; a pipe or
log stays clean.

Exit `0`: the document was written. `1`: written, but a scan lost text on a page.
`2`: could not run, or the PDF was refused, and nothing was written.

Its `--format json` adds `output`, and `summary` holds `pages`, `chapters`,
`blocks`, `figures`, `text_layer`, `embedded_ocr`, `ocr`, `none`, `errors`,
`warnings`. Its `items` are findings on `page N`, with `data` `page`, `problem`:
`PV-OCR-FAILED` (error), `PV-IMAGE-UNDECODABLE` (error in a document read by OCR,
warning otherwise), `PV-IMAGE-NOT-READ` (warning).

`inspect` takes one input or more. Exit `0`: every input read, nothing makes its
text unreadable. `1`: a font whose text cannot be decoded, or a scan with a page
image that cannot be decoded. `2`: could not run, or could not read an input.

`--format json` is the family's envelope (FORMATS.md). `inspect`'s tool-owned parts:

- `summary`: `pages`, `text_layer`, `embedded_ocr`, `scan`, `empty`,
  `reads_as_scan`, `errors`, `warnings`, `infos`.
- `items`, every one a finding with `location` set to `page N` or the font's name:
  - `PV-PAGE` (info), per page; `data`: `page`, `source`, `width`, `height`;
  - `PV-IMAGE-UNDECODABLE` (error in a scan, warning otherwise); `data`: `page`,
    `format`;
  - `PV-FONT-UNREADABLE` (error) and `PV-FONT-NO-TOUNICODE` (info); `data`:
    `subtype`, `pages`.

The page source is read from what the page holds: a page of text over a whole-page
image counts as `embedded_ocr`, whoever made that text. A simple font called
readable can still decode wrongly, if its encoding names glyphs without meaning.

### WebAssembly

`read(pdf: Uint8Array)` returns a `Book`; `version()` returns the version. The
`.d.ts` declares `Book` (`language`, `outline`, `pages`, `chapters`), `Page`,
`OutlineEntry`, `Chapter`, `Run`, `Block` (a union you narrow on `kind`:
`"paragraph"` with `text` and `runs`, and `level` when it is a subheading;
`"figure"` with `mediaType`, `ext` and `data`), `ErrorKind` and
`PaginavertoError`, which is what `read` throws.

## Limits

- OCR reads the Latin alphabet only, with the Latin model; with ocrs's own
  model, ASCII only. Other alphabets need models paginaverto does not take yet.
  The text-layer path has no such limit. Only Turkish and English are measured.
- OCR still misses about one İ in eight on the one Turkish scan measured, read
  as I, even with İ favoured in Turkish.
- OCR lines are cropped straight, so a strongly slanted page reads worse:
  following the slant lost more than it gained on the scan measured.
- On noisy pages, OCR's paragraphs can run together: 4 or 5 of 6 on three of
  the eight generated pages. The line boxes reach into the noise and hide the
  first-line indents.
- OCR with the Latin model takes about twice as long as with ocrs's: 261 s for a
  292-page scan on 10 cores.
- Figures are placed after their page's text, not at their exact position.
  Newly decoded colour figures are JPEGs at quality 90, gray ones PNGs.
  Indexed-colour and CMYK raw images are skipped, and newly decodable images
  that do not look like pictures (under 10,000 pixels; gray ones longer than 8
  times their width or under 1.5% ink). About 16 fragments of larger drawings in
  two books still pass as figures.
- A scan with a text layer keeps a text-less page's image as a figure (a cover,
  a plate) unless it is blank; that figure's box is the whole page, and the page
  reports no problem. Other figures have no box yet. A page built of layers is put together as library
  scans build it: one background and colour layers through soft masks, all
  taken to fill the page; other layouts of layers are not drawn.
- A document classified as a scan goes through OCR on every page, and scans yield
  no figures.
- Tables and equations come out as plain text.
- A PDF made only of vector drawings cannot be read: it has no text layer and no
  image to recognise.
- Cancel is checked between pages, so it waits for the pages being read, and not
  during the load or while OCR's models load.
- The limits bound the work, but are no guarantee of a memory ceiling: a page's
  content is parsed into many times its own size.
- A stream whose `/Length` points at an object with a referenced `/Length` of
  its own is a link lopdf follows with no bound on the depth
  (GHSA-4597-5x94-x3xg), and too deep a chain aborts the process. Every place
  an object could start is checked before lopdf parses the file, and more than
  32 links refuse it as `Error::Open`. A correct PDF has none.
- Four more ways to make lopdf multiply a small file are refused as
  `Error::Open` (`amplify.rs`, `overlap.rs`): object streams whose entries
  overlap (GHSA-9m8p-vcxv-fcwq), encrypted objects that share one `endobj`
  (GHSA-8vv4-5gpm-x2m7), and objects that share bytes, named twice by a
  cross-reference table or lying inside each other, all three when reading them
  would take more than four times their size plus 64 KiB, and `/ToUnicode` maps
  of more than 2,097,152 codes, or 4,194,304 on one page (GHSA-j8wj-j538-pqvm).
  To see the object streams, a PDF that has any is loaded twice, the first time
  with none of them unpacked. An object stream that keeps its own `/Length` in
  an object stream, which the PDF specification forbids, is refused too.
- The language is required for OCR, and recorded. OCR uses it for one thing: in
  Turkish and Azerbaijani, the Latin model favours İ over I and ı over i where it
  hesitates.
- A page image states its resolution, or it is taken at 300 dpi; the page size in
  points follows from that.
- Chapters from a printed table of contents and from the look of the text are
  counted, not checked against a reference. See [Measurements](#measurements).
- An outline's chapter that is found on neither its page nor the next starts at
  the top of its page, wherever its text really begins, and its printed title stays
  in the text as a paragraph.
- A dressed page number in roman numerals (`- xii -`) stays, and so does one
  that is neither the first nor the last block of its page. The command line
  has no switch to keep dressed page numbers yet; the library has.

Since 0.1.4, figures with
filters in front of `DCTDecode` (`/Filter [/FlateDecode /DCTDecode]`) have those
filters undone. epublift's import emitted the still-deflated bytes under an
`image/jpeg` label, which made an invalid EPUB. If the filters cannot be undone,
or the result is not a JPEG, there is no figure.

The engines are pinned exactly (lopdf 0.45.0, ocrs 0.14.0, rten 0.28.0, image
0.25.10, hayro-jbig2 0.5.0, hayro-jpeg2000 0.6.0, hayro-ccitt 0.6.0, tiff
0.11.3), because their behaviour is part of the output. lopdf and image have
not moved since 0.1. A move can change the output, so each is measured: ocrs,
rten and the hayro decoders moved on 2026-12-25 with none, while lopdf 0.48.0
changes the text of 2 of 54 local PDFs and was not taken.
The rest of `Cargo.lock` follows the veripublica family's dependency order:
every crate it shares with a family project before paginaverto (styloria,
epubveri, epubsana, kepubverto, imagoverto) is at that project's released
version, and epublift follows paginaverto. So do not run a plain
`cargo update`; move one crate at a time with `--precise`.

## Measurements

- **Parity, 0.1.0 against epublift cli-v4.5.1,** 2026-10-31, on 18 local PDFs
  (books, two of them scans, one refused): the chapters, paragraphs and figures
  of the 17 that convert are byte-identical, and the refused one gets the same
  error. That measures faithfulness to epublift, not accuracy.
- **0.1.4 against 0.1.3,** 2026-11-04, same 18 PDFs: 11 figures changed, in two
  books (10 of 23, 1 of 9), and all 11 are now JPEGs. Chapters, paragraphs, the
  other figures and the refusal are the same.
- **Public accuracy set, 2026-11-05, 0.2.0.** Known text, about 1,100
  characters each of English and Turkish written for this set
  (`crates/paginaverto/tests/corpus/`). It is small and synthetic: it catches
  regressions and shows the size of a problem, and it is no estimate for real
  books. No language counts as supported on it yet.
  - **Text layer** (`tests/accuracy.rs`, nine ways of laying out a line, run in
    CI): CER 0.00% and every paragraph found, in both languages. 0.1.4 had up to
    17.96% (English) and 12.37% (Turkish) on the layouts where it lost spaces.
  - **OCR** (`tools/ocr-accuracy`, by hand, ocrs 0.13.1, 200 dpi), CER:

    | | Arial clean | Arial noisy | Times clean | Times noisy |
    | --- | ---: | ---: | ---: | ---: |
    | English | 1.20% | 3.70% | 1.85% | 5.46% |
    | Turkish | 13.04% | 16.01% | 14.09% | 17.26% |
    | Turkish, letters folded to ASCII | 7.38% | 10.74% | 8.72% | 12.18% |

    Paragraphs found, of the 6 in each text: 6 on every clean page, up from 12.
    Noisy pages give 16 to 19, down from 22 to 27: the lines join correctly, and the
    rest are stray letters OCR sees in the noise.

    The model's ASCII alphabet costs Turkish about 5.5 points. The other part of
    the gap to English (about 6 points on clean pages) is the model reading
    Turkish words badly even without those letters.
- **Public accuracy set, OCR with the Latin model,** 2026-11-05, same pages,
  CER:

  | | Arial clean | Arial noisy | Times clean | Times noisy |
  | --- | ---: | ---: | ---: | ---: |
  | English | 0.28% | 0.19% | 0.37% | 0.28% |
  | Turkish | 0.29% | 0.58% | 0.58% | 0.48% |
  | Turkish, letters folded to ASCII | 0.19% | 0.48% | 0.48% | 0.38% |

  Paragraphs of 6: 6 on every clean page; 4 to 6 on the noisy ones. The same
  pages as a folder of PNGs and as one multi-page TIFF give the same text as the
  PDF.

  CI runs the same set on Linux with Liberation Sans and Serif, the fonts metric
  copies of Arial and Times, and fails above 2.00%. On a Mac: 0.19% to 0.86%.
  That run found ocrs giving one line after the lines below it, which put it at
  the end of the page (11.60% on one page); each column's lines are now put top
  to bottom, which made it 0.29%.
- **One Turkish scan with OCR,** 2026-11-05, 292 pages of JBIG2 and JPEG 2000,
  against the publisher's EPUB of the book (65,127 words, perhaps another
  edition). Share of its words found, counted as a bag of words; in brackets,
  the share of ours that are in it:

  | | Found | (Ours in it) |
  | --- | ---: | ---: |
  | ocrs's model | 55.70% | (48.60%) |
  | Latin model, crop with a margin of 0.1 line | 90.38% | (93.94%) |
  | Latin model, no margin | 94.30% | (95.38%) |
  | Latin model, no margin, each column top to bottom | 94.18% | (95.24%) |
  | The same, İ and ı favoured as Turkish (as shipped) | 95.40% | (96.09%) |
  | Latin model, margin of 0.25 line | 38.07% | (66.01%) |
  | Latin model, crop turned to the line's slant | 69.02% | (91.61%) |

  The reference has 35,094 of ş ğ ı ç ö ü and 1,059 İ; ours 34,716 and 983
  (34,165 and 712 before İ and ı were favoured). Paragraphs 2,219, against the
  reference's 2,061; in order, 88.39% of the reference's words line up with ours,
  87.33% before İ and ı were favoured, 86.12% before the columns were sorted.
  Favouring them by a factor of 3, 10 and 30 found 94.91%, 95.40% and 95.41%; at
  30 the i fell below the reference's count, so 10 is used. Without flattening the
  lighting, 90.27% instead of 90.38%. 0.2.0 refused this scan.
- **The 18 PDFs, 0.3 against 0.2.0,** 2026-11-05: 7 byte-identical. 5 with a
  text layer differ only in 29 page problems, now `image_not_read` instead of
  `undecodable_images`. 2 gained figures from JBIG2 images, 23 to 64 and 9 to
  31, with their text the same; all 175 new images in them were looked at, and
  the rule keeps every picture seen. Of 34 text-less pages in 6 scans with a
  text layer, each looked at, 13 now keep their image (covers, plates, end papers
  and a pale worksheet, most of them put together from layers); 21 are blank or
  hold only a library stamp or a shelf mark.
- **Paragraph indents,** 2026-11-05, same 18 PDFs: an indent now counts from 0.6
  of the font size, where it had to be more than one. One book indented by
  exactly one font size goes from 1,652 to 2,543 paragraphs; those over 3,000
  characters from 98 to 6, over 6,000 from 16 to 0; the 6 left are not looked
  at. Another book keeps its 7 such paragraphs: the page looked at has lines of
  even indent and ragged ends, likely verse or a list, where line ends say
  nothing. Five others gain 1 to 21 paragraphs; the book measured against
  Mistral is unchanged. The JBIG2/JPX scan reads (above). The 2-page
  English scan: 1,368 to 1,373 characters, equally word-like. The 15-page
  Turkish scan, whose pages hold little text, gives 976 to 572 characters, a fifth
  of them word-like either way.
- **Text path on one Turkish book,** 0.1.4 against 0.2.0, against a
  Mistral OCR export (not ground truth): words matching 95.80% to 98.85%, wrongly
  split 1,222 to 16, paragraphs 1,023 to 2,308 (Mistral 2,458).
- **epublift's earlier numbers,** on one book each: about 99.8% word overlap for
  a born-digital book, about 92% word accuracy for OCR of a clean prose scan.

- **Chapters, 0.2.0,** 2026-11-05, same 18 PDFs, against the commit
  before. Eleven are byte-identical, and one is refused the same. Three kept every
  word and only changed levels, with no usable outline, so a printed table of
  contents decided: 154 to 23, 223 to 56 and 28 to 23 chapters. Their outlines,
  where they have one, are one entry per page with 1 or 3 distinct titles among 299
  and 570, and one more of that kind is ignored at 8 of 37. Three have real outlines
  and now have one chapter per top-level entry, plus what comes before the first:
  5 to 6 (6 entries), 9 to 13 (12), 9 to 45 (44). They lost no letters. Of those 62
  entries, 31 were found on their page or the next, 31 are titles only the outline
  holds.
- **OCR paragraphs, 0.2.0,** 2026-11-05: on the two scans read by OCR,
  357 to 278 paragraphs on one with few letters on its pages, 26 to 5 on the other,
  with the same letters on that one. The first keeps 61 more letters of 543; a short
  line that now joins a paragraph is no longer dropped as a head or page number,
  which is the likely reason, not checked. The other 15 PDFs that read are unchanged.
- **Italics, 0.2.0,** 2026-11-05, on one Turkish book against Mistral's
  export, which is not ground truth. Of Mistral's 107 italic spans counted here, 102
  are italic in ours and 105 are in our text at all. Ours has 169 italic runs, 100 of
  which Mistral marks; whether the other 69 are right is not known.
- **Boxes, 0.2.0,** 2026-11-05, share of text blocks with a position:
  99 to 100% on 9 PDFs, 43 to 85% on 3, and 0 to 4% on 5, which are read through
  lopdf or by OCR on a turned page. One scan is refused.
- **`inspect`, 0.2.0,** 2026-11-05, same 18 PDFs: all read. The one
  known JBIG2 scan reports 292 of 292 pages undecodable, exit `1`. In 7 of the PDFs
  with text, 1 to 23 image-only pages are in a format that cannot be decoded; those
  report warnings, exit `0`. Since 0.3 those images decode.
- **Threads, 0.2.0,** 2026-11-05, same 18 PDFs on 10 cores: chapters,
  paragraphs and figures byte-identical to one thread and to the commit before.
  That is at 1 and 8 threads, and at 1, 2, 4 and 8 on the two scans. Text layers
  read 3.7 to 5.1 times faster at 8 threads on the larger books. OCR, on one small
  scan repeated to 180 pages: 13.6 s and 363 MB at 1 thread, 10.5 s and 594 MB at
  2, 9.3 s and 961 MB at 4, 9.3 s and 1,387 MB at 8. Hence at most 4 by default.
  Larger page images would cost more memory; that is not measured. The default
  limits refused none of the 18.
- **The stream-length check, 0.3.2 against the commit before,** 2026-11-19, on
  12 local PDFs: the 11 that convert give byte-identical zips, and the one
  refused gets the same error. On a 15 MB file, `inspect` takes 0.07 s
  instead of 0.06 s.
- **The checks for shared bytes and CMaps, against 0.3.10,** 2026-12-25, on 54 local
  PDFs, 15 with object streams and none encrypted: the 40 that convert give
  byte-identical zips, and the others the same errors. On a 15 MB file with
  object streams, `inspect` takes 0.15 s instead of 0.08 s. Loading reads 0.99 times
  the file at the median and 1.45 times at most; the limit is 4.
- **Dressed page numbers, against 0.3.7,** 2026-12-10, on the same 12 local
  PDFs: 10 of the 11 that convert give byte-identical zips, and the refused one
  the same error. The eleventh prints its page number and a two-word running
  head (`12 Aaaaa Aaaaaaa`) where it was read into the first paragraph of 50
  pages: all 50 are cut (numbers 12 to 292, rising throughout), nothing else
  is lost, 36 paragraphs broken across a page join again (1,108 to 1,072
  blocks), and 3 words broken by a hyphen there are whole again. The public
  text-layer set is unchanged (CER 0.00%, every paragraph). The rule follows
  the one an epublift contributor wrote (epublift PR #71); the code is
  paginaverto's own.

## Layout

- `crates/paginaverto`: the library. The `ocr` feature pulls `paginaverto-ocr`.
- `crates/paginaverto-ocr`: character recognition (ocrs + rten).
- `crates/paginaverto-wasm`: browser bindings and the web page (`demo/`),
  deployed to GitHub Pages on every push to `main`.
- `scripts/`: `bump.sh`, `preflight.sh`, `wait-runs.sh`, `release-verify.sh`.

Edition 2024, minimum Rust version 1.97.

## Build and test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --features paginaverto/ocr -- -D warnings
cargo clippy --workspace --all-targets --locked --features paginaverto/cli -- -D warnings
cargo test --workspace --locked && cargo test --workspace --locked --features paginaverto/cli
cargo +1.97 check --workspace --locked --features paginaverto/cli
```

The OCR accuracy tool stays out of the workspace:

```sh
cd tools/ocr-accuracy && cargo run --release -- <models dir> <font.ttf> ...
```

Test fixtures are generated in the tests from known text (`tests/generated.rs`).
None comes from anyone's documents.

A `v*` tag releases everything: the GitHub Release page from the tag's
`CHANGELOG.md` section, crates.io and npm through trusted publishing.

## Contributing and licence

Pull requests are welcome under AGPL-3.0-only; contributors keep their
copyright and sign nothing (`CONTRIBUTING.md`). Issues are welcome too.

AGPL-3.0-only (`LICENSE`, `LICENSING.md`); until 0.3.6 it was also offered
under a commercial licence. Extracting a document's text puts no licence on the
result. The ocrs models are CC BY-SA 4.0, and paginaverto does not distribute
them. Never add a dependency that is AGPL-only or more restrictive.

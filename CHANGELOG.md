# Changelog

All notable changes to `paginaverto` (and `paginaverto-ocr` and
`paginaverto-wasm`, which track the same version) are documented here. Each
version's section is also its GitHub Release notes.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).
paginaverto is pre-1.0, so breaking changes land as minor-version bumps
(`0.x.0`), per [Cargo's SemVer compatibility
rules](https://doc.rust-lang.org/cargo/reference/semver.html).

## [Unreleased]

## [0.3.12] - 2026-12-25

### Changed

- **The OCR engine is brought up to date:** `ocrs` 0.14.0 and `rten` 0.28.0,
  from 0.13.1 and 0.26.0. On the public accuracy set, 8 pages in English and
  Turkish, every error rate and paragraph count is the same as before, and so
  is the time it takes. The model files stay the same.
- **The image decoders are brought up to date:** `hayro-jbig2` 0.5.0,
  `hayro-jpeg2000` 0.6.0 and `hayro-ccitt` 0.6.0.
- **14 more crates in `Cargo.lock` move to newer releases,** among them `zip`
  9.10.1, `zune-jpeg` 0.5.19, `thiserror` 2.0.24 and `wasm-bindgen` 0.2.131.
  `tokio` now appears in the lock file through `js-sys`, for Emscripten only: no
  build of paginaverto compiles it.
- The output is unchanged: on 54 local PDFs, 40 convert to the same document
  and the same figures as with 0.3.11, and the others get the same errors.
  Among them are 8 with JBIG2, 9 with JPEG 2000 and 3 with fax images. `lopdf`
  stays at 0.45.0: 0.48.0 changes the text of two of them.

## [0.3.11] - 2026-12-25

### Security

- **Four kinds of small PDF that filled the memory are refused.** The first
  three have an advisory and no fixed lopdf release yet (0.48.0 and earlier are
  affected). paginaverto now checks for all four itself and returns
  `Error::Open`:
  - An object stream that names the same large object thousands of times
    ([GHSA-9m8p-vcxv-fcwq](https://github.com/J-F-Liu/lopdf/security/advisories/GHSA-9m8p-vcxv-fcwq)).
    A 43 KB file took 1.3 GB, past `Limits::max_stream_bytes`.
  - An encrypted file whose objects all run to the same `endobj`
    ([GHSA-8vv4-5gpm-x2m7](https://github.com/J-F-Liu/lopdf/security/advisories/GHSA-8vv4-5gpm-x2m7)).
    A 565 KB file took 1 GB, before any password was tried.
  - A font whose `/ToUnicode` map covers up to four billion codes
    ([GHSA-j8wj-j538-pqvm](https://github.com/J-F-Liu/lopdf/security/advisories/GHSA-j8wj-j538-pqvm)).
    More than 2,097,152 codes in one map, or 4,194,304 in the maps of one
    page's fonts, refuse the file; a map of every 2-byte code has 65,536.
  - A file whose objects share the same bytes: a cross-reference table that
    names one object many times, or streams that lie inside each other. lopdf
    0.45 reads those bytes again for each. A 106 KB file took 930 MB. A file is
    refused when loading it would read more than four times its size; the
    highest of the local PDFs reads 1.45 times.

  All four test files are now refused in about 10 ms with 6 MB. On 54 local PDFs
  the output is unchanged: the 40 that convert give byte-identical zips, and
  the others the same errors. None of the 54 is encrypted; encrypted PDFs are
  tested on generated ones only. The checks add about 70 ms to a 15 MB file.

### Fixed

- A `/ToUnicode` range that starts at the very top of the 32-bit codes no
  longer overflows, which panicked in debug builds.

## [0.3.10] - 2026-12-20

### Changed

- **Dependencies brought up to date.** 5 crates in `Cargo.lock` move to
  newer releases: `block-buffer` 0.12.3, `cc` 1.15.0, `rangemap` 1.10.0,
  `smallvec` 1.16.7 and `zip` 9.10.0. No dependency requirement and no
  library code changed. The output is unchanged: on 12 PDFs, the 11 that
  convert give byte-identical zips, and the one refused gets the same error.

## [0.3.9] - 2026-12-19

### Changed

- **Dependencies brought up to date.** 18 crates in `Cargo.lock` move to
  newer releases, among them `chrono` 0.4.46, `indexmap` 2.15.0, `memchr`
  2.8.4, `moxcms` 0.8.2 (with `pxfm` 0.2.2), `rand` 0.10.5, `zlib-rs` 0.6.10
  and `zune-jpeg` 0.5.17. No dependency requirement and no library code
  changed. The output is unchanged: on 12 PDFs, the 11 that convert give
  byte-identical zips, and the one refused gets the same error.

## [0.3.8] - 2026-12-10

### Added

- **Page numbers printed with something around them go:** `- 12 -`,
  `X 12 X`, `~ 12 ~`, and a number with a short running head such as
  `12 Book Title`. Until now each came through as a paragraph of its own, and
  where the PDF put it inside the text of the next page, it sat in the middle
  of the sentence that ran across the page. Now it is removed, the sentence is
  joined again, and a word broken by a hyphen there is made whole. A dress
  counts when it recurs at the top or bottom of at least a quarter of the
  pages and its numbers rise, so a numbered chapter title stays. On 12 local
  PDFs, one book changes: 50 such numbers cut, 36 paragraphs rejoined, 3
  hyphenated words made whole; the other ten that convert are unchanged.
- **`Options::keep_decorated_page_numbers`** keeps them, as 0.3.7 did. Bare
  numbers and running heads still always go. The command line has no switch
  for it yet.

## [0.3.7] - 2026-12-10

### Changed

- **paginaverto is licensed under AGPL-3.0-only alone.** It is no longer also
  offered under a commercial licence, and `LICENSE-COMMERCIAL.md` is gone from
  the repository, the crates, the release archives and the npm package. Pull
  requests are now welcome under AGPL-3.0-only; contributors keep their
  copyright and sign nothing (`CONTRIBUTING.md`). Earlier versions keep the
  terms they were released under.
- **The CI audit runs `cargo audit` directly** (cargo-audit 0.23.0) instead of
  through `rustsec/audit-check`. The job is faster and needs only read access.

### Security

- **`serde_json` moves to 1.0.157**, which fixes RUSTSEC-2026-0649,
  RUSTSEC-2026-0650 and RUSTSEC-2026-0659. paginaverto only writes JSON (the
  CLI's output) and never parses untrusted JSON, so none of the three reached
  it.
- **`serde`, `serde_core` and `serde_derive` move to 1.0.230**: 1.0.229 was
  yanked.

## [0.3.6] - 2026-12-04

### Changed

- **Dependencies brought up to date.** 4 crates in `Cargo.lock` move to newer
  patch releases: `sha2` to 0.11.3, `pin-project-lite` to 0.2.19, `zune-core`
  to 0.5.4 and `android_system_properties` to 0.1.7. The `sha2` and
  `pin-project-lite` versions used before were yanked from crates.io. `sha2`
  0.11.2 also has an advisory
  ([GHSA-3wc7-wpgp-g7qq](https://github.com/RustCrypto/hashes/security/advisories/GHSA-3wc7-wpgp-g7qq))
  about SHA-384 and SHA-512 on 32-bit RISC-V, which none of the released
  binaries target. The output is unchanged: on 12 PDFs, the 11 that convert
  give byte-identical zips, and the one refused gets the same error.

## [0.3.5] - 2026-11-29

### Changed

- **Dependencies brought up to date.** 10 crates in `Cargo.lock` move to
  newer patch or minor releases, among them `zip` from 9.8.2 to 9.9.0 (it
  writes the CLI's output) and `nix` from 0.31.4 to 0.32.0 (macOS and the
  BSDs only). The output is unchanged: on 12 PDFs, the 11 that convert give
  byte-identical zips, and the one refused gets the same error.
- **`homepage` removed from the crates.io manifests**, where it only
  repeated `repository`. Newer Cargo warns about it. crates.io still links
  the repository. The npm package keeps its homepage.

## [0.3.4] - 2026-11-26

### Changed

- **Dependencies brought up to date.** 17 crates in `Cargo.lock` move to
  newer patch or minor releases. Among them, `zip` goes from 9.5.1 to 9.8.2
  (it writes the CLI's output), `regex` to 1.13.2 and `rand` to 0.10.4. No
  manifest changed. The output is unchanged: on 12 PDFs, the 11 that convert
  give byte-identical zips, and the one refused gets the same error.

## [0.3.3] - 2026-11-19

### Security

- **A PDF can no longer crash the program through a chain of stream
  lengths.** lopdf, the PDF parser underneath, reads a stream's `/Length`
  that points at another stream by parsing that one first, and so on down
  the chain, with no bound on the depth
  ([GHSA-4597-5x94-x3xg](https://github.com/J-F-Liu/lopdf/security/advisories/GHSA-4597-5x94-x3xg),
  every lopdf release so far). A file of 400 KB with a chain of 5,000 such
  streams overflowed the stack and aborted the process: not a panic, so
  `read` could not turn it into an error, and the program using paginaverto
  went down with it. paginaverto now checks the file before lopdf parses it
  and refuses one with more than 32 such links as `Error::Open`. A correct PDF
  has none, since a length is a number. The output is unchanged: on 12 local
  PDFs, the 11 that convert give byte-identical zips, and the one refused gets
  the same error. The check adds about 15 ms to a 15 MB file.

## [0.3.2] - 2026-11-11

### Changed

- **Dependencies brought up to date.** 21 crates in `Cargo.lock` move to
  newer patch releases. Among them, `zip` goes from 9.3.0 to 9.5.1 (it writes
  the CLI's output), `flate2` to 1.1.11 and `wasm-bindgen` to 0.2.130. No
  manifest changed. The output is unchanged: on 12 PDFs, the 11 that convert
  give byte-identical zips, and the one refused gets the same error.

## [0.3.1] - 2026-11-06

### Added

- **The cover.** When page 1 of a PDF is a cover, a page image with no text
  drawn over it and little text in its text layer or read by OCR,
  `Document::cover` holds its picture and nothing of page 1 is in `blocks`.
  Before, a scan's cover came out as paragraphs of its OCR layer or of what OCR
  read, and a cover image as the first figure. The picture is the PDF's own
  JPEG where it is one, else put together from the page's layers; its size is
  the PDF's, and what to make of it is the reader's to decide. In `document.json`
  it is `cover`, with the file `figures/cover.jpg` (or `.png`), and in the npm
  package `Book.cover`. On 18 local PDFs, 12 covers were found and each looked
  at, with no false one; page 1 of the 3 articles and of a scanned page of text
  is left alone. Not found yet: 2 covers whose lettering is set in fonts over
  the picture, which only drawing the page would give.
- **Page layers through a stencil mask.** A scan page put together from a
  background and a colour layer now also takes a layer shown through a stencil
  `/Mask`, as some scanners make them, and not only through a soft mask; and
  at the size of its largest layer.

### Fixed

- **Soft hyphens join the word they break.** Some PDFs end a line with a soft
  hyphen (U+00AD) rather than `-`. It stayed in the text with a space after it,
  so a reader showed the word in two pieces, and search and text-to-speech
  broke. Now it joins the two halves, across a page too, and goes. 4 of 18 local
  PDFs had them, 1,794 to 4,570 each; none is left.
- **One large glyph no longer splits a paragraph.** A line's size was that of
  its largest glyph, so a large list number or one odd glyph made the line look
  like a change of font, and the paragraph broke there. A line's size is now
  the size most of its characters are set in. 5 of 18 local PDFs have 14 to
  142 fewer blocks, and one has 2 more. Paragraphs starting in lower case fell
  on those five (82 → 71, 79 → 67, 82 → 46, 22 → 5, 503 → 428) and rose by 2 on
  the sixth. Headings and figures are unchanged.

## [0.3.0] - 2026-11-06

### Added

- **Turkish scans read as Turkish.** OCR can now read lines with PaddlePaddle's
  PP-OCRv5 Latin model (`LATIN_RECOGNITION`, 8 MB, Apache-2.0), whose alphabet
  holds ç ğ ı İ ö ş ü â î û and the other Latin-script letters. ocrs still finds
  the lines. On the public accuracy set, the character error rate fell from
  13.04–17.26% to 0.29–0.58% in Turkish, and from 1.20–5.46% to 0.19–0.37% in
  English. On one Turkish scan, checked against the publisher's EPUB, the share
  of its words found rose from 55.70% to 95.40%. The set is small and synthetic,
  and the scan is one book, so no language counts as supported yet. Only Turkish
  and English are measured.
- **Turkish İ and ı.** With the content language `tr` (or `az`), OCR favours the
  dotted capital İ over I and the dotless ı over i where the model hesitates
  between them. On the Turkish scan, İ found rose from 712 to 983 of 1,059, and
  words found from 94.18% to 95.40%. The language had been required for OCR but
  unused; this is its first use.
- **Every image format a PDF scan uses:** JBIG2, JPEG 2000 and CCITT fax, and
  raw images at 1, 2 or 4 bits, CMYK, indexed colour and image masks. All pure
  Rust. A scan stored this way used to be refused; the one measured now reads.
  In a PDF with a text layer, such images now become figures instead of being
  skipped, if they look like pictures: at least 10,000 pixels, and, for
  gray ones, no longer than 8 times their width and at least 1.5% ink. In two
  books, 175 such images were looked at one by one. The rule keeps every
  drawing, chart, photo and icon seen, and drops the rules, specks and empty
  boxes; about 16 fragments of larger drawings still pass. Those books gained
  figures, 23 to 64 and 9 to 31, and their text is unchanged. Indexed-colour and
  CMYK raw images are still skipped.
- **Covers and plates of scans with a text layer:** a page whose layer holds no
  text keeps its image as a figure, unless it is blank. A page built of layers,
  as library scans build them (a background, and over it a colour layer shown
  through a text mask), is put together first. On the 18 PDFs, 34 such pages,
  each looked at: 13 kept (covers, plates, end papers and a pale worksheet), 21
  blank or holding only a library stamp or a shelf mark. A page counts as blank
  when less than 3% of it differs from its paper. A kept page's figure has the
  page as its box, so a reader knows where it came from, and the page is no
  longer reported as `image_not_read`.
- **Newly decoded colour figures are JPEGs** at quality 90; gray ones stay
  exact PNGs. On 9 put-together pages of a library scan, 53.1 MB as PNG became
  18.4 MB, at a PSNR of 38.9 dB at worst.
- **`paginaverto::recognises(language)`** says whether OCR with the Latin model
  can read a language: its BCP-47 tag is written in Latin letters and the model
  has every one of them. True for 51 languages and Serbian in Latin letters
  (`sr-Latn`), with Turkish and English the only ones measured; false for other
  scripts, a script subtag other than `Latn`, and Azerbaijani, Vietnamese and
  Uzbek, whose letters the model lacks.
- **Constructors for tests and tools:** `Block::paragraph`, `Block::heading`,
  `Block::figure`, `Run::new` and `Figure::new`, with `Document::default()`, so a
  caller can build a document by hand.
- **Page images as input:** a PNG, JPEG or TIFF file (every page of a
  multi-page TIFF), or a folder of them, read in natural name order.
  `read` and `paginaverto -i` take them as they take a PDF; the format is found
  from the bytes. Each image is one page, sized from its resolution or taken at
  300 dpi.
- **Offline OCR, step by step,** in `AGENTS.md`: which two files to download
  once, their checksums, and how to use them on a machine with no network. The
  command-line tool's help and its error for a missing model point there.

### Changed

- **The command-line tool prefers the Latin model** when `--ocr-models` holds
  it. With only ocrs's own recognition model, which reads ASCII, the text is the
  same as in 0.2.0.
- **A text-layer page holding only an image** that decodes is reported as
  `image_not_read`, not `undecodable_images`: 29 pages in 5 of the 18 PDFs
  measured. Their text is unchanged.
- **OCR lines out of place are put back.** ocrs can give a line after the
  lines below it, which put it at the end of its page. Within each column, lines
  now go top to bottom.
- **CI runs OCR** on the public accuracy set with the published models, and fails
  above a character error rate of 2%.
- **OCR takes longer with the Latin model:** 261 s for a 292-page scan, where
  ocrs's model took 139 s.
- **`Error::UndecodableImages`** now means the images failed to decode, not
  that their format is unknown to paginaverto.
- **`THIRD-PARTY-NOTICES.md`** ships in `paginaverto-ocr` and with the
  binaries: PaddleOCR's list of characters is built in, under Apache-2.0.
- The web binding's `.wasm` grows with the image decoders, from 2.70 to 3.59 MB
  (1.08 to 1.34 MB gzipped).

### Fixed

- **Paragraphs indented by exactly one font size** now start where they should.
  The indent had to be more than one font size, so one book read as 98
  paragraphs of over 3,000 characters, 16 of them over 6,000; now 6 and none,
  from 1,652 to 2,543 paragraphs. Five other PDFs gain 1 to 21 paragraphs, and
  the book measured against Mistral is unchanged.

## [0.2.0] - 2026-11-05

### Added

- **A public accuracy set:** known English and Turkish text, read back from
  generated PDFs. The text-layer path runs in CI on nine ways of laying out a
  line, with a character error rate of 0.00%; 0.1.4 reached 17.96% on some.
  `tools/ocr-accuracy` measures the OCR path by hand: 1.20% to 5.46% for English
  and 13.04% to 17.26% for Turkish. The set is small and synthetic, so no language
  counts as supported on it yet. Details are in `AGENTS.md`.
- **`Error::UndecodableImages`** names the formats (JBIG2, JPEG 2000, CCITT fax)
  when every page image of a scan is in one that cannot be decoded yet. Such a
  PDF used to end in `OcrFoundNothing`, which blamed the images' quality, after
  the caller had fetched the models. `Error` is `#[non_exhaustive]`, so this is
  additive; the npm package's `ErrorKind` gains the same name.

- **A structured document.** `read` returns a `Document`: the file's metadata and
  outline, each page's size and where its text came from (`text_layer`,
  `embedded_ocr`, `ocr` or `none`), and one flat list of headings with levels,
  paragraphs and figures in reading order. Blocks carry their positions and italic
  runs where the reading knows them. `Document::chapters()` gives the chapters.
- **Pages that cannot be read are reported instead of silently left empty.**
  `Page::problems` holds `ocr_failed`, `undecodable_images` or `image_not_read`, and
  the rest of the document is still returned.
- **A command-line tool.** `paginaverto -i book.pdf` writes `book.zip`, holding
  `document.json` and `figures/`. `paginaverto inspect` reports, page by page,
  whether the text comes from a text layer, an OCR layer embedded over a page image,
  or a scan only OCR can read, and lists the fonts with no usable `/ToUnicode` map.
  It follows the family's CLI convention v0.7, with the shared JSON report under
  `--format json`. Binaries for Linux, macOS and Windows, on x86_64 and ARM64, are
  on the release page. All eight were built by the release workflow, and six were
  started there; the x86_64 macOS and ARM64 Windows ones were built but never
  started. OCR has run only on an ARM64 Mac, because the models cannot be downloaded
  for CI. From crates.io:
  `cargo install --locked paginaverto --features cli`. The library has the same
  report as `paginaverto::inspect`.
- **Limits (`Options::limits`):** the file's size, the number of pages, what one
  stream and one page's content may decode to, and the pixels of one image. Going
  over one refuses the document with `Error::LimitExceeded`, which names it. The
  defaults (4 GiB, 50,000 pages, 1 GiB, 128 MiB, 256 million pixels) refused none
  of the 18 PDFs measured. Compressed object streams are covered too, which lopdf
  would otherwise drop silently, making the PDF look like a scan.
- **Cancel (`Options::cancel`):** stops a read from another thread, between pages,
  with `Error::Cancelled`.
- **Progress (`Options::progress`):** reports each page as it finishes.

### Changed

- **`read` returns a `Document`; `Book`, its `Chapter` and `Block` are gone.** This
  is the breaking change of the release. `document.chapters()` replaces
  `book.chapters`, and a block's text is `block.text()`. The npm package's `Book`
  keeps its shape and gains `language`, `outline` and `pages`; a subheading in it is
  a paragraph with a `level`.
- **Chapters follow the PDF's own table of contents.** A real outline now sets them,
  one per top-level entry: 9 to 45 chapters on a book with 44 entries, 9 to 13 with
  12, 5 to 6 with 6. Outlines that only name each page are ignored. Without an
  outline, a printed table of contents tells chapters from subheadings, which stay
  in the chapter as headings of level 2: 223 to 56 and 154 to 23 chapters on two
  books whose subheadings had each become a chapter. Measured by count only, since
  these books have no reference for their chapters. PDFs with neither read as before.
- **A scan refused for lack of OCR no longer says OCR is coming later.** It is here.
- **OCR's lines join into paragraphs,** by their gaps and first-line indents, instead
  of each line being a paragraph: 6 paragraphs of 6 on clean generated pages, where
  there were 12.
- **Pages are read in parallel,** on every core but two (`Options::threads`). The
  output does not depend on the thread count: byte-identical on 18 PDFs at 1 and 8
  threads. Text layers read about 4 times faster on 10 cores. OCR uses at most 4
  threads by default and gains less, about 1.5 times on one scan, since the models
  run on a pool of their own.
- **Better text from PDFs with a text layer.** Parity with epublift cli-v4.5.1
  ends here: this changes the output of most books.
  - Our own extractor now follows the text position properly: showing text
    advances it, character, word and horizontal spacing count, a large `TJ`
    adjustment is a word space, and `q`/`Q` save the text state.
  - It is now the first choice. lopdf's reading is the fallback where ours lost
    letters or clearly glues words. A scan's text layer placed word by word no
    longer comes out as one word per paragraph.
  - Paragraphs: one stray outdented line no longer makes a page look indented, a
    lower-case line never starts a paragraph, a change of font size or of
    capitals does, and a paragraph continues across a page.
  - Running heads: one that names a short chapter is caught, and the Turkish
    capitals (İ, Ç, Ş, …) now match when heads and headings are compared.
  - The smaller inherited faults are gone: a full-page image in the page tree's
    `/Resources` counts, a chapter's minimum body is counted in characters, the
    quality gate counts chapter titles, and text never holds Unicode
    noncharacters such as U+FFFE.

  On one Turkish book with a reference, the words matching it rose from 95.80%
  to 98.85%, and words wrongly split fell from 1,222 to 16.

## [0.1.4] - 2026-11-04

### Fixed

- **Figures stored as `/Filter [/FlateDecode /DCTDecode]` are real JPEGs now.**
  The bytes came out still deflated under an `image/jpeg` label, so an EPUB
  built from them was invalid. Every filter in front of `DCTDecode` is now
  undone, each with its own `/DecodeParms`. If that fails or does not end in a
  JPEG, there is no figure. Scans read through OCR take the same path.

  This is the one deliberate break of parity with epublift cli-v4.5.1 in the
  0.1 series. Compared with 0.1.3 on 18 local PDFs, 11 figures in two books
  changed, and all 11 are now JPEGs. Chapters, paragraphs, every other figure
  and the one refusal are the same.

### Changed

- The web page uses family-web template v8 (family-web v0.8.0): its offline
  list of family tools now names all six, imagoverto and paginaverto
  included. No visible change online, where the list already came from
  family-web.
- `README.md` is now a short introduction. The API, limits, measurements and
  layout moved to the new `AGENTS.md`.

## [0.1.3] - 2026-10-31

### Added

- **TypeScript types for `@veripublica/paginaverto-wasm`.** `read()` returned
  `any`; it now returns a `Book`. The `.d.ts` declares:
  - `Book`, `Chapter`, and `Block`, a union you narrow on `kind`
    (`"paragraph"` with `text`, `"figure"` with `mediaType`, `ext` and
    `data`);
  - `ErrorKind` and `PaginavertoError` for what `read()` throws.

  Checked with `tsc --strict`: correct use compiles; reading `data` from a
  paragraph, or using a possibly `null` title as a string, is an error. No
  change at runtime, and none to the Rust crates.

## [0.1.2] - 2026-10-31

### Added

- **On crates.io and npm.** `paginaverto` and `paginaverto-ocr` are on
  crates.io, so `paginaverto = "0.1"` replaces the git dependency. The
  browser binding is on npm as `@veripublica/paginaverto-wasm`. From here
  on, every release publishes all three from its tag, through trusted
  publishing (no stored token).

- **OCR models in ONNX form,** the files ocrs serves today:
  `paginaverto::ONNX_MODELS` names them and gives their SHA-256. The `.rten`
  files (`paginaverto::MODELS`) still load, but the ocrs bucket answers 403
  for them, so a fresh install could not get them. The format is detected
  from the bytes.
  - Measured 2026-10-31 on 18 local PDFs: the text is byte-identical with
    either form, at the same speed. That covers both scans with readable
    text, and the scan refused the same way with both.

## [0.1.1] - 2026-10-31

### Added

- **A web page:** <https://veripublica.github.io/paginaverto/> reads a PDF's
  text and chapters in the browser, with nothing installed and no upload.
  - It reads PDFs with a text layer. Scans need OCR, which the page does not
    have yet.
  - The new `paginaverto-wasm` crate gives JavaScript `read()` and
    `version()`.
  - On 18 local PDFs, its output is identical to the native build's.

### Fixed

- `Error::Open` keeps its cause. A file that is not a PDF reads "couldn't
  parse input: invalid file header" again, not only "couldn't parse input".
  Found by epublift's parity check. No output changes.

## [0.1.0] - 2026-10-31

The first release: epublift's PDF import (cli-v4.5.1), rewritten as a
library with the same output, so that epublift can build on it.

### Added

- **`paginaverto::read`** turns a PDF into a book: chapters, each with an
  optional title and its paragraphs and figures in reading order. It reads:
  - **born-digital PDFs.** Simple fonts and Type0/CID fonts with a
    `/ToUnicode` map are both read, and word spaces come from the fonts'
    real glyph widths;
  - **scans with an embedded OCR text layer.** That layer is reused;
  - **pure scans**, through character recognition (the `ocr` feature, with
    ocrs models the caller supplies).
- **Structure:**
  - running heads and feet and page numbers are removed;
  - words split by a line-break hyphen are joined;
  - headings start chapters, found by capitals, or by font size on
    born-digital pages.
- **Figures:** JPEG images come through verbatim; raw gray and RGB images
  are re-encoded as PNG.
- **Errors are values.** A PDF that cannot be read is refused with an
  `Error` saying why. A panic in a dependency comes back as
  `Error::Internal`; it never reaches the caller.
- **OCR models:** `paginaverto::MODELS` names the two ocrs model files and
  their SHA-256. paginaverto never downloads them.
  - As of 2026-10-31 the ocrs bucket no longer serves the `.rten` files.
- **Measured parity:** on 18 local PDFs, two of them scans and one refused,
  chapters, paragraphs and figures are byte-identical to epublift
  cli-v4.5.1's import, and the refusal is the same kind. epublift's own
  check, entry by entry in the built EPUBs, agrees.

### Known limits

They are kept on purpose for parity, to be fixed from 0.2.0 on, each one
measured:

- OCR reads ASCII only (the ocrs 0.13.1 model);
- non-ASCII capitals are not lowercased when headings are matched;
- paragraphs can be coarse;
- figures are placed per page;
- tables and equations come out as text;
- vector-only PDFs cannot be read;
- there are no limits, no progress report and no cancel yet.

See the README.

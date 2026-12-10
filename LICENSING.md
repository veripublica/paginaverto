# Licensing, in plain terms

`paginaverto` is licensed under **AGPL-3.0-only** ([`LICENSE`](./LICENSE)). Until
version 0.3.6 it was also offered under a commercial licence; that offer has
ended, and there is no other licence to ask for.

This page answers the questions people ask before adopting it, and it is short
on purpose. **The full answers, including the GPL-compatibility reasoning
clause by clause, are in one shared FAQ for the veripublica tools:**

**→ [Licensing FAQ](https://github.com/veripublica/epubsana/blob/main/LICENSING-FAQ.md)**

There is only one canonical text, so that the projects cannot drift into
saying different things. This page does not repeat its legal reasoning. It
covers what is specific to `paginaverto`: the documents it reads, and the
recognition models it uses. It ends with the commitment behind all of it.

---

## Is the text I extract covered by your license?

**No. Unconditionally.**

The license governs this software, not the data it processes. Reading a PDF
or a page image with `paginaverto` no more licenses that document, or the text
taken from it, than a compiler licenses the program it compiles.

What `paginaverto` produces is your document's own text and images, arranged
by structure: headings, paragraphs, footnotes and figures. It adds nothing
expressive of ours. Whether you may use the document itself is between you and
its rights holder. That question was the same before you ran this tool.

## I digitise documents commercially. Do I need permission?

**No.** You need no permission to run
`paginaverto`: on your own documents or on customers' documents, inside your
company, as often as you like, and for money. How you may *use* it is the same
for hobbyists and companies.

## When does the AGPL ask something of me?

In two cases, both about **distributing or serving this code** rather than
using it:

1. **You distribute a product that contains `paginaverto`**, such as a reading
   app, a scanner's software or a digitisation pipeline. Its source has to be
   available under the AGPL.
2. **You run a modified version as a network service.** Its users have to be
   able to get your modified source.

If you are not doing one of those two things, the AGPL asks nothing of you.

## What about the recognition models?

Character recognition uses trained models. **A model is not code, and it is
not covered by the license above.** Each model keeps its own
license, which this project states where it uses the model.

- The models of the [ocrs](https://github.com/robertknight/ocrs) engine are
  trained on Google Research's HierText dataset. They are licensed under
  **CC BY-SA 4.0**, which allows commercial use. If you redistribute them,
  give the attribution their authors ask for. If you change a model and
  distribute it, the changed model is also CC BY-SA 4.0.
- The recognition model paginaverto prefers, PaddlePaddle's **PP-OCRv5 Latin**
  model, is licensed under **Apache-2.0**, which allows commercial use. Its
  list of characters is built into `paginaverto-ocr` and the command-line tool;
  [`THIRD-PARTY-NOTICES.md`](./THIRD-PARTY-NOTICES.md) says where it comes from
  and carries the licence.
- If this project ever trains a model of its own, this page will name the
  data it was trained on and the license that follows from that.

`paginaverto`'s licence covers its code. It cannot relicense a model that
someone else trained.

## Can a Sigil or calibre plugin use `paginaverto`? Can GPL-3.0 software?

Yes to both. The reasoning is a licence-compatibility argument, and it is
kept in one place: the
**[Licensing FAQ](https://github.com/veripublica/epubsana/blob/main/LICENSING-FAQ.md)**.
It walks through GPLv3 §13 and AGPLv3 §13 and quotes both.

## Contributing

Contributions are welcome under AGPL-3.0-only; see
[`CONTRIBUTING.md`](./CONTRIBUTING.md). You keep the copyright in your work.

---

## The commitment, and the disclaimer

I am not a lawyer, and nothing here is legal advice. Where this page and
[`LICENSE`](./LICENSE) could be read differently, **`LICENSE` governs.**

What is *not* hedged is the commitment itself, which I can make plainly as the
copyright holder: **I will not come after users, plugin authors, or editor
projects.** The AGPL is here because work of mine was once closed and
commercialised by someone else and I got nothing back. It is aimed at that,
and at nothing that a person reading their own documents is doing.

Questions: baris@kayadelen.com

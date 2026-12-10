# Contributing

Contributions are welcome. `paginaverto` is licensed under **AGPL-3.0-only**
([`LICENSE`](./LICENSE)), and so is everything contributed to it: by opening a
pull request you agree that your contribution is licensed under AGPL-3.0-only,
and you confirm that you have the right to license it that way. You keep the
copyright in your work. There is no contributor agreement to sign.

## The most useful contribution

A document that `paginaverto` reads wrong: a lost or misplaced paragraph, a
heading it misses, a footnote in the running text. Please [open an
issue](https://github.com/veripublica/paginaverto/issues) with the smallest
document you are free to share that shows it, the output, and what you
expected.

## Before a pull request

- For anything larger than a small fix, open an issue first, so we can agree on
  the approach before you spend time on it.
- A change to the output is measured: say what it changes, on which documents.
- Don't commit documents you may not share. Tests build the files they need in
  code, from known or public-domain text.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets` and
  `cargo test --workspace` must pass.

Questions: baris@kayadelen.com

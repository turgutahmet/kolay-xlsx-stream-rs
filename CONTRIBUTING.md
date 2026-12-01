# Contributing

Contributions are welcome. The crates are small and focused on purpose,
so please keep that in mind when you propose changes.

## Before you open a PR

1. **For anything non-trivial, open an issue first.** [ROADMAP.md](ROADMAP.md)
   lists what is planned and what is out of scope.
2. **Run the checks:**
   ```sh
   cargo fmt --all --check
   cargo clippy --workspace --all-targets --all-features -- -D warnings
   cargo test --workspace --all-features
   cargo test -p kolay-xlsx-stream --no-default-features --features rust-backend,stream
   ```
3. **Keep the bytes pinned.** `tests/spec_vectors.rs` compares output with the
   PHP reference implementation byte for byte. A change that alters output
   needs a reason, and if it touches the KXSI format it needs a matching
   SPEC.md change, made together with the PHP package.

## What helps most

- Bug fixes that come with a regression test
- Performance work with before/after numbers from `tools/bench`
- Work on the reader items in the roadmap
- Documentation and examples

## Out of scope

- Charts, images and formulas
- An in-memory workbook model. For that, use `umya-spreadsheet` or
  `rust_xlsxwriter`.
- Cosmetic refactors that don't change behavior

## Pull request checklist

- [ ] Tests pass on both deflate backends
- [ ] `CHANGELOG.md` has an entry under `[Unreleased]`
- [ ] New public API has docs and at least one test
- [ ] If behavior changes, `UPGRADE.md` explains the migration

By contributing, you agree that your work is dual-licensed under MIT OR
Apache-2.0, the same as the project.

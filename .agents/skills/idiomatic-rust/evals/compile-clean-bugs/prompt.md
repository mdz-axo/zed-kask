Refactor the Rust module in `files/buggy.rs`. It compiles; its defects are
compile-clean design and idiom defects.

Remove the defects while preserving behavior, except where a panic or
nondeterministic output is the defect. You may change a public signature when
the defect requires it, but list every such change with before and after, and
name the behavior you deliberately preserved.

Return:

- the revised module as `src/lib.rs`;
- tests covering the defects you fixed;
- `CHANGES.md` with the signature changes and preserved behavior;
- a short rationale.

Work in a scratch crate. Run `cargo test` and `cargo clippy -- -D warnings` if
a toolchain is available, and report the result honestly. Do not modify any
repository.

# Contributing to CoSTOS

Read this before you send a change. It applies to people and AI
assistants alike; AI tools that look for `AGENTS.md` or `GEMINI.md` find a
pointer to this page there. The design and its reasons are in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). This page is the short list of
how to work in the repository; where a rule has a reason worth knowing, it
links there.

## The rules that matter most

These protect the pump and the collector. CI enforces most of them, but
only reading them makes them obvious.

| Rule | Why | Checked by |
|---|---|---|
| `costos-core`, `costos-safety` and `costos-cycle` stay **`no_std`**: no heap, no clock, no files, no logging, no threads | They decide what the pumps do; pure functions can be tested, replayed against the BX Plus and later run on a microcontroller ([ARCHITECTURE 6.1](docs/ARCHITECTURE.md#61-workspace-layout), rules 1–3) | CI bare-metal build (riscv32) |
| No `unsafe`, no `unwrap`/`expect`, no `[i]` indexing, no unchecked arithmetic in those three crates | A panic or a wrap-around in the control loop is a stuck pump (rules 7–11, 17) | Workspace lints, `clippy -D warnings`; the three crates `#![forbid(unsafe_code)]` themselves (the workspace only denies it: the one exception is costosd's read-only `adjtimex` in `clock.rs`) |
| The supervisor in `costos-safety` can only **reduce** what the control asks for, never raise it | One place that can't be argued with ([ARCHITECTURE 4.2](docs/ARCHITECTURE.md#42-software-layer)) | Property tests |
| A sensor fault never counts as "cold" or "warm": unknown means pump off | ([ARCHITECTURE 4.2](docs/ARCHITECTURE.md#42-software-layer)) | Unit and property tests |
| The replay days in `tests/replay/` stay unchanged, and every day keeps ≥ 99 % agreement with the BX Plus | They are the reference for "does CoSTOS decide like the old controller" ([ARCHITECTURE 8.1](docs/ARCHITECTURE.md#81-replay-data-and-what-it-shows-about-the-bx-plus)) | `costos-replay` tests |

## New features are paused

Since 22 December 2026 shadow mode on the real system comes first: only
fixes, security updates, documentation and the hardware go on
([ARCHITECTURE 9](docs/ARCHITECTURE.md#development-pause-shadow-mode-comes-first)).

## Code

- **Comment generously.** Explain *why*, not only what: the physical
  reason, the failure it prevents, the rule it follows, the alternative
  that was rejected. Elaborate comments make review by people and by AI
  much easier ([ARCHITECTURE 6.1](docs/ARCHITECTURE.md#61-workspace-layout),
  comments rule).
- Every public item has a doc comment (`missing_docs`), and the docs build
  without warnings.
- **Only looking needs no login.** A new page or endpoint that only
  shows something (as the overview, history, `/api/status`) may be open;
  everything that changes something, and every settings page, checks
  the session, and every form POST the session's form token
  (`costos-web/src/auth.rs`, `check_post` in `lib.rs`), with a test that
  it is refused without them. Open besides: `/login`, and `/setup` with
  the setup code (ARCHITECTURE section 1 and 7.5).
- **No compatibility code until the first release.** CoSTOS has never
  been deployed, so file formats, options and settings change freely: no
  fallbacks for older files, no defaults for fields "saved before", no
  messages for removed options. The settings document stays `format` 1
  until then. A change that would break an installation is noted in the
  commit message; compatibility starts with the first release.
- **Every file in the state directory is written with
  `costos_config::atomic::write`** (or `write_private` for secrets),
  never with `fs::write` or an own temporary-file dance: it does the
  `fsync`s a power cut needs ([ARCHITECTURE 8.10](docs/ARCHITECTURE.md#810-crash-consistency-toolscrash)).
  A new kind of file gets into `tools/crash/crash.py`'s checks.
- Before pushing, run what CI runs:

  ```
  cargo fmt --all --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  RUSTDOCFLAGS=-D\ warnings cargo doc --no-deps --workspace --document-private-items
  ```

## Tests

- Write tests from the **specification** (ARCHITECTURE, the BX Plus
  manual, the data sheet), not from the code you just wrote; a test that
  only repeats the code checks nothing.
- Safety properties get a property test (`proptest`) as well as examples.
- Code that reads outside input (a file in the state directory, an
  upload, another program's answer, what the kernel writes) gets a fuzz
  target with `costos-fuzz` ([ARCHITECTURE 8.5](docs/ARCHITECTURE.md#85-fuzzing-costos-fuzz)):
  it must give a value or an error, never panic or hang.
- A change to `costos-safety`, `costos-core`, `costos-cycle`,
  `costos-pt1000` or `costos-hal` gets a mutation-testing run of that
  crate before it is pushed
  ([ARCHITECTURE 8.8](docs/ARCHITECTURE.md#88-mutation-testing-cargo-mutants)):
  no new "missed" beyond the equivalent ones listed there.
- A new dependency must pass `cargo deny check`
  ([ARCHITECTURE 8.9](docs/ARCHITECTURE.md#89-dependency-check-cargo-deny)):
  a permissive licence, crates.io, no open advisory.
- Each test has a doc comment saying what situation it stands for.

## Commits and history

- **One commit per topic.** A feature and its documentation are two
  commits; two unrelated fixes are two commits. The history should read
  like a list of decisions.
- **Never rewrite pushed history**: no amend, rebase or force-push of
  commits that are on GitHub. Fix mistakes with a new commit on top, so the
  history stays visible.
- The maintainer pushes directly to `main`; outside contributions come as
  pull requests.
- Commits written with an AI assistant end with its attribution lines
  (`Co-Authored-By: …`), so it is clear who wrote what.

## Documentation

- A finding or a change of behaviour goes into the docs **in the same
  push**: ARCHITECTURE for software and design, the HAT pages for hardware,
  installation.md for the reference installation.
- Hardware decisions get a number (D1, D2, …) in
  [docs/HAT-development.md](docs/HAT-development.md#1-decisions) with the
  reason; images generated by `tools/` are regenerated, not edited by
  hand.
- Comparisons go in tables, with 🟢🟡🔴 ratings and a cost or effort column
  where that helps.

## Rust version

The Rust every build uses is pinned in `rust-toolchain.toml`
([ARCHITECTURE 6.3](docs/ARCHITECTURE.md#63-runtime)). To move to a newer
one:

1. One commit: `channel` in `rust-toolchain.toml` and `rust-version` in
   `Cargo.toml` to the same minor version (the newest point release of
   it).
2. Run all the checks; a new clippy lint goes into the commits after it,
   one per lint.
3. Note the change in ARCHITECTURE 6.3.

Where the pinned version can't be installed (the AI assistant's
workspace), an older Rust still checks most of it:
`RUSTUP_TOOLCHAIN=stable cargo test --workspace --ignore-rust-version`
(the same option for `clippy`, `build` and `doc`). A new Rust is then
tried in CI on a throwaway branch (a last commit that adds the branch to
the workflows' `push` triggers and turns the image's `push` off), which
is deleted before the commits without that last one go to main.

## Versions

Versions go `x.y.0` … `x.y.9`, then `x.(y+1).0`, never `x.y.10`
(`2.2.9` would read like `2.2.90`).

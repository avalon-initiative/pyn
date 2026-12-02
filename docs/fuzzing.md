---
title: "Fuzzing"
description: "The libFuzzer targets for the parsers that read untrusted input, how the nightly run works and how a crash becomes a test."
audience: "maintainer"
---

# Fuzzing

`fuzz/` is a cargo-fuzz crate with its own workspace, so `make check` and the root `Cargo.lock` never build it. Each target feeds arbitrary bytes to code that parses input from pushes or repository content and must neither panic, hang nor allocate without bound.

| Target | Reads |
| --- | --- |
| `object_parse` | tree, commit and tag bodies (`pyn-object`), both hash algorithms |
| `pack_frames` | the pyn pack stream (`pyn-pack`) |
| `git_pack` | a git pack stream through `index_pack`: pack entries, delta chains, thin-pack completion (`pyn-git`) |
| `git_formats` | bundle headers, the index file, config (which is also `.gitmodules`) and refspecs (`pyn-git`) |
| `lfs_pointer` | Git LFS pointer files, with an encode round trip (`pyn-gitwork`) |
| `policy` | `pyn.toml` and path filter globs (`pyn-core`) |
| `match_paths` | gitattributes-style wildmatch, ignore rules and the safe path check |
| `diff_merge` | line diff and three-way text merge (`pyn-diff`, `pyn-merge`) |

Every input runs under libFuzzer's `-timeout=10` and `-rss_limit_mb=2048`, so a hang or a runaway allocation is reported as a crash.

## Running

```bash
cargo install cargo-fuzz      # once; needs a nightly toolchain
cd fuzz
cargo +nightly fuzz run git_pack corpus/git_pack seeds/git_pack -- -max_total_time=60
```

`seeds/<target>/` holds the checked-in starting inputs; `corpus/` and `artifacts/` are ignored.

## Nightly run

[`fuzz.yml`](https://github.com/avalon-initiative/pyn/blob/main/.github/workflows/fuzz.yml) runs every target for a fixed time each night (and on demand with a `seconds` input; a pull request touching `fuzz/` gets a 20 second run). The corpus of each target is kept between runs in the Actions cache. A crash fails the job and uploads `fuzz/artifacts/<target>` as the `fuzz-crash-<target>` artifact.

## When a target crashes

1. Download the artifact and reproduce with `cargo +nightly fuzz run <target> <file>`.
2. Fix the parser and add the input as a regression test in the owning crate (the crate in the table above).
3. Optionally add a small version of the input to `fuzz/seeds/<target>/`.

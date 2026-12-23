# AGENTS.md — SigmaOS-printf

## Build & Test

```sh
cargo build
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

## Rules

- No unsafe code (`#![forbid(unsafe_code)]`).
- No hardcoded secrets — env vars or secret manager only.
- GPL-3.0-or-later. SigmaOS identity only; no upstream project references.
- Single `main` branch; tests follow AAA pattern.
- Component manifest: `COMPONENT.toml`. Interconnect: `tools-sigmaos.sh`.
- NO DEMO & NO STUB — real working code only.
- Fidelity target: byte-identical observable behaviour vs the reference
  tool where applicable.

## Component notes

- printf(1)-compatible formatted output

## Component notes

- Faithful port of GNU coreutils `printf`: `src/lib.rs` is the format
  engine (Spec parser, emit_int/emit_float/emit_str/emit_char, escape
  decoder, quotearg %q, exact-decimal long-double floats via
  num-bigint); `src/main.rs` is the CLI (argv0 diagnostics, sole-
  operand --help/--version, `--` skip, format reuse).
- libc is used for locale detection (setlocale/nl_langinfo/localeconv)
  and strerror — matching glibc printf semantics.
- Differential contract: stdout bytes and exit codes must stay
  byte-identical to GNU printf 9.4; extend the fuzz corpus in
  tests/ when adding conversions.

## Repository Skill

- Read `.agents/skills/sigmaos-printf-maintenance/SKILL.md` before changing code, tests, manifests, or documentation.
- Also load `~/.agents/skills/sigmaos-universal-component-maintenance/SKILL.md` (universal rules for all SigmaOS repos).
- Also load `~/.agents/skills/sigmaos-engineering-principles-extended/SKILL.md` (domain-specific rules).
- Also load `.agents/skills/sigmaos-debian-mint-parity/SKILL.md`, `.agents/skills/sigmaos-testing-and-verification/SKILL.md`, and `.agents/skills/sigmaos-docs-wiki-and-security/SKILL.md`.

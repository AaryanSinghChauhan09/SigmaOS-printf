# SigmaOS-printf

printf(1)-compatible formatted output — faithful port of GNU coreutils
`printf`: format-string engine with C conversion specifications, escape
sequences, `%b`/`%q`, exact long-double float formatting, and gnulib
quotearg diagnostics.

- **Category:** text
- **Engine:** printf
- **Tier:** 2
- **Language:** Rust
- **Provides:** `printf`

## Supported surface

- Conversions: `%diouxXfeEgGaAcspb%%` plus length modifiers
  (`hh/h/l/j/z/t/L`) and `*`-free variable widths/precisions.
- Escape sequences in FORMAT and `%b`: `\a \b \c \e \f \n \r \t \v`,
  `\NNN` octal, `\xHH`, `\uHHHH`, `\UHHHHHHHH`.
- `%q` shell-escape quoting; `%b` with `\0ooo` octal escapes.
- Correctly-rounded long-double `%a/%e/%f/%g` via exact decimal
  expansion (num-bigint), matching glibc output.
- Numeric argument parsing: base-0 `0x`/`0b`, character constants,
  ERANGE diagnostics; locale-aware UTF-8 handling.
- `--help`/`--version` (sole-operand rule), `--` skip, format reuse
  until arguments exhausted, excess-argument warning.

## Build & Test

```sh
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Differential-verified against GNU coreutils `printf` 9.4: 2300+
fuzzed format/argument combinations produce byte-identical stdout and
exit codes.

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).

## What's next

- Harden edge cases, extend differential tests against the reference behavior, and wire the component into the ISO image / dependent suites.
- Agent entry points: `AGENTS.md` (rules), `STATUS.md` (current state + fleet connections), `COMPONENT.toml` (contract), `wiki/` (full docs).

## See Also

- [SigmaOS](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet connector & registry
- [SigmaOS-meta](https://github.com/AaryanSinghChauhan09/SigmaOS-meta) — fleet status & agent guide
- [SigmaOS-ISO](https://github.com/AaryanSinghChauhan09/SigmaOS-ISO) — bootable images + installers

# SigmaOS-printf

`SigmaOS-printf` is a byte-faithful Rust port of the `printf(1)` text
component: it prints arguments according to a format string, executing the
same conversions, escapes, quoting, and diagnostics as the reference
implementation it is modeled on.

## What it does

`printf FORMAT [ARGUMENT]...` writes formatted output to standard output.
The format string is reused until all arguments are consumed; leftover
arguments produce a quoting-aware warning.

Supported surface:

- **Conversions** — `%d %i %o %u %x %X %e %E %f %F %g %G %a %A %c %s %b %q %%`
  with all C flags (`-`, `+`, space, `#`, `0`, `'`, `I`), field widths,
  precisions, `*` arguments, and length modifiers (`hh h l j z t L`,
  which normalize to `intmax_t`/`uintmax_t`/`long double` semantics).
- **Escapes in FORMAT** — `\a \b \c \e \f \n \r \t \v \" \\`, octal
  `\NNN`, hex `\xHH`, Unicode `\uHHHH` / `\UHHHHHHHH` with the
  out-of-range `\uXXXX` fallback, and `\c` early termination.
- **`%b`** — argument string with escape interpretation; octal escapes
  use the `\0ooo` form.
- **`%q`** — argument quoted for safe shell reuse (shell-escape style
  with `$'…'` and `"…"` restyle rules).
- **Floats** — correctly-rounded 80-bit `long double` `%a/%e/%f/%g`
  formatting via exact decimal expansion (`num-bigint`), including
  denormals, hex-float input, `nan`/`inf`, and ERANGE reporting.
- **Integers** — base-0 parsing (`0x`, `0b`, leading-0 octal),
  character constants (`'x'`, `"x"`, multibyte-aware), overflow
  clamping with `Numerical result out of range` diagnostics.
- **Locale** — `setlocale`/`nl_langinfo`/`localeconv`/`mbrtowc` via
  libc; `'` grouping honors `thousands_sep`/`grouping` (en_US, en_IN,
  C) and groups only significant digits, matching libc printf.
- **CLI** — `--help`/`--version` honored only as the sole operand,
  `--` skipped, missing-operand diagnostic, `POSIXLY_CORRECT` honored
  for the character-constant warning.

## Fidelity contract

Observable behavior is verified byte-identical against the reference
`printf` across the option matrix, escape corpus, float edge cases
(denormals, boundary exponents, rounding), grouping under multiple
locales, error paths, and randomized differential fuzzing (zero
divergence in ~14k generated cases).

Notable replicated semantics:

- Numeric parse problems are non-fatal warnings (`exit_status = 1`)
  while conversion continues with the clamped value.
- The character-constant trailing-chars warning does not affect the
  exit status.
- Width/precision values that leave no room under `INT_MAX` make the
  directive emit nothing; exit reports `write error`.
- The "ignoring excess arguments" warning does not affect exit status.

## Build & test

```sh
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## See Also

- [SigmaOS](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet
  connector and registry

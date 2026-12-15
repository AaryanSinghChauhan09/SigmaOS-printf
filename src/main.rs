// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI for the SigmaOS `printf` port — faithful to GNU coreutils
//! printf: direct argv parsing (no getopt), `--help`/`--version` only
//! as sole operand, `--` skip, format reuse until args exhausted.

use sigmaos_printf::{init_locale, run};
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

const VERSION: &str = "printf (SigmaOS) 9.4\n\
Copyright (C) 2025 SigmaOS contributors.\n\
License GPLv3+: GNU GPL version 3 or later <https://www.gnu.org/licenses/gpl.html>.\n\
This is free software: you are free to change and redistribute it.\n\
There is NO WARRANTY, to the extent permitted by law.\n\
\n\
Written by David MacKenzie.\n";

fn usage_full(prog: &[u8]) -> Vec<u8> {
    // emit_ancillary_info: the "Report any translation bugs" line is
    // only emitted for the C/POSIX locale.
    let c_locale = unsafe {
        let p = libc::setlocale(libc::LC_MESSAGES, std::ptr::null());
        if p.is_null() {
            true
        } else {
            let s = std::ffi::CStr::from_ptr(p).to_bytes();
            s == b"C" || s == b"POSIX"
        }
    };
    let mut v = Vec::new();
    v.extend_from_slice(b"Usage: ");
    v.extend_from_slice(prog);
    v.extend_from_slice(b" FORMAT [ARGUMENT]...\n  or:  ");
    v.extend_from_slice(prog);
    v.extend_from_slice(
        b" OPTION\n\
Print ARGUMENT(s) according to FORMAT, or execute according to OPTION:\n\
\n\
      --help        display this help and exit\n\
      --version     output version information and exit\n\
\n\
FORMAT controls the output as in C printf.  Interpreted sequences are:\n\
\n\
  \\\"      double quote\n\
  \\\\      backslash\n\
  \\a      alert (BEL)\n\
  \\b      backspace\n\
  \\c      produce no further output\n\
  \\e      escape\n\
  \\f      form feed\n\
  \\n      new line\n\
  \\r      carriage return\n\
  \\t      horizontal tab\n\
  \\v      vertical tab\n\
  \\NNN    byte with octal value NNN (1 to 3 digits)\n\
  \\xHH    byte with hexadecimal value HH (1 to 2 digits)\n\
  \\uHHHH  Unicode (ISO/IEC 10646) character with hex value HHHH (4 digits)\n\
  \\UHHHHHHHH  Unicode character with hex value HHHHHHHH (8 digits)\n\
  %%      a single %\n\
  %b      ARGUMENT as a string with '\\' escapes interpreted,\n\
          except that octal escapes are of the form \\0 or \\0NNN\n\
  %q      ARGUMENT is printed in a format that can be reused as shell input,\n\
          escaping non-printable characters with the proposed POSIX $'' syntax.\n\
\n\
and all C format specifications ending with one of diouxXfeEgGcs, with\n\
ARGUMENTs converted to proper type first.  Variable widths are handled.\n\
\n\
NOTE: your shell may have its own version of printf, which usually supersedes\n\
the version described here.  Please refer to your shell's documentation\n\
for details about the options it supports.\n\
\n\
GNU coreutils online help: <https://www.gnu.org/software/coreutils/>\n",
    );
    if c_locale {
        v.extend_from_slice(
            b"Report any translation bugs to <https://translationproject.org/team/>\n",
        );
    }
    v.extend_from_slice(
        b"Full documentation <https://www.gnu.org/software/coreutils/printf>\n\
or available locally via: info '(coreutils) printf invocation'\n",
    );
    v
}

fn try_help(prog: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"Try '");
    v.extend_from_slice(prog);
    v.extend_from_slice(b" --help' for more information.\n");
    v
}

fn main() -> ExitCode {
    init_locale();
    let raw: Vec<OsString> = std::env::args_os().collect();
    let prog: Vec<u8> = raw
        .first()
        .map(|s| s.as_os_str().as_bytes().to_vec())
        .unwrap_or_else(|| b"printf".to_vec());
    let args: Vec<Vec<u8>> = raw
        .iter()
        .skip(1)
        .map(|s| s.as_os_str().as_bytes().to_vec())
        .collect();

    // --help / --version only when they are the sole operand.
    if args.len() == 1 {
        if args[0] == b"--help" {
            let mut out = io::stdout().lock();
            let _ = out.write_all(&usage_full(&prog));
            return ExitCode::SUCCESS;
        }
        if args[0] == b"--version" {
            let mut out = io::stdout().lock();
            let _ = out.write_all(VERSION.as_bytes());
            return ExitCode::SUCCESS;
        }
    }

    // '--' as first operand is skipped.
    let mut rest: &[Vec<u8>] = &args;
    if !rest.is_empty() && rest[0] == b"--" {
        rest = &rest[1..];
    }

    if rest.is_empty() {
        let mut err = Vec::new();
        err.extend_from_slice(&prog);
        err.extend_from_slice(b": missing operand\n");
        err.extend_from_slice(&try_help(&prog));
        let mut e = io::stderr().lock();
        let _ = e.write_all(&err);
        return ExitCode::from(1);
    }

    let fmt = &rest[0];
    let operands = &rest[1..];
    let (out, err, code) = run(&prog, fmt, operands);
    let mut so = io::stdout().lock();
    let _ = so.write_all(&out);
    let _ = so.flush();
    if !err.is_empty() {
        let mut se = io::stderr().lock();
        let _ = se.write_all(&err);
    }
    ExitCode::from(code as u8)
}

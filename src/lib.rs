// SPDX-License-Identifier: GPL-3.0-or-later
//! Faithful port of GNU coreutils `printf` (src/printf.c) including the
//! gnulib pieces it relies on: quotearg shell-escape/locale styles for
//! `%q` and diagnostics, strtoimax/strtoumax/strtold parsing semantics
//! (base-0 `0x`/`0b`, character constants, ERANGE reporting),
//! print_unicode_char's locale fallback, and glibc's correctly-rounded
//! long-double `%a/%e/%f/%g` formatting via exact decimal expansion.

use num_bigint::BigUint;
use num_integer::Integer;
use num_traits::ToPrimitive;
use std::sync::OnceLock;

// ------------------------------------------------------------------
// Locale detection (setlocale / nl_langinfo / localeconv / mbrtowc)
// ------------------------------------------------------------------

/// Call once at startup, like `setlocale (LC_ALL, "")` in main().
pub fn init_locale() {
    // SAFETY: setlocale with "" reads the environment; always safe.
    unsafe {
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
    }
}

/// Whether the locale codeset is UTF-8 (MB_CUR_MAX > 1 equivalent for
/// the UTF-8 locales gnulib cares about).
fn utf8_locale() -> bool {
    static UTF8: OnceLock<bool> = OnceLock::new();
    *UTF8.get_or_init(|| {
        // SAFETY: one-time locale probe at first use.
        unsafe {
            let cs = libc::nl_langinfo(libc::CODESET);
            if cs.is_null() {
                return false;
            }
            let v = std::ffi::CStr::from_ptr(cs).to_string_lossy();
            let u = v.to_ascii_uppercase();
            u.contains("UTF-8") || u.contains("UTF8")
        }
    })
}

fn unibyte_locale() -> bool {
    !utf8_locale()
}

// ------------------------------------------------------------------
// quotearg: faithful port of quotearg_buffer_restyled for the styles
// printf needs (shell_escape non-always for %q, locale for quote()).
// ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum QStyle {
    /// Resolved shell_always_quoting_style.
    ShellAlways,
    /// c_quoting_style (single-quote restyle).
    CQuote,
    /// locale_quoting_style.
    Locale,
}

struct QState {
    out: Vec<u8>,
    elide: bool,
    style: QStyle,
    escaping: bool,
    pending_shell_escape_end: bool,
    encountered_single_quote: bool,
    all_compat: bool,
    unibyte: bool,
    qtt_colon: bool,
}

impl QState {
    #[inline]
    fn store(&mut self, c: u8) {
        self.out.push(c);
    }

    /// START_ESC — Err means C `goto force_outer_quoting_style`.
    fn start_esc(&mut self) -> Result<(), ()> {
        if self.elide {
            return Err(());
        }
        self.escaping = true;
        if self.style == QStyle::ShellAlways && !self.pending_shell_escape_end {
            self.store(b'\'');
            self.store(b'$');
            self.store(b'\'');
            self.pending_shell_escape_end = true;
        }
        self.store(b'\\');
        Ok(())
    }

    /// END_ESC — runs before every store_c.
    fn end_esc(&mut self) {
        if self.pending_shell_escape_end && !self.escaping {
            self.store(b'\'');
            self.store(b'\'');
            self.pending_shell_escape_end = false;
        }
    }
}

/// UTF-8 quote marks for locale_quoting_style (gettext_quote fallback).
fn locale_quotes() -> (&'static [u8], &'static [u8]) {
    if utf8_locale() {
        ("\u{2018}".as_bytes(), "\u{2019}".as_bytes())
    } else {
        (b"'", b"'")
    }
}

/// scan one char / multibyte sequence: (length, printable)
fn scan_mb(arg: &[u8], i: usize, unibyte: bool) -> (usize, bool) {
    if unibyte {
        let c = arg[i];
        return (1, (0x20..=0x7e).contains(&c));
    }
    let rest = &arg[i..];
    match std::str::from_utf8(rest) {
        Ok(s) => {
            let ch = s.chars().next().unwrap();
            (ch.len_utf8(), is_c32print(ch))
        }
        Err(e) => {
            let v = e.valid_up_to();
            if v > 0 {
                let ch = std::str::from_utf8(&rest[..v])
                    .unwrap()
                    .chars()
                    .next()
                    .unwrap();
                (ch.len_utf8(), is_c32print(ch))
            } else {
                (1, false)
            }
        }
    }
}

/// Approximation of gnulib c32isprint.
fn is_c32print(ch: char) -> bool {
    !ch.is_control()
}

/// Result of one quotearg_buffer_restyled pass.
#[derive(Default)]
struct QResult {
    out: Vec<u8>,
    pending_end: bool,
    all_compat: bool,
    encountered_sq: bool,
}

/// One pass of quotearg_buffer_restyled.
/// `pending0` seeds pending_shell_escape_end (nonzero only on the
/// C-faithful re-run after the single-quote scan pass).
/// Err(()) == C `goto force_outer_quoting_style`.
fn quotearg_pass(
    arg: &[u8],
    elide: bool,
    style: QStyle,
    qtt_colon: bool,
    pending0: bool,
) -> Result<QResult, ()> {
    let n = arg.len();
    let (left_quote, right_quote) = if style == QStyle::Locale {
        locale_quotes()
    } else {
        (&b"'"[..], &b"'"[..])
    };
    let quote_string: &[u8] = match style {
        QStyle::CQuote => b"\"",
        QStyle::Locale => right_quote,
        _ => b"'",
    };
    let is_shell = style == QStyle::ShellAlways;

    let mut q = QState {
        out: Vec::new(),
        elide,
        style,
        escaping: false,
        pending_shell_escape_end: pending0,
        encountered_single_quote: false,
        all_compat: true,
        unibyte: unibyte_locale(),
        qtt_colon,
    };

    match style {
        QStyle::CQuote => {
            if !elide {
                q.store(b'"');
            }
        }
        QStyle::Locale => {
            if !elide {
                for &b in left_quote {
                    q.store(b);
                }
            }
        }
        QStyle::ShellAlways => {
            if !elide {
                q.store(b'\'');
            }
        }
    }

    let mut i = 0usize;
    while i < n {
        q.escaping = false;
        let mut is_right_quote = false;
        if style != QStyle::ShellAlways
            && !quote_string.is_empty()
            && arg[i..].starts_with(quote_string)
        {
            if elide {
                return Err(());
            }
            is_right_quote = true;
        }

        let c = arg[i];
        let mut compat = false;
        let mut esc: Option<u8> = None;
        let mut mb: Option<(usize, bool)> = None;
        let mut pre: Option<&'static [u8]> = None;

        match c {
            0 => {
                q.start_esc()?;
                if style != QStyle::ShellAlways && i + 1 < n && arg[i + 1].is_ascii_digit() {
                    q.store(b'0');
                    q.store(b'0');
                }
                q.end_esc();
                q.store(b'0');
                if !compat {
                    q.all_compat = false;
                }
                i += 1;
                continue;
            }
            b'?' => {
                if is_shell && elide {
                    return Err(());
                }
            }
            0x07 => esc = Some(b'a'),
            0x08 => esc = Some(b'b'),
            0x0c => esc = Some(b'f'),
            b'\n' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'n');
            }
            b'\r' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'r');
            }
            b'\t' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b't');
            }
            0x0b => esc = Some(b'v'),
            b'\\' => {
                if is_shell {
                    if elide {
                        return Err(());
                    }
                } else {
                    esc = Some(b'\\');
                }
            }
            b'{' | b'}' => {
                if n == 1 {
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b'#' | b'~' => {
                if i == 0 {
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b' ' => {
                compat = true;
                if is_shell && elide {
                    return Err(());
                }
            }
            b'!' | b'"' | b'$' | b'&' | b'(' | b')' | b'*' | b';' | b'<' | b'=' | b'>' | b'['
            | b'^' | b'`' | b'|' => {
                if is_shell && elide {
                    return Err(());
                }
            }
            b'\'' => {
                q.encountered_single_quote = true;
                compat = true;
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    pre = Some(b"'\\'");
                    q.pending_shell_escape_end = false;
                }
            }
            b'%'
            | b'+'
            | b','
            | b'-'
            | b'.'
            | b'/'
            | b'0'..=b'9'
            | b'A'..=b'Z'
            | b']'
            | b'_'
            | b'a'..=b'z'
            | b':' => {
                compat = true;
            }
            _ => {
                mb = Some(scan_mb(arg, i, q.unibyte));
            }
        }

        if let Some((m, printable)) = mb {
            compat = printable;
            if 1 < m || !printable {
                let ilim = i + m;
                let mut j = i;
                let mut cc = arg[j];
                loop {
                    if !printable {
                        q.start_esc()?;
                        q.store(b'0' + (cc >> 6));
                        q.store(b'0' + ((cc >> 3) & 7));
                        cc = b'0' + (cc & 7);
                    } else if is_right_quote {
                        q.store(b'\\');
                        is_right_quote = false;
                    }
                    if ilim <= j + 1 {
                        break;
                    }
                    q.end_esc();
                    q.store(cc);
                    j += 1;
                    cc = arg[j];
                }
                q.end_esc();
                q.store(cc);
                if !compat {
                    q.all_compat = false;
                }
                i = j + 1;
                continue;
            }
        }

        if !is_right_quote && (!is_shell || elide) && q.qtt_colon && c == b':' {
            q.start_esc()?;
            q.end_esc();
            q.store(b':');
            if !compat {
                q.all_compat = false;
            }
            i += 1;
            continue;
        }

        if let Some(p) = pre {
            for &b in p {
                q.store(b);
            }
        }
        if esc.is_some() {
            q.start_esc()?;
        }
        q.end_esc();
        q.store(esc.unwrap_or(c));
        if !compat {
            q.all_compat = false;
        }
        i += 1;
    }

    if q.out.is_empty() && is_shell && elide {
        return Err(());
    }

    if !elide {
        for &b in quote_string {
            q.store(b);
        }
    }
    Ok(QResult {
        out: q.out,
        pending_end: q.pending_shell_escape_end,
        all_compat: q.all_compat,
        encountered_sq: q.encountered_single_quote,
    })
}

/// Non-elide shell_always pass with the C-faithful single-quote
/// handling (scan pass → optional c_quoting_style restyle).
fn quotearg_shell_full(arg: &[u8], qtt_colon: bool) -> Vec<u8> {
    let r = quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, false).unwrap_or_default();
    if !r.encountered_sq {
        return r.out;
    }
    if r.all_compat {
        return quotearg_pass(arg, false, QStyle::CQuote, qtt_colon, false)
            .map(|x| x.out)
            .unwrap_or_default();
    }
    quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, r.pending_end)
        .map(|x| x.out)
        .unwrap_or_default()
}

/// quotearg shell_escape_quoting_style: quote only when needed, no
/// colon escaping. Used by `%q`.
pub fn quote_shell(arg: &[u8]) -> Vec<u8> {
    match quotearg_pass(arg, true, QStyle::ShellAlways, false, false) {
        Ok(v) => v.out,
        Err(()) => quotearg_shell_full(arg, false),
    }
}

/// quote(): locale_quoting_style — always quoted, C-style escapes.
pub fn quote_locale(arg: &[u8]) -> Vec<u8> {
    quotearg_pass(arg, false, QStyle::Locale, false, false)
        .map(|x| x.out)
        .unwrap_or_default()
}

// ------------------------------------------------------------------
// Locale grouping for the ' flag (localeconv)
// ------------------------------------------------------------------

/// (thousands_sep bytes, group sizes). Sizes repeat the last element,
/// matching glibc's printf grouping for locales like en_IN ("\3\2").
fn locale_grouping() -> (Vec<u8>, Vec<i64>) {
    // SAFETY: localeconv returns a pointer to a static struct; read-only.
    unsafe {
        let lc = libc::localeconv();
        if lc.is_null() {
            return (Vec::new(), Vec::new());
        }
        let sep = if (*lc).thousands_sep.is_null() {
            Vec::new()
        } else {
            std::ffi::CStr::from_ptr((*lc).thousands_sep)
                .to_bytes()
                .to_vec()
        };
        let mut sizes = Vec::new();
        if !(*lc).grouping.is_null() {
            let mut p = (*lc).grouping;
            while *p != 0 && *p != -1 {
                let v = *p as i8;
                if v <= 0 {
                    break;
                }
                sizes.push(v as i64);
                p = p.add(1);
            }
        }
        (sep, sizes)
    }
}

/// Insert locale thousands separators into the digit run of `body`.
/// `body` includes any sign/prefix; only ASCII digits are grouped and
/// grouping stops at the first non-digit ('.', 'e', 'x', ...).
fn apply_grouping(body: &mut Vec<u8>) {
    let (sep, sizes) = locale_grouping();
    if sep.is_empty() || sizes.is_empty() {
        return;
    }
    let mut i = 0;
    // skip sign / space flag
    if i < body.len() && matches!(body[i], b'-' | b'+' | b' ') {
        i += 1;
    }
    // skip 0x/0X prefix (not reachable via ' mask, but harmless)
    if i + 1 < body.len() && body[i] == b'0' && matches!(body[i + 1], b'x' | b'X') {
        i += 2;
    }
    let start = i;
    while i < body.len() && body[i].is_ascii_digit() {
        i += 1;
    }
    let end = i;
    // glibc groups only the significant digits: leading zeros produced
    // by precision padding are never separated.
    let mut gs = start;
    while gs < end && body[gs] == b'0' {
        gs += 1;
    }
    let nd = end - gs;
    if nd <= 1 {
        return;
    }
    // group sizes apply from the right; last size repeats.
    let mut seps: Vec<usize> = Vec::new(); // positions (from left of run) needing sep before
    let mut remaining = nd as i64;
    let mut gi = 0usize;
    while remaining > sizes[gi.min(sizes.len() - 1)] {
        remaining -= sizes[gi.min(sizes.len() - 1)];
        seps.push(gs + remaining as usize);
        gi += 1;
    }
    if seps.is_empty() {
        return;
    }
    seps.sort_unstable();
    let mut out = Vec::with_capacity(body.len() + seps.len() * sep.len());
    out.extend_from_slice(&body[..gs]);
    let mut idx = gs;
    // seps are ascending positions within body
    for &sp in &seps {
        out.extend_from_slice(&body[idx..sp]);
        out.extend_from_slice(&sep);
        idx = sp;
    }
    out.extend_from_slice(&body[idx..]);
    *body = out;
}

// ------------------------------------------------------------------
// 80-bit long double (x87 extended precision)
// ------------------------------------------------------------------

/// IEEE-754 80-bit extended value as produced by strtold: sign,
/// 64-bit significand (explicit integer bit), biased exponent.
#[derive(Clone, Copy)]
pub struct Ld {
    neg: bool,
    sig: u64,
    exp: u16,
}

impl Ld {
    fn zero(neg: bool) -> Self {
        Ld {
            neg,
            sig: 0,
            exp: 0,
        }
    }
    fn inf(neg: bool) -> Self {
        Ld {
            neg,
            sig: 0x8000_0000_0000_0000,
            exp: 0x7fff,
        }
    }
    fn nan(neg: bool) -> Self {
        Ld {
            neg,
            sig: 0xc000_0000_0000_0000,
            exp: 0x7fff,
        }
    }
    fn from_u64(v: u64, neg: bool) -> Self {
        if v == 0 {
            return Ld::zero(neg);
        }
        let msb = 63 - v.leading_zeros() as i64; // position of top bit
                                                 // value = v = sig * 2^(E-63), sig has bit63 set
        let shift = 63 - msb;
        let sig = v << shift;
        let exp = (16383 + msb) as u16;
        Ld { neg, sig, exp }
    }
    fn is_nan(&self) -> bool {
        self.exp == 0x7fff && self.sig != 0x8000_0000_0000_0000
    }
    fn is_inf(&self) -> bool {
        self.exp == 0x7fff && self.sig == 0x8000_0000_0000_0000
    }
    fn is_zero(&self) -> bool {
        self.exp == 0 && self.sig == 0
    }
}

/// Exact decimal representation: value = d[0].d[1..] * 10^e
/// (d has no leading zero; for value 0, d = "0", e = 0).
struct Dec {
    d: Vec<u8>,
    e: i64,
}

fn pow_u64(base: u64, mut e: u64) -> BigUint {
    let mut r = BigUint::from(1u64);
    let mut b = BigUint::from(base);
    while e > 0 {
        if e & 1 == 1 {
            r *= &b;
        }
        e >>= 1;
        if e > 0 {
            b = &b * &b;
        }
    }
    r
}

/// value = sig * 2^e2 (sig < 2^64) -> exact decimal expansion.
/// For 80-bit values e2 = exp_field-16383-63 (normal) or -16445
/// (denormal, sig = 63-bit fraction).
fn ld_decimal(sig: u64, e2: i64) -> Dec {
    if e2 >= 0 {
        let n = BigUint::from(sig) << (e2 as usize);
        let s = n.to_string();
        let l = s.len() as i64;
        Dec {
            d: s.into_bytes(),
            e: l - 1,
        }
    } else {
        let k = (-e2) as u64;
        // sig * 2^-k = sig * 5^k * 10^-k
        let num = BigUint::from(sig) * pow_u64(5, k);
        let s = num.to_string();
        let l = s.len() as i64;
        Dec {
            d: s.into_bytes(),
            e: l - 1 - k as i64,
        }
    }
}

/// Round the digit string to `n` significant digits (round-half-even
/// on the exact finite expansion). Returns (digits, e10); digits may
/// have length n or n+1 (all-9s carry → "1000...").
fn round_sig(d: &[u8], e: i64, n: usize) -> (Vec<u8>, i64) {
    let n = n.max(1);
    if d.len() <= n {
        return (d.to_vec(), e);
    }
    let mut out: Vec<u8> = d[..n].to_vec();
    let rd = d[n];
    let sticky = d[n + 1..].iter().any(|&c| c != b'0');
    let up = rd > b'5' || (rd == b'5' && (sticky || (out[n - 1] - b'0') % 2 == 1));
    if up {
        let mut i = n;
        loop {
            if i == 0 {
                out.insert(0, b'1');
                return (out, e + 1);
            }
            i -= 1;
            if out[i] == b'9' {
                out[i] = b'0';
            } else {
                out[i] += 1;
                break;
            }
        }
    }
    (out, e)
}

// ------------------------------------------------------------------
// strtold port
// ------------------------------------------------------------------

fn is_space_c(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn skip_ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && is_space_c(s[i]) {
        i += 1;
    }
    i
}

fn ci_match(s: &[u8], i: usize, word: &[u8]) -> bool {
    i + word.len() <= s.len() && s[i..i + word.len()].eq_ignore_ascii_case(word)
}

/// Strict UTF-8 decode (like glibc mbrtowc under a UTF-8 locale):
/// returns (codepoint, byte length) or None for invalid sequences.
fn decode_utf8(s: &[u8]) -> Option<(u32, usize)> {
    let b0 = *s.first()?;
    if b0 < 0x80 {
        return Some((b0 as u32, 1));
    }
    let need = match b0 {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    if s.len() < need {
        return None;
    }
    let mut cp: u32 = (b0 as u32) & (0x7f >> need);
    for &b in &s[1..need] {
        if b & 0xc0 != 0x80 {
            return None;
        }
        cp = (cp << 6) | (b as u32 & 0x3f);
    }
    // reject overlongs, surrogates, > U+10FFFF
    let min = match need {
        2 => 0x80,
        3 => 0x800,
        _ => 0x10000,
    };
    if cp < min || (0xd800..=0xdfff).contains(&cp) || cp > 0x10ffff {
        return None;
    }
    Some((cp, need))
}

fn utf8_encode(cp: u32, out: &mut Vec<u8>) {
    if cp < 0x80 {
        out.push(cp as u8);
    } else if cp < 0x800 {
        out.push(0xc0 | (cp >> 6) as u8);
        out.push(0x80 | (cp & 0x3f) as u8);
    } else if cp < 0x10000 {
        out.push(0xe0 | (cp >> 12) as u8);
        out.push(0x80 | ((cp >> 6) & 0x3f) as u8);
        out.push(0x80 | (cp & 0x3f) as u8);
    } else {
        out.push(0xf0 | (cp >> 18) as u8);
        out.push(0x80 | ((cp >> 12) & 0x3f) as u8);
        out.push(0x80 | ((cp >> 6) & 0x3f) as u8);
        out.push(0x80 | (cp & 0x3f) as u8);
    }
}

/// print_unicode_char: emit `code` in the locale charset; on failure
/// emit the \u%04X / \U%08X fallback (uppercase hex).
fn print_unicode_char(out: &mut Vec<u8>, code: u32) {
    if code <= 0x10ffff && !(0xd800..=0xdfff).contains(&code) {
        if utf8_locale() {
            utf8_encode(code, out);
            return;
        }
        if code < 0x80 {
            out.push(code as u8);
            return;
        }
    }
    // fallback notation (also for unrepresentable / out-of-range)
    if code < 0x10000 {
        out.extend_from_slice(format!("\\u{:04X}", code).as_bytes());
    } else {
        out.extend_from_slice(format!("\\U{:08X}", code).as_bytes());
    }
}

/// Round `num/den * 2^b` (num,den BigUint, b i64) to an 80-bit value.
/// Returns (sig, exp_field) or inf flag via exp_field==0x7fff with
/// canonical sig; sets `erange` for overflow/underflow-inexact.
fn rational_to_ld(num: BigUint, den: BigUint, b: i64, neg: bool) -> (Ld, bool) {
    if num == BigUint::from(0u8) {
        return (Ld::zero(neg), false);
    }
    let bn = num.bits() as i64;
    let bd = den.bits() as i64;
    // floor(log2(num/den)) = bn-bd or bn-bd-1
    let diff = bn - bd;
    // compare num vs den * 2^diff
    let ge = if diff >= 0 {
        let d = &den << (diff as usize);
        num >= d
    } else {
        let n = &num << ((-diff) as usize);
        n >= den
    };
    let e_nd = if ge { diff } else { diff - 1 };
    let e2 = e_nd + b; // floor(log2(value))

    // Try normal range first.
    if e2 >= -16382 {
        // scaled = value * 2^(63-e2) -> round to integer in [2^63, 2^64]
        let t = b + 63 - e2;
        let (n2, d2) = if t >= 0 {
            (&num << (t as usize), den.clone())
        } else {
            (num.clone(), &den << ((-t) as usize))
        };
        let (q, r) = n2.div_rem(&d2);
        let twice = &r + &r;
        // q < 2^65 always here; rounding may push it to exactly 2^64.
        let mut qv = q.to_u128().unwrap_or(u128::MAX);
        let round_up = twice > d2 || (twice == d2 && qv & 1 == 1);
        if round_up {
            qv += 1;
        }
        let mut e2f = e2;
        let sigv = if qv >= (1u128 << 64) {
            // significand carried to 2^64 -> 2^63 with e2+1
            e2f += 1;
            0x8000_0000_0000_0000u64
        } else {
            qv as u64
        };
        if e2f > 16383 {
            return (Ld::inf(neg), true);
        }
        // e2f == floor(log2(value)) == unbiased exponent (sig in
        // [2^63, 2^64) contributes no extra power).
        let exp_field = (e2f + 16383) as u16;
        return (
            Ld {
                neg,
                sig: sigv,
                exp: exp_field,
            },
            false,
        );
    }

    // Denormal / underflow: target = round(value * 2^16445)
    let t2 = b + 16445;
    let (n2, d2) = if t2 >= 0 {
        (&num << (t2 as usize), den.clone())
    } else {
        (num.clone(), &den << ((-t2) as usize))
    };
    let (q, r) = n2.div_rem(&d2);
    let twice = &r + &r;
    let mut qv = q.to_u128().unwrap_or(u128::MAX);
    let inexact = r != BigUint::from(0u8);
    let round_up = twice > d2 || (twice == d2 && qv & 1 == 1);
    if round_up {
        qv += 1;
    }
    if qv >= (1u128 << 63) {
        // rounded up to the smallest normal (cannot exceed it)
        return (
            Ld {
                neg,
                sig: 0x8000_0000_0000_0000,
                exp: 1,
            },
            inexact,
        );
    }
    if qv == 0 {
        return (Ld::zero(neg), inexact);
    }
    (
        Ld {
            neg,
            sig: qv as u64,
            exp: 0,
        },
        inexact,
    )
}

/// strtold(s) -> (value, end_index, erange).
fn strtold(s: &[u8]) -> (Ld, usize, bool) {
    let n = s.len();
    let mut i = skip_ws(s, 0);
    let mut neg = false;
    if i < n && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let start_digits = i;

    // inf / infinity
    if ci_match(s, i, b"inf") {
        i += 3;
        if ci_match(s, i, b"inity") {
            i += 5;
        }
        return (Ld::inf(neg), i, false);
    }
    // nan / nan(chars)
    if ci_match(s, i, b"nan") {
        i += 3;
        if i < n && s[i] == b'(' {
            let mut j = i + 1;
            while j < n && (s[j].is_ascii_alphanumeric() || s[j] == b'_') {
                j += 1;
            }
            if j < n && s[j] == b')' {
                i = j + 1;
            }
        }
        return (Ld::nan(neg), i, false);
    }

    // hexadecimal float
    if i + 1 < n && s[i] == b'0' && (s[i + 1] == b'x' || s[i + 1] == b'X') {
        let mut j = i + 2;
        let mut mant: Vec<u8> = Vec::new(); // hex digits int+frac
        let mut frac_digits = 0i64;
        let mut seen_pt = false;
        let mut any = false;
        while j < n {
            let c = s[j];
            if c.is_ascii_hexdigit() {
                mant.push(c);
                if seen_pt {
                    frac_digits += 1;
                }
                any = true;
                j += 1;
            } else if c == b'.' && !seen_pt {
                seen_pt = true;
                j += 1;
            } else {
                break;
            }
        }
        if any {
            // binary exponent
            let mut bexp: i64 = 0;
            let mut end = j;
            if j < n && (s[j] == b'p' || s[j] == b'P') {
                let mut k = j + 1;
                let mut eneg = false;
                if k < n && (s[k] == b'+' || s[k] == b'-') {
                    eneg = s[k] == b'-';
                    k += 1;
                }
                let dstart = k;
                let mut ev: i64 = 0;
                let mut sat = false;
                while k < n && s[k].is_ascii_digit() {
                    if ev < 1_000_000_000_000 {
                        ev = ev * 10 + (s[k] - b'0') as i64;
                    } else {
                        sat = true;
                    }
                    k += 1;
                }
                if k > dstart {
                    if eneg {
                        ev = -ev;
                    }
                    if sat {
                        ev = if eneg { i64::MIN / 2 } else { i64::MAX / 2 };
                    }
                    bexp = ev;
                    end = k;
                }
                // else: 'p' with no digits -> backtrack, end stays j
            }
            // value = mant_int * 16^-frac_digits * 2^bexp
            //       = mant_int * 2^(bexp - 4*frac_digits)
            let hexs = String::from_utf8_lossy(&mant).to_string();
            let h = if hexs.is_empty() {
                BigUint::from(0u8)
            } else {
                BigUint::parse_bytes(hexs.as_bytes(), 16).unwrap_or_default()
            };
            let e2h = bexp - 4 * frac_digits;
            if h == BigUint::from(0u8) {
                return (Ld::zero(neg), end, false);
            }
            let (v, er) = rational_to_ld(h, BigUint::from(1u8), e2h, neg);
            return (v, end, er);
        }
        // fall through: "0x..." with no mantissa -> decimal "0"
    }

    // decimal float
    {
        let mut j = i;
        let mut digits: Vec<u8> = Vec::new();
        let mut frac_digits = 0i64;
        let mut seen_pt = false;
        let mut any = false;
        while j < n {
            let c = s[j];
            if c.is_ascii_digit() {
                digits.push(c);
                if seen_pt {
                    frac_digits += 1;
                }
                any = true;
                j += 1;
            } else if c == b'.' && !seen_pt {
                seen_pt = true;
                j += 1;
            } else {
                break;
            }
        }
        if any {
            let mut end = j;
            let mut exp10: i64 = 0;
            if j < n && (s[j] == b'e' || s[j] == b'E') {
                let mut k = j + 1;
                let mut eneg = false;
                if k < n && (s[k] == b'+' || s[k] == b'-') {
                    eneg = s[k] == b'-';
                    k += 1;
                }
                let dstart = k;
                let mut ev: i64 = 0;
                let mut sat = false;
                while k < n && s[k].is_ascii_digit() {
                    if ev < 1_000_000_000_000 {
                        ev = ev * 10 + (s[k] - b'0') as i64;
                    } else {
                        sat = true;
                    }
                    k += 1;
                }
                if k > dstart {
                    if eneg {
                        ev = -ev;
                    }
                    if sat {
                        ev = if eneg { i64::MIN / 2 } else { i64::MAX / 2 };
                    }
                    exp10 = ev;
                    end = k;
                }
            }
            // strip leading zeros from digits
            let first_nz = digits.iter().position(|&c| c != b'0');
            let ds = match first_nz {
                Some(p) => &digits[p..],
                None => &[][..],
            };
            if ds.is_empty() {
                return (Ld::zero(neg), end, false);
            }
            let ds_str = String::from_utf8_lossy(ds).to_string();
            let a = BigUint::parse_bytes(ds_str.as_bytes(), 10).unwrap_or_default();
            // value = a * 10^(exp10 - frac_digits_adjusted)
            // frac_digits counted ALL frac digits incl leading zeros of
            // the concatenated string — but we stripped leading zeros of
            // the WHOLE digit string, which may include int-part zeros.
            // Recompute: value = int(digits_all) * 10^(exp10 - frac_len)
            // where digits_all = int+frac concatenated. Stripping leading
            // zeros doesn't change int value; frac_len unchanged.
            let b10 = exp10 - frac_digits;
            if a == BigUint::from(0u8) {
                return (Ld::zero(neg), end, false);
            }
            // value = a * 10^b10
            let (num, den, b) = if b10 >= 0 {
                // a * 5^b10 * 2^b10
                (a * pow_u64(5, b10 as u64), BigUint::from(1u8), b10)
            } else {
                (a, pow_u64(5, (-b10) as u64), b10)
            };
            let (v, er) = rational_to_ld(num, den, b, neg);
            return (v, end, er);
        }
    }

    // no conversion: endptr = original string start (index 0);
    // the sign is not applied when there is no subject sequence.
    let _ = start_digits;
    (Ld::zero(false), 0, false)
}

// ------------------------------------------------------------------
// Integer parsing: strtoimax / strtoumax base-0 + char constants
// ------------------------------------------------------------------

/// Result of parsing an integer argument.
struct IntParse {
    /// end index into the argument (0 => no conversion)
    end: usize,
    /// ERANGE seen (value clamped)
    erange: bool,
}

fn parse_uint_mag(s: &[u8], base: u32, i: &mut usize, limit: u128) -> (u128, bool) {
    let mut mag: u128 = 0;
    let mut overflow = false;
    while *i < s.len() {
        let c = s[*i];
        let d = match c {
            b'0'..=b'9' => (c - b'0') as u32,
            b'a'..=b'z' => (c - b'a' + 10) as u32,
            b'A'..=b'Z' => (c - b'A' + 10) as u32,
            _ => break,
        };
        if d >= base {
            break;
        }
        *i += 1;
        if !overflow {
            mag = mag * base as u128 + d as u128;
            if mag > limit {
                overflow = true;
            }
        }
    }
    (mag, overflow)
}

/// strtoumax(s, 0): returns (value, end, erange). Accepts '-' (negates
/// modulo 2^64) per strtoumax semantics.
fn strtoumax(s: &[u8]) -> (u64, IntParse) {
    let n = s.len();
    let mut i = skip_ws(s, 0);
    let mut neg = false;
    if i < n && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let digits_start = i;
    let mut base = 10u32;
    if i + 1 < n && s[i] == b'0' {
        let c1 = s[i + 1];
        if c1 == b'x' || c1 == b'X' {
            // need a hex digit after 0x else fall back to "0"
            if i + 2 < n && s[i + 2].is_ascii_hexdigit() {
                base = 16;
                i += 2;
            } else {
                i += 1; // just the '0'
                return (
                    apply_sign_u(0, neg),
                    IntParse {
                        end: i,
                        erange: false,
                    },
                );
            }
        } else if c1 == b'b' || c1 == b'B' {
            if i + 2 < n && (s[i + 2] == b'0' || s[i + 2] == b'1') {
                base = 2;
                i += 2;
            } else {
                i += 1;
                return (
                    apply_sign_u(0, neg),
                    IntParse {
                        end: i,
                        erange: false,
                    },
                );
            }
        } else {
            // leading 0 -> octal (or bare "0" before 8/9/non-digit)
            base = 8;
            i += 1;
        }
    }
    let (mag, overflow) = parse_uint_mag(s, base, &mut i, u128::from(u64::MAX));
    if i == digits_start {
        // no digits -> endptr = original (0)
        return (
            0,
            IntParse {
                end: 0,
                erange: false,
            },
        );
    }
    let erange = overflow || mag > u128::from(u64::MAX);
    // On overflow strtoumax returns UINTMAX_MAX directly (sign not
    // applied); otherwise a leading '-' negates modulo 2^64.
    let val = if erange {
        u64::MAX
    } else {
        apply_sign_u(mag, neg)
    };
    (val, IntParse { end: i, erange })
}

fn apply_sign_u(mag: u128, neg: bool) -> u64 {
    if neg {
        // strtoumax negates modulo 2^64
        let m = mag.min(u128::from(u64::MAX));
        0u64.wrapping_sub(m as u64)
    } else {
        mag.min(u128::from(u64::MAX)) as u64
    }
}

/// strtoimax(s, 0): returns (value, end, erange).
fn strtoimax(s: &[u8]) -> (i64, IntParse) {
    let n = s.len();
    let mut i = skip_ws(s, 0);
    let mut neg = false;
    if i < n && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let digits_start = i;
    let mut base = 10u32;
    if i + 1 < n && s[i] == b'0' {
        let c1 = s[i + 1];
        if c1 == b'x' || c1 == b'X' {
            if i + 2 < n && s[i + 2].is_ascii_hexdigit() {
                base = 16;
                i += 2;
            } else {
                i += 1;
                return (
                    0,
                    IntParse {
                        end: i,
                        erange: false,
                    },
                );
            }
        } else if c1 == b'b' || c1 == b'B' {
            if i + 2 < n && (s[i + 2] == b'0' || s[i + 2] == b'1') {
                base = 2;
                i += 2;
            } else {
                i += 1;
                return (
                    0,
                    IntParse {
                        end: i,
                        erange: false,
                    },
                );
            }
        } else {
            // leading 0 -> octal (or bare "0" before 8/9/non-digit)
            base = 8;
            i += 1;
        }
    }
    let limit = if neg {
        (i64::MAX as u128) + 1
    } else {
        i64::MAX as u128
    };
    let (mag, overflow) = parse_uint_mag(s, base, &mut i, limit);
    if i == digits_start {
        return (
            0,
            IntParse {
                end: 0,
                erange: false,
            },
        );
    }
    let erange = overflow || mag > limit;
    let val = if neg {
        if mag > i64::MAX as u128 {
            i64::MIN
        } else {
            -(mag as i64)
        }
    } else if mag > i64::MAX as u128 {
        i64::MAX
    } else {
        mag as i64
    };
    (val, IntParse { end: i, erange })
}

// ------------------------------------------------------------------
// Engine: output buffers, diagnostics, directive dispatch
// ------------------------------------------------------------------

/// printf engine state. `prog` is argv[0] verbatim for diagnostics.
pub struct Engine {
    prog: Vec<u8>,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
    pub status: i32,
    /// Some(code) => halt immediately (\c -> 0, fatal -> 1)
    halt: Option<i32>,
    /// A directive overflowed libc printf's int width/precision range:
    /// it emitted nothing; close_stdout reports "write error" at exit.
    write_error: bool,
    posixly: bool,
}

/// Directive flags/width/precision parsed from a % specification.
#[derive(Default, Clone, Copy)]
struct Spec {
    minus: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    group: bool,
    width: Option<i64>,
    prec: Option<i64>, // None = omitted; negative already normalized
}

impl Engine {
    pub fn new(prog: &[u8], posixly: bool) -> Self {
        Engine {
            prog: prog.to_vec(),
            out: Vec::new(),
            err: Vec::new(),
            status: 0,
            halt: None,
            write_error: false,
            posixly,
        }
    }

    pub fn halted(&self) -> bool {
        self.halt.is_some()
    }
    pub fn halt_code(&self) -> i32 {
        self.halt.unwrap_or(self.status)
    }

    /// Public diagnostic for warnings that must not set exit status.
    pub fn diag_pub(&mut self, msg: &[u8]) {
        self.diag(msg);
    }

    fn diag(&mut self, msg: &[u8]) {
        self.err.extend_from_slice(&self.prog);
        self.err.extend_from_slice(b": ");
        self.err.extend_from_slice(msg);
        self.err.push(b'\n');
    }

    /// error(0,0,fmt,...) style: nonfatal, sets status=1.
    fn error0(&mut self, msg: &[u8]) {
        self.diag(msg);
        self.status = 1;
    }

    /// error(EXIT_FAILURE,...) style: fatal.
    fn fatal(&mut self, msg: &[u8]) {
        self.diag(msg);
        self.halt = Some(1);
    }

    fn quote_locale_bytes(&self, s: &[u8]) -> Vec<u8> {
        quote_locale(s)
    }

    /// verify_numeric equivalent: report parse problems.
    fn verify(&mut self, s: &[u8], end: usize, erange: bool) {
        if erange {
            // error(0, errno, "%s", quote(s)) -> "prog: ‘s’: ERANGE text"
            let mut m = self.quote_locale_bytes(s);
            m.push(b':');
            m.push(b' ');
            m.extend_from_slice(self.strerror_erange().as_bytes());
            self.error0(&m);
        } else if end < s.len() || (end == 0 && !s.is_empty()) {
            let mut m = self.quote_locale_bytes(s);
            m.push(b':');
            m.push(b' ');
            if end == 0 {
                m.extend_from_slice(b"expected a numeric value");
            } else {
                m.extend_from_slice(b"value not completely converted");
            }
            self.error0(&m);
        }
    }

    fn strerror_erange(&self) -> String {
        // SAFETY: strerror returns a static string.
        unsafe {
            let p = libc::strerror(libc::ERANGE);
            if p.is_null() {
                return "Numerical result out of range".to_string();
            }
            std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }

    /// STRTOX char-constant path: '"' or '\'' followed by a char.
    /// Returns (value, next_index_after_char) — index of the byte
    /// following the consumed character (where C's ++s lands).
    fn char_const(&self, s: &[u8]) -> Option<(u64, usize)> {
        if s.len() < 2 || !(s[0] == b'"' || s[0] == b'\'') {
            return None;
        }
        if utf8_locale() {
            if let Some((cp, len)) = decode_utf8(&s[1..]) {
                return Some((cp as u64, 1 + len));
            }
        }
        Some((s[1] as u64, 2))
    }

    /// cfcc warning for trailing chars after a char constant.
    /// error(0,0,...) diagnostic only — does NOT set exit_status.
    fn cfcc_warn(&mut self, s: &[u8], next: usize) {
        if next < s.len() && !self.posixly {
            let mut m = Vec::new();
            m.extend_from_slice(b"warning: ");
            m.extend_from_slice(&s[next..]);
            m.extend_from_slice(b": character(s) following character constant have been ignored");
            self.diag(&m);
        }
    }

    fn vstrtoimax(&mut self, s: &[u8]) -> i64 {
        if let Some((v, next)) = self.char_const(s) {
            self.cfcc_warn(s, next);
            return v as i64;
        }
        let (v, p) = strtoimax(s);
        self.verify(s, p.end, p.erange);
        v
    }

    fn vstrtoumax(&mut self, s: &[u8]) -> u64 {
        if let Some((v, next)) = self.char_const(s) {
            self.cfcc_warn(s, next);
            return v;
        }
        let (v, p) = strtoumax(s);
        self.verify(s, p.end, p.erange);
        v
    }

    fn vstrtold(&mut self, s: &[u8]) -> Ld {
        if let Some((v, next)) = self.char_const(s) {
            self.cfcc_warn(s, next);
            return Ld::from_u64(v, false);
        }
        let (v, end, er) = strtold(s);
        self.verify(s, end, er);
        v
    }

    // ---- escapes ----

    fn put(&mut self, b: u8) {
        self.out.push(b);
    }

    fn put_str(&mut self, s: &[u8]) {
        self.out.extend_from_slice(s);
    }

    /// print_esc_char for \a \b \c \e \f \n \r \t \v.
    fn esc_char(&mut self, c: u8) {
        match c {
            b'a' => self.put(0x07),
            b'b' => self.put(0x08),
            b'c' => self.halt = Some(0), // exit(EXIT_SUCCESS)
            b'e' => self.put(0x1b),
            b'f' => self.put(0x0c),
            b'n' => self.put(b'\n'),
            b'r' => self.put(b'\r'),
            b't' => self.put(b'\t'),
            b'v' => self.put(0x0b),
            _ => self.put(c),
        }
    }

    /// print_esc at position i (s[i] == '\\'). Advances i past the
    /// escape. octal_0 = %b mode (\0ooo).
    fn print_esc(&mut self, s: &[u8], i: &mut usize, octal_0: bool) {
        let n = s.len();
        let mut p = *i + 1;
        if p >= n {
            // trailing backslash -> literal '\\'
            self.put(b'\\');
            *i = p;
            return;
        }
        let c = s[p];
        if c == b'x' {
            p += 1;
            let mut val: u32 = 0;
            let mut len = 0;
            while len < 2 && p < n && s[p].is_ascii_hexdigit() {
                val = val * 16 + hexval(s[p]);
                len += 1;
                p += 1;
            }
            if len == 0 {
                self.fatal(b"missing hexadecimal number in escape");
                return;
            }
            self.put((val & 0xff) as u8);
        } else if matches!(c, b'0'..=b'7') {
            let mut val: u32 = 0;
            let mut len = 0;
            if octal_0 && c == b'0' {
                p += 1;
            }
            while len < 3 && p < n && s[p].is_ascii_digit() && s[p] < b'8' {
                val = val * 8 + (s[p] - b'0') as u32;
                len += 1;
                p += 1;
            }
            self.put((val & 0xff) as u8);
        } else if c == b'"'
            || c == b'\\'
            || matches!(
                c,
                b'a' | b'b' | b'c' | b'e' | b'f' | b'n' | b'r' | b't' | b'v'
            )
        {
            p += 1;
            self.esc_char(c);
        } else if c == b'u' || c == b'U' {
            let is_u = c == b'u';
            let ndig = if is_u { 4 } else { 8 };
            p += 1;
            let mut uni: u32 = 0;
            for _ in 0..ndig {
                if p >= n || !s[p].is_ascii_hexdigit() {
                    self.fatal(b"missing hexadecimal number in escape");
                    return;
                }
                uni = uni * 16 + hexval(s[p]);
                p += 1;
            }
            if (0xd800..=0xdfff).contains(&uni) {
                let mut m = Vec::new();
                m.extend_from_slice(b"invalid universal character name \\");
                m.push(if is_u { b'u' } else { b'U' });
                m.extend_from_slice(
                    format!("{:0width$x}", uni, width = if is_u { 4 } else { 8 }).as_bytes(),
                );
                self.fatal(&m);
                return;
            }
            print_unicode_char(&mut self.out, uni);
        } else {
            // unknown escape -> literal backslash + char
            self.put(b'\\');
            if p < n {
                self.put(s[p]);
                p += 1;
            }
        }
        *i = p - 1;
    }

    /// print_esc_string for %b (octal_0 = true).
    fn print_esc_string(&mut self, s: &[u8]) {
        let mut i = 0;
        while i < s.len() && self.halt.is_none() {
            if s[i] == b'\\' {
                self.print_esc(s, &mut i, true);
            } else {
                self.put(s[i]);
            }
            i += 1;
        }
    }

    // ---- directive formatting ----

    /// Apply width/flags padding to a finished body (sign included).
    /// `zero_ok`: '0' flag may apply. `int_prec`: integer conversion
    /// with explicit precision suppresses '0'.
    fn pad(&mut self, spec: &Spec, mut body: Vec<u8>, zero_ok: bool) {
        let width = spec.width.unwrap_or(0);
        if width <= 0 {
            self.put_str(&body);
            return;
        }
        let w = width as usize;
        if body.len() >= w {
            self.put_str(&body);
            return;
        }
        let padn = w - body.len();
        if spec.minus {
            self.put_str(&body);
            self.out.extend(std::iter::repeat(b' ').take(padn));
            return;
        }
        let zero_pad = spec.zero && zero_ok;
        if zero_pad {
            // insert zeros after sign and after 0x/0X prefix
            let mut pos = 0;
            if pos < body.len() && matches!(body[pos], b'-' | b'+' | b' ') {
                pos += 1;
            }
            if pos + 1 < body.len() && body[pos] == b'0' && matches!(body[pos + 1], b'x' | b'X') {
                pos += 2;
            }
            let mut nb = Vec::with_capacity(w);
            nb.extend_from_slice(&body[..pos]);
            nb.extend(std::iter::repeat(b'0').take(padn));
            nb.extend_from_slice(&body[pos..]);
            body = nb;
        } else {
            let mut nb = Vec::with_capacity(w);
            nb.extend(std::iter::repeat(b' ').take(padn));
            nb.extend_from_slice(&body);
            body = nb;
        }
        self.put_str(&body);
    }

    /// Sign prefix for a conversion.
    fn sign_prefix(&self, spec: &Spec, neg: bool) -> u8 {
        if neg {
            b'-'
        } else if spec.plus {
            b'+'
        } else if spec.space {
            b' '
        } else {
            0
        }
    }

    /// libc printf fails the whole conversion (EOVERFLOW -> stream
    /// error -> "write error" at exit) when a literal or '*' width or
    /// precision leaves no room under INT_MAX (glibc needs value+2).
    /// The directive emits nothing.
    fn spec_over(&self, spec: &Spec) -> bool {
        const LIMIT: i64 = i32::MAX as i64 - 1;
        spec.width.is_some_and(|w| w >= LIMIT) || spec.prec.is_some_and(|p| p >= LIMIT)
    }

    /// Integer conversion body: digits in base, precision zero-fill,
    /// '#' alternate, sign, grouping. Returns nothing — writes padded.
    fn emit_int(&mut self, spec: &Spec, conv: u8, val_i: i64, val_u: u64) {
        if self.spec_over(spec) {
            self.write_error = true;
            return;
        }

        let unsigned = matches!(conv, b'o' | b'u' | b'x' | b'X');
        let v = if unsigned { val_u } else { val_i as u64 };
        let is_neg = !unsigned && val_i < 0;
        let base = match conv {
            b'o' => 8,
            b'x' | b'X' => 16,
            _ => 10,
        };
        let mut digits = if base == 16 {
            format!("{:x}", v)
        } else if base == 8 {
            format!("{:o}", v)
        } else if unsigned {
            // unsigned decimal
            let mut x = v;
            let mut s = Vec::new();
            loop {
                s.push(b'0' + (x % 10) as u8);
                x /= 10;
                if x == 0 {
                    break;
                }
            }
            s.reverse();
            String::from_utf8(s).unwrap()
        } else {
            // signed decimal of |v|
            let mag = if is_neg {
                (val_i as i128).unsigned_abs()
            } else {
                val_i as u128
            };
            mag.to_string()
        };
        // precision: minimum digit count; 0 + value 0 -> empty
        let prec = spec.prec.unwrap_or(-1);
        if prec == 0 && v == 0 {
            digits.clear();
        } else if prec > 0 && digits.len() < prec as usize {
            digits = "0".repeat(prec as usize - digits.len()) + &digits;
        }
        // '#' alternate
        let mut prefix: Vec<u8> = Vec::new();
        if spec.alt {
            match conv {
                b'o' => {
                    if !digits.starts_with('0') {
                        digits.insert(0, '0');
                    }
                }
                b'x' | b'X' if v != 0 => {
                    prefix.extend_from_slice(if conv == b'x' { b"0x" } else { b"0X" });
                }
                _ => {}
            }
        }
        if conv == b'X' {
            digits = digits.to_uppercase();
        }
        let mut body = Vec::new();
        // '+'/' ' flags apply only to signed conversions.
        let sp = if unsigned {
            0
        } else {
            self.sign_prefix(spec, is_neg)
        };
        if sp != 0 {
            body.push(sp);
        }
        body.extend_from_slice(&prefix);
        body.extend_from_slice(digits.as_bytes());
        if spec.group {
            apply_grouping(&mut body);
        }
        // '0' suppressed whenever an explicit precision is present
        // (prec >= 0; negative star precision was normalized to None).
        self.pad(spec, body, prec < 0);
    }

    // ---- float formatting ----

    fn fmt_f(dec: &Dec, prec: i64, alt: bool) -> Vec<u8> {
        let p = prec.max(0);
        let t = dec.e + p + 1;
        let l = dec.d.len() as i64;
        let int_digits: Vec<u8> = if t <= 0 {
            let mut one = false;
            if t == 0 {
                if dec.d[0] > b'5' {
                    one = true;
                } else if dec.d[0] == b'5' {
                    one = dec.d[1..].iter().any(|&c| c != b'0');
                }
            }
            if one {
                vec![b'1']
            } else {
                vec![b'0']
            }
        } else if t >= l {
            let mut v = dec.d.clone();
            v.extend(std::iter::repeat(b'0').take((t - l) as usize));
            v
        } else {
            let mut kept: Vec<u8> = dec.d[..t as usize].to_vec();
            let fd = &dec.d[t as usize..];
            let up = fd[0] > b'5'
                || (fd[0] == b'5'
                    && (fd[1..].iter().any(|&c| c != b'0')
                        || (kept.last().unwrap() - b'0') % 2 == 1));
            if up {
                let mut i = kept.len();
                loop {
                    if i == 0 {
                        kept.insert(0, b'1');
                        break;
                    }
                    i -= 1;
                    if kept[i] == b'9' {
                        kept[i] = b'0';
                    } else {
                        kept[i] += 1;
                        break;
                    }
                }
            }
            kept
        };
        if p == 0 {
            if alt {
                let mut v = int_digits;
                v.push(b'.');
                return v;
            }
            return int_digits;
        }
        let mut out = Vec::new();
        let ilen = int_digits.len() as i64;
        if ilen <= p {
            out.push(b'0');
            out.push(b'.');
            out.extend(std::iter::repeat(b'0').take((p - ilen) as usize));
            out.extend_from_slice(&int_digits);
        } else {
            let cut = (ilen - p) as usize;
            out.extend_from_slice(&int_digits[..cut]);
            out.push(b'.');
            out.extend_from_slice(&int_digits[cut..]);
        }
        out
    }

    fn fmt_e(dec: &Dec, prec: i64, upper: bool, alt: bool) -> Vec<u8> {
        let n = (prec + 1).max(1) as usize;
        let (mut d2, e2) = round_sig(&dec.d, dec.e, n);
        // normalize to exactly n digits
        if d2.len() > n {
            d2.truncate(n);
        }
        while d2.len() < n {
            d2.push(b'0');
        }
        let mut out = Vec::new();
        out.push(d2[0]);
        if prec > 0 || alt {
            out.push(b'.');
            out.extend_from_slice(&d2[1..]);
        }
        out.push(if upper { b'E' } else { b'e' });
        let esign = if e2 < 0 { b'-' } else { b'+' };
        out.push(esign);
        let ae = e2.abs();
        let es = ae.to_string();
        if es.len() < 2 {
            out.push(b'0');
        }
        out.extend_from_slice(es.as_bytes());
        out
    }

    fn fmt_g(dec: &Dec, prec: Option<i64>, upper: bool, alt: bool) -> Vec<u8> {
        let mut p = prec.unwrap_or(6);
        if p == 0 {
            p = 1;
        }
        let pu = p as usize;
        let (mut d2, e2) = round_sig(&dec.d, dec.e, pu);
        if d2.len() > pu {
            d2.truncate(pu);
        }
        while d2.len() < pu {
            d2.push(b'0');
        }
        let x = e2;
        if x < -4 || x >= p {
            // e style, precision p-1
            let mut mant: Vec<u8> = Vec::new();
            mant.push(d2[0]);
            let frac = &d2[1..];
            if pu > 1 || alt {
                mant.push(b'.');
                if alt {
                    mant.extend_from_slice(frac);
                } else {
                    // strip trailing zeros
                    let mut end = frac.len();
                    while end > 0 && frac[end - 1] == b'0' {
                        end -= 1;
                    }
                    mant.extend_from_slice(&frac[..end]);
                    if end == 0 {
                        // remove the '.' we just pushed if frac empty
                        mant.pop();
                    }
                }
            }
            mant.push(if upper { b'E' } else { b'e' });
            mant.push(if x < 0 { b'-' } else { b'+' });
            let es = x.abs().to_string();
            if es.len() < 2 {
                mant.push(b'0');
            }
            mant.extend_from_slice(es.as_bytes());
            mant
        } else {
            // f style, precision p-1-x
            let point = x + 1; // digits before decimal point
            let mut intpart: Vec<u8> = Vec::new();
            let mut fracpart: Vec<u8> = Vec::new();
            if point <= 0 {
                intpart.push(b'0');
                fracpart.extend(std::iter::repeat(b'0').take((-point) as usize));
                fracpart.extend_from_slice(&d2);
            } else if point as usize >= d2.len() {
                intpart.extend_from_slice(&d2);
                intpart.extend(std::iter::repeat(b'0').take(point as usize - d2.len()));
            } else {
                intpart.extend_from_slice(&d2[..point as usize]);
                fracpart.extend_from_slice(&d2[point as usize..]);
            }
            if alt {
                let mut out = intpart;
                out.push(b'.');
                out.extend_from_slice(&fracpart);
                out
            } else {
                // strip trailing zeros of fracpart
                let mut end = fracpart.len();
                while end > 0 && fracpart[end - 1] == b'0' {
                    end -= 1;
                }
                fracpart.truncate(end);
                let mut out = intpart;
                if !fracpart.is_empty() {
                    out.push(b'.');
                    out.extend_from_slice(&fracpart);
                }
                out
            }
        }
    }

    /// %a formatting: returns body without sign.
    fn fmt_a(sig: u64, exp_field: u16, prec: Option<i64>, alt: bool, upper: bool) -> Vec<u8> {
        if sig == 0 && exp_field == 0 {
            // zero: "0x0p+0" (frac zeros per precision, '.' per alt)
            let mut out = Vec::new();
            out.extend_from_slice(if upper { b"0X" } else { b"0x" });
            out.push(b'0');
            match prec {
                Some(p) if p > 0 => {
                    out.push(b'.');
                    out.extend(std::iter::repeat(b'0').take(p as usize));
                }
                Some(_) | None => {
                    if alt {
                        out.push(b'.');
                    }
                }
            }
            out.push(if upper { b'P' } else { b'p' });
            out.extend_from_slice(b"+0");
            return out;
        }
        let e_unb: i64 = if exp_field == 0 {
            -16382
        } else {
            exp_field as i64 - 16383
        };
        let mut pexp = e_unb - 3;
        // produce (leading hex digit, frac nibbles string)
        let (h, frac): (u8, Vec<u8>) = match prec {
            None => {
                let nib: Vec<u8> = (0..16)
                    .map(|k| hexval_of((sig >> (60 - 4 * k)) & 0xf))
                    .collect();
                let mut f = nib[1..].to_vec();
                while f.last() == Some(&b'0') {
                    f.pop();
                }
                (nib[0], f)
            }
            Some(p) => {
                if p <= 15 {
                    let pu = p as usize;
                    let keep = 4 + 4 * pu; // bits
                    let shift = 64 - keep;
                    let kept = if shift == 0 {
                        sig
                    } else {
                        let mut k = sig >> shift;
                        let rem_mask = (1u64 << shift) - 1;
                        let rem = sig & rem_mask;
                        let half = 1u64 << (shift - 1);
                        if rem > half || (rem == half && k & 1 == 1) {
                            k += 1;
                            if k == (1u64 << keep) {
                                // mantissa overflow: 0x10.00 -> 0x1.00 * 16
                                k >>= 4;
                                pexp += 4;
                            }
                        }
                        k
                    };
                    let h = hexval_of((kept >> (4 * pu)) & 0xf);
                    let mut f = Vec::with_capacity(pu);
                    for k in (0..pu).rev() {
                        f.push(hexval_of((kept >> (4 * k)) & 0xf));
                    }
                    (h, f)
                } else {
                    let pu = p as usize;
                    let h = hexval_of(sig >> 60);
                    let mut f = Vec::with_capacity(pu);
                    for k in (0..15).rev() {
                        f.push(hexval_of((sig >> (4 * k)) & 0xf));
                    }
                    f.resize(pu, b'0');
                    (h, f)
                }
            }
        };
        let mut out = Vec::new();
        out.extend_from_slice(if upper { b"0X" } else { b"0x" });
        out.push(if upper { h.to_ascii_uppercase() } else { h });
        if !frac.is_empty() || alt {
            out.push(b'.');
            for &c in &frac {
                out.push(if upper { c.to_ascii_uppercase() } else { c });
            }
        }
        out.push(if upper { b'P' } else { b'p' });
        out.push(if pexp < 0 { b'-' } else { b'+' });
        out.extend_from_slice(pexp.abs().to_string().as_bytes());
        out
    }

    /// Float conversion: build unsigned body + neg flag.
    /// Returns (neg, body_without_sign, nan_or_inf).
    fn float_body(&mut self, conv: u8, spec: &Spec, arg: &[u8]) -> (bool, Vec<u8>, bool) {
        let ld = self.vstrtold(arg);
        if self.spec_over(spec) {
            self.write_error = true;
            return (false, Vec::new(), false);
        }
        let upper = conv.is_ascii_uppercase();
        let c = conv.to_ascii_lowercase();
        let prec = spec.prec; // Option<i64>, None -> default per conv
        if ld.is_nan() {
            let s = if upper {
                b"NAN".to_vec()
            } else {
                b"nan".to_vec()
            };
            return (ld.neg, s, true);
        }
        if ld.is_inf() {
            let s = if upper {
                b"INF".to_vec()
            } else {
                b"inf".to_vec()
            };
            return (ld.neg, s, true);
        }
        // finite: get sig/exp_field
        let sig_field = if ld.exp == 0 {
            ld.sig & 0x7fff_ffff_ffff_ffff
        } else {
            ld.sig
        };
        let e2: i64 = if ld.exp == 0 {
            -16445
        } else {
            ld.exp as i64 - 16383 - 63
        };
        if c == b'a' {
            let body = Self::fmt_a(ld.sig, ld.exp, prec, spec.alt, upper);
            return (ld.neg, body, false);
        }
        if ld.is_zero() {
            // zero: format per conversion
            let p = prec.unwrap_or(6).max(0);
            let body = match c {
                b'f' => {
                    let mut b = vec![b'0'];
                    if p > 0 || spec.alt {
                        b.push(b'.');
                        b.extend(std::iter::repeat(b'0').take(p as usize));
                    }
                    b
                }
                b'e' => {
                    let mut b = Vec::new();
                    b.push(b'0');
                    if p > 0 || spec.alt {
                        b.push(b'.');
                        b.extend(std::iter::repeat(b'0').take(p as usize));
                    }
                    b.push(if upper { b'E' } else { b'e' });
                    b.extend_from_slice(b"+00");
                    b
                }
                b'g' => {
                    if spec.alt {
                        let pp = prec.unwrap_or(6).max(1);
                        let mut b = vec![b'0', b'.'];
                        b.extend(std::iter::repeat(b'0').take((pp - 1).max(0) as usize));
                        b
                    } else {
                        vec![b'0']
                    }
                }
                _ => unreachable!(),
            };
            return (ld.neg, body, false);
        }
        let dec = ld_decimal(sig_field, e2);
        let body = match c {
            b'f' => Self::fmt_f(&dec, prec.unwrap_or(6), spec.alt),
            b'e' => Self::fmt_e(&dec, prec.unwrap_or(6), upper, spec.alt),
            b'g' => Self::fmt_g(&dec, prec, upper, spec.alt),
            _ => unreachable!(),
        };
        (ld.neg, body, false)
    }

    /// Emit a float directive with sign + padding.
    fn emit_float(&mut self, conv: u8, spec: &Spec, arg: &[u8]) {
        let (neg, body, nan_inf) = self.float_body(conv, spec, arg);
        if self.spec_over(spec) {
            return; // float_body already flagged write_error
        }
        let mut out_body = Vec::new();
        let sp = self.sign_prefix(spec, neg);
        if sp != 0 {
            out_body.push(sp);
        }
        out_body.extend_from_slice(&body);
        if spec.group {
            apply_grouping(&mut out_body);
        }
        // '0' ignored for nan/inf
        let zero_ok = !nan_inf;
        self.pad(spec, out_body, zero_ok);
    }

    /// Emit a char directive.
    fn emit_char(&mut self, spec: &Spec, arg: &[u8]) {
        if self.spec_over(spec) {
            self.write_error = true;
            return;
        }

        let c = if arg.is_empty() { 0 } else { arg[0] };
        let mut body = vec![c];
        if spec.group {
            apply_grouping(&mut body);
        }
        self.pad(spec, body, false);
    }

    /// Emit a string directive.
    fn emit_str(&mut self, spec: &Spec, arg: &[u8]) {
        if self.spec_over(spec) {
            self.write_error = true;
            return;
        }

        let mut body: Vec<u8> = arg.to_vec();
        if let Some(p) = spec.prec {
            if p >= 0 && body.len() > p as usize {
                body.truncate(p as usize);
            }
        }
        self.pad(spec, body, false);
    }

    /// Parse one %-directive starting at fmt[i]=='%'. Returns new index
    /// (position after directive) or sets halt on fatal error.
    fn direc(&mut self, fmt: &[u8], i: &mut usize, args: &[Vec<u8>], ai: &mut usize) {
        let n = fmt.len();
        let start = *i;
        *i += 1; // consume '%'
        if *i >= n {
            // format ends with '%' -> conversion is '\0' -> invalid
            self.invalid_direc(fmt, start, n);
            return;
        }
        let c1 = fmt[*i];
        if c1 == b'%' {
            self.put(b'%');
            *i += 1;
            return;
        }
        if c1 == b'b' {
            *i += 1;
            if *ai < args.len() {
                let a = args[*ai].clone();
                *ai += 1;
                self.print_esc_string(&a);
            }
            return;
        }
        if c1 == b'q' {
            *i += 1;
            if *ai < args.len() {
                let a = args[*ai].clone();
                *ai += 1;
                let q = quote_shell(&a);
                self.put_str(&q);
            }
            return;
        }

        // flags
        let mut spec = Spec::default();
        let mut ok = [false; 256];
        for &c in b"aAcdeEfFgGiosuxX".iter() {
            ok[c as usize] = true;
        }
        loop {
            if *i >= n {
                break;
            }
            match fmt[*i] {
                b'I' => {
                    // alternative-digits flag: same ok[] restriction
                    // as '\'', but does NOT request grouping.
                    for &c in b"aAceEosxX".iter() {
                        ok[c as usize] = false;
                    }
                    *i += 1;
                }
                b'\'' => {
                    for &c in b"aAceEosxX".iter() {
                        ok[c as usize] = false;
                    }
                    spec.group = true;
                    *i += 1;
                }
                b'-' => {
                    spec.minus = true;
                    *i += 1;
                }
                b'+' => {
                    spec.plus = true;
                    *i += 1;
                }
                b' ' => {
                    spec.space = true;
                    *i += 1;
                }
                b'#' => {
                    spec.alt = true;
                    for &c in b"cdisu".iter() {
                        ok[c as usize] = false;
                    }
                    *i += 1;
                }
                b'0' => {
                    spec.zero = true;
                    ok[b'c' as usize] = false;
                    ok[b's' as usize] = false;
                    *i += 1;
                }
                _ => break,
            }
        }

        // field width
        if *i < n && fmt[*i] == b'*' {
            *i += 1;
            let w = if *ai < args.len() {
                let a = args[*ai].clone();
                *ai += 1;
                self.vstrtoimax(&a)
            } else {
                0
            };
            if !(i32::MIN as i64..=i32::MAX as i64).contains(&w) {
                let mut m = Vec::new();
                m.extend_from_slice(b"invalid field width: ");
                m.extend_from_slice(&self.quote_locale_bytes(if *ai > 0 {
                    &args[*ai - 1]
                } else {
                    b""
                }));
                self.fatal(&m);
                return;
            }
            if w < 0 {
                spec.minus = true;
                spec.width = Some(-w);
            } else {
                spec.width = Some(w);
            }
        } else {
            let mut w: i64 = 0;
            let mut any = false;
            while *i < n && fmt[*i].is_ascii_digit() {
                any = true;
                w = w.saturating_mul(10).saturating_add((fmt[*i] - b'0') as i64);
                *i += 1;
            }
            if any {
                spec.width = Some(w);
            }
        }

        // precision
        if *i < n && fmt[*i] == b'.' {
            *i += 1;
            ok[b'c' as usize] = false;
            if *i < n && fmt[*i] == b'*' {
                *i += 1;
                let p = if *ai < args.len() {
                    let a = args[*ai].clone();
                    *ai += 1;
                    self.vstrtoimax(&a)
                } else {
                    0
                };
                if p < 0 {
                    spec.prec = None; // negative -> omitted
                } else if p > i32::MAX as i64 {
                    let mut m = Vec::new();
                    m.extend_from_slice(b"invalid precision: ");
                    m.extend_from_slice(&self.quote_locale_bytes(if *ai > 0 {
                        &args[*ai - 1]
                    } else {
                        b""
                    }));
                    self.fatal(&m);
                    return;
                } else {
                    spec.prec = Some(p);
                }
            } else {
                let mut p: i64 = 0;
                while *i < n && fmt[*i].is_ascii_digit() {
                    p = p.saturating_mul(10).saturating_add((fmt[*i] - b'0') as i64);
                    *i += 1;
                }
                spec.prec = Some(p);
            }
        }

        // length modifiers
        while *i < n && matches!(fmt[*i], b'l' | b'L' | b'h' | b'j' | b't' | b'z') {
            *i += 1;
        }

        if *i >= n {
            self.invalid_direc(fmt, start, n);
            return;
        }
        let conv = fmt[*i];
        *i += 1;
        if !ok[conv as usize] {
            self.invalid_direc(fmt, start, *i);
            return;
        }

        // argument
        let arg: Vec<u8> = if *ai < args.len() {
            let a = args[*ai].clone();
            *ai += 1;
            a
        } else {
            Vec::new()
        };

        match conv {
            b'd' | b'i' => {
                let v = self.vstrtoimax(&arg);
                self.emit_int(&spec, conv, v, v as u64);
            }
            b'o' | b'u' | b'x' | b'X' => {
                let v = self.vstrtoumax(&arg);
                self.emit_int(&spec, conv, v as i64, v);
            }
            b'a' | b'A' | b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => {
                self.emit_float(conv, &spec, &arg);
            }
            b'c' => self.emit_char(&spec, &arg),
            b's' => self.emit_str(&spec, &arg),
            _ => unreachable!(),
        }
    }

    fn invalid_direc(&mut self, fmt: &[u8], start: usize, end: usize) {
        // "%.*s: invalid conversion specification" — speclen = end-start
        // capped at INT_MAX; printf %.*s stops at NUL.
        let mut m = Vec::new();
        m.extend_from_slice(&fmt[start..end]);
        // strip at first NUL (can't occur mid-format but be safe)
        if let Some(z) = m.iter().position(|&b| b == 0) {
            m.truncate(z);
        }
        m.extend_from_slice(b": invalid conversion specification");
        self.fatal(&m);
    }

    /// print_formatted: returns number of args consumed.
    pub fn print_formatted(&mut self, fmt: &[u8], args: &[Vec<u8>], mut ai: usize) -> usize {
        let start_ai = ai;
        let mut i = 0usize;
        while i < fmt.len() {
            if self.halt.is_some() {
                break;
            }
            match fmt[i] {
                b'%' => self.direc(fmt, &mut i, args, &mut ai),
                b'\\' => {
                    self.print_esc(fmt, &mut i, false);
                    i += 1;
                }
                c => {
                    self.put(c);
                    i += 1;
                }
            }
        }
        ai - start_ai
    }
}

fn hexval(c: u8) -> u32 {
    match c {
        b'0'..=b'9' => (c - b'0') as u32,
        b'a'..=b'f' => (c - b'a' + 10) as u32,
        b'A'..=b'F' => (c - b'A' + 10) as u32,
        _ => 0,
    }
}

fn hexval_of(v: u64) -> u8 {
    match v {
        0..=9 => b'0' + v as u8,
        _ => b'a' + (v as u8 - 10),
    }
}

/// Top-level driver: returns (stdout, stderr, exit_code).
pub fn run(prog: &[u8], fmt: &[u8], args: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>, i32) {
    let posixly = std::env::var_os("POSIXLY_CORRECT").is_some();
    let mut e = Engine::new(prog, posixly);
    let mut ai = 0usize;
    loop {
        if e.halted() {
            break;
        }
        let used = e.print_formatted(fmt, args, ai);
        ai += used;
        if used == 0 || ai >= args.len() {
            break;
        }
    }
    if ai < args.len() && !e.halted() {
        // error(0,0,...) warning only — does NOT affect exit status.
        let mut m = Vec::new();
        m.extend_from_slice(b"warning: ignoring excess arguments, starting with ");
        m.extend_from_slice(&quote_locale(&args[ai]));
        e.diag(&m);
    }
    // atexit(close_stdout): a stream error from an overflowed
    // conversion reports "write error" and fails the exit status.
    if e.write_error {
        e.diag(b"write error");
    }
    let code = if e.write_error {
        1
    } else if e.halted() {
        e.halt_code()
    } else {
        e.status
    };
    (e.out, e.err, code)
}

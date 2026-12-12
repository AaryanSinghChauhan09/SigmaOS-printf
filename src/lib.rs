//! printf — format and print data (POSIX printf + GNU extensions).
#![forbid(unsafe_code)]

/// Format output for `printf FORMAT [ARG...]`.
/// Supports %s %d %i %f %e %g %x %X %o %c %u %b %% with width/precision/flags,
/// and \n \t \\ \0NNN escapes in the format string.
pub fn format(fmt: &str, args: &[String]) -> String {
    let mut out = String::new();
    let mut argi = 0usize;
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            i += 1;
            match chars[i] {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'a' => out.push('\x07'),
                'b' => out.push('\x08'),
                'f' => out.push('\x0c'),
                'v' => out.push('\x0b'),
                '\\' => out.push('\\'),
                '0' => {
                    // \0ooo — up to three octal digits after the '0' introducer
                    i += 1;
                    let mut val = 0u32;
                    let mut n = 0;
                    while n < 3 && i < chars.len() && ('0'..='7').contains(&chars[i]) {
                        val = val * 8 + (chars[i] as u32 - '0' as u32);
                        i += 1;
                        n += 1;
                    }
                    i -= 1;
                    if let Some(ch) = char::from_u32(val & 0xff) {
                        out.push(ch);
                    }
                }
                _ => {
                    out.push('\\');
                    out.push(chars[i]);
                }
            }
            i += 1;
            continue;
        }
        if c != '%' {
            out.push(c);
            i += 1;
            continue;
        }
        // parse spec
        i += 1;
        if i >= chars.len() {
            out.push('%');
            break;
        }
        if chars[i] == '%' {
            out.push('%');
            i += 1;
            continue;
        }
        // flags
        let mut minus = false;
        let mut plus = false;
        let mut space = false;
        let mut zero = false;
        let mut hash = false;
        while i < chars.len() {
            match chars[i] {
                '-' => minus = true,
                '+' => plus = true,
                ' ' => space = true,
                '0' => zero = true,
                '#' => hash = true,
                _ => break,
            }
            i += 1;
        }
        // width
        let mut width = String::new();
        while i < chars.len() && chars[i].is_ascii_digit() {
            width.push(chars[i]);
            i += 1;
        }
        // precision
        let mut prec: Option<usize> = None;
        if i < chars.len() && chars[i] == '.' {
            i += 1;
            let mut p = String::new();
            while i < chars.len() && chars[i].is_ascii_digit() {
                p.push(chars[i]);
                i += 1;
            }
            prec = Some(p.parse().unwrap_or(0));
        }
        if i >= chars.len() {
            break;
        }
        let spec = chars[i];
        i += 1;
        let arg = args.get(argi).cloned().unwrap_or_default();
        argi += 1;
        let w: usize = width.parse().unwrap_or(0);
        match spec {
            's' => {
                let mut s = arg;
                if let Some(p) = prec {
                    s = s.chars().take(p).collect();
                }
                out.push_str(&pad(s, w, minus, ' ', zero));
            }
            'b' => {
                // %b: expand escapes in arg
                let mut s = String::new();
                let ac: Vec<char> = arg.chars().collect();
                let mut j = 0;
                while j < ac.len() {
                    if ac[j] == '\\' && j + 1 < ac.len() {
                        j += 1;
                        match ac[j] {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            'r' => s.push('\r'),
                            '\\' => s.push('\\'),
                            '0' => {
                                // \0ooo — up to three octal digits
                                j += 1;
                                let mut val = 0u32;
                                let mut n = 0;
                                while n < 3 && j < ac.len() && ('0'..='7').contains(&ac[j]) {
                                    val = val * 8 + (ac[j] as u32 - '0' as u32);
                                    j += 1;
                                    n += 1;
                                }
                                j -= 1;
                                if let Some(ch) = char::from_u32(val & 0xff) {
                                    s.push(ch);
                                }
                            }
                            c => {
                                s.push('\\');
                                s.push(c);
                            }
                        }
                    } else {
                        s.push(ac[j]);
                    }
                    j += 1;
                }
                if let Some(p) = prec {
                    s = s.chars().take(p).collect();
                }
                out.push_str(&pad(s, w, minus, ' ', zero));
            }
            'c' => {
                let s: String = arg.chars().take(1).collect();
                out.push_str(&pad(s, w, minus, ' ', zero));
            }
            'd' | 'i' | 'u' => {
                let n: i64 = parse_num(&arg);
                let s = format_int(n, w, minus, plus, space, zero, prec, hash, spec == 'u');
                out.push_str(&s);
            }
            'x' | 'X' | 'o' => {
                let n: u64 = arg
                    .trim_start_matches('-')
                    .parse()
                    .unwrap_or_else(|_| parse_num(&arg) as u64);
                let digits = match spec {
                    'x' => format!("{:x}", n),
                    'X' => format!("{:X}", n),
                    _ => format!("{:o}", n),
                };
                let s = apply_prec_num(digits, prec, hash, spec);
                out.push_str(&pad(s, w, minus, ' ', zero));
            }
            'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
                let n: f64 = arg.parse().unwrap_or(0.0);
                let p = prec.unwrap_or(6);
                let s = match spec {
                    'f' | 'F' => format!("{:.*}", p, n),
                    'e' => format!("{:.*e}", p, n),
                    'E' => format!("{:.*E}", p, n),
                    'g' | 'G' => format_g(n, p, spec.is_ascii_uppercase()),
                    _ => unreachable!(),
                };
                let s = apply_float_sign(s, plus, space);
                out.push_str(&pad(s, w, minus, ' ', false));
            }
            _ => {
                // unknown spec: output literally
                out.push('%');
                out.push(spec);
            }
        }
    }
    // reuse format if args remain
    if argi < args.len() {
        // POSIX: format is reused until args exhausted
        let rest = &args[argi..];
        out.push_str(&format(fmt, rest));
    }
    out
}

fn pad(s: String, w: usize, minus: bool, fill: char, zero: bool) -> String {
    let len = s.chars().count();
    if len >= w {
        return s;
    }
    let padn = w - len;
    let padding: String = std::iter::repeat(if zero { '0' } else { fill })
        .take(padn)
        .collect();
    if minus {
        format!("{s}{padding}")
    } else {
        format!("{padding}{s}")
    }
}

fn parse_num(s: &str) -> i64 {
    s.trim().parse().unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn format_int(
    n: i64,
    w: usize,
    minus: bool,
    plus: bool,
    space: bool,
    zero: bool,
    prec: Option<usize>,
    hash: bool,
    unsigned: bool,
) -> String {
    let mut digits = if unsigned {
        format!("{}", n as u64)
    } else {
        format!("{}", n.unsigned_abs())
    };
    if let Some(p) = prec {
        while digits.len() < p {
            digits.insert(0, '0');
        }
    }
    if hash && n != 0 && !digits.starts_with('0') {
        digits.insert(0, '0');
    }
    let sign = if unsigned || n >= 0 {
        if plus {
            "+"
        } else if space {
            " "
        } else {
            ""
        }
    } else {
        "-"
    };
    // Zero padding is inserted between the sign and the digits, and is
    // ignored when a precision or left-adjustment is given (POSIX).
    if zero && !minus && prec.is_none() {
        let cur = sign.len() + digits.len();
        if cur < w {
            digits = format!("{}{digits}", "0".repeat(w - cur));
        }
        return format!("{sign}{digits}");
    }
    pad(format!("{sign}{digits}"), w, minus, ' ', false)
}

fn apply_prec_num(digits: String, prec: Option<usize>, hash: bool, spec: char) -> String {
    let mut d = digits;
    if let Some(p) = prec {
        while d.len() < p {
            d.insert(0, '0');
        }
    }
    if hash && d != "0" {
        let prefix = match spec {
            'x' => "0x",
            'X' => "0X",
            'o' => "0",
            _ => "",
        };
        if !d.starts_with('0') || spec == 'x' || spec == 'X' {
            d = format!("{prefix}{d}");
        }
    }
    d
}

fn apply_float_sign(s: String, plus: bool, space: bool) -> String {
    if s.starts_with('-') {
        return s;
    }
    if plus {
        format!("+{s}")
    } else if space {
        format!(" {s}")
    } else {
        s
    }
}

fn format_g(n: f64, p: usize, upper: bool) -> String {
    // %g: shortest of %e/%f with precision p significant digits
    if n == 0.0 {
        return "0".to_string();
    }
    let exp = n.abs().log10().floor() as i32;
    if exp < -4 || exp >= p as i32 {
        let s = format!("{:.*e}", p.saturating_sub(1), n);
        trim_exp_zeros(s, upper)
    } else {
        let decimals = (p as i32 - 1 - exp).max(0) as usize;
        let s = format!("{:.*}", decimals, n);
        trim_float_zeros(s)
    }
}

fn trim_exp_zeros(s: String, upper: bool) -> String {
    if let Some(epos) = s.find(['e', 'E']) {
        let (mant, exp) = s.split_at(epos);
        let mant = trim_float_zeros(mant.to_string());
        let e = if upper { 'E' } else { 'e' };
        format!("{mant}{e}{}", &exp[1..])
    } else {
        s
    }
}

fn trim_float_zeros(s: String) -> String {
    if s.contains('.') {
        let t = s.trim_end_matches('0').trim_end_matches('.');
        t.to_string()
    } else {
        s
    }
}

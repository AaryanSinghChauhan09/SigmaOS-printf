use pretty_assertions::assert_eq;
use sigmaos_printf::run;

fn fmt(format: &str, args: &[&str]) -> (Vec<u8>, Vec<u8>, i32) {
    let owned: Vec<Vec<u8>> = args.iter().map(|a| a.as_bytes().to_vec()).collect();
    run(b"printf", format.as_bytes(), &owned)
}

fn out(format: &str, args: &[&str]) -> Vec<u8> {
    fmt(format, args).0
}

#[test]
fn basic() {
    assert_eq!(out("hello", &[]), b"hello");
    assert_eq!(out("%s %s", &["a", "b"]), b"a b");
    assert_eq!(out("%d", &["42"]), b"42");
    assert_eq!(out("%5d|", &["42"]), b"   42|");
    assert_eq!(out("%-5d|", &["42"]), b"42   |");
    assert_eq!(out("%05d", &["42"]), b"00042");
    assert_eq!(out("%.2f", &["3.14159"]), b"3.14");
    assert_eq!(out("%x", &["255"]), b"ff");
    assert_eq!(out("%X", &["255"]), b"FF");
    assert_eq!(out("%o", &["8"]), b"10");
    assert_eq!(out("%%", &[]), b"%");
    assert_eq!(out("a\\nb", &[]), b"a\nb");
    assert_eq!(out("%c", &["hello"]), b"h");
    assert_eq!(out("%.3s", &["abcdef"]), b"abc");
    assert_eq!(out("%+d", &["5"]), b"+5");
    assert_eq!(out("% d", &["5"]), b" 5");
}

#[test]
fn escapes() {
    assert_eq!(out("\\t", &[]), b"\t");
    assert_eq!(out("\\0101", &[]), b"\x081");
    assert_eq!(out("%b", &["a\\nb"]), b"a\nb");
    assert_eq!(out("\\x41\\u0042\\U00000043", &[]), b"ABC");
    assert_eq!(out("\\cignored", &[]), b"");
}

#[test]
fn ints() {
    assert_eq!(out("%i", &["0x1f"]), b"31");
    assert_eq!(out("%d", &["010"]), b"8");
    assert_eq!(out("%d", &["0b101"]), b"5");
    assert_eq!(out("%u", &["-42"]), b"18446744073709551574");
    assert_eq!(out("%5.3d|", &["7"]), b"  007|");
    assert_eq!(out("%#x %#o", &["255", "8"]), b"0xff 010");
}

#[test]
fn floats() {
    assert_eq!(out("%f", &["1.5"]), b"1.500000");
    assert_eq!(out("%e", &["12345.6789"]), b"1.234568e+04");
    assert_eq!(out("%g", &["0.00001234"]), b"1.234e-05");
    assert_eq!(out("%a", &["1.0"]), b"0x8p-3");
    assert_eq!(out("%.2a", &["3.5"]), b"0xe.00p-2");
    assert_eq!(out("%La", &["1.0"]), b"0x8p-3");
    assert_eq!(out("%f", &["nan"]), b"nan");
    assert_eq!(out("%f", &["inf"]), b"inf");
    assert_eq!(out("%F", &["-inf"]), b"-INF");
}

#[test]
fn reuse_and_missing() {
    // format reused until args exhausted
    assert_eq!(out("%s,", &["a", "b", "c"]), b"a,b,c,");
    // missing args -> 0 / "" / NUL
    assert_eq!(out("[%d][%s][%c]", &[]), b"[0][][\x00]");
}

#[test]
fn errors() {
    let (_, err, code) = fmt("%d", &["xyz"]);
    assert_eq!(code, 1);
    assert!(err.windows(b"numeric".len()).any(|w| w == b"numeric"));
    let (_, _, code) = fmt("%", &[]);
    assert_eq!(code, 1);
    let (_, _, code) = fmt("%b", &["a", "extra"]);
    // %b with width is an error
    let (_, _, code2) = fmt("%5b", &["x"]);
    assert_eq!(code2, 1);
    let _ = code;
}

#[test]
fn quoting() {
    assert_eq!(out("%q", &["a'b"]), b"\"a'b\"");
    assert_eq!(out("%q", &["simple"]), b"simple");
}

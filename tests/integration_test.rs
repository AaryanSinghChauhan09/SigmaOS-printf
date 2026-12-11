use pretty_assertions::assert_eq;
use sigmaos_printf::format;

#[test]
fn basic() {
    assert_eq!(format("hello", &[]), "hello");
    assert_eq!(format("%s %s", &["a".into(), "b".into()]), "a b");
    assert_eq!(format("%d", &["42".into()]), "42");
    assert_eq!(format("%5d|", &["42".into()]), "   42|");
    assert_eq!(format("%-5d|", &["42".into()]), "42   |");
    assert_eq!(format("%05d", &["42".into()]), "00042");
    assert_eq!(format("%.2f", &["3.14159".into()]), "3.14");
    assert_eq!(format("%x", &["255".into()]), "ff");
    assert_eq!(format("%X", &["255".into()]), "FF");
    assert_eq!(format("%o", &["8".into()]), "10");
    assert_eq!(format("%%", &[]), "%");
    assert_eq!(format("a\\nb", &[]), "a\nb");
    assert_eq!(format("%c", &["hello".into()]), "h");
    assert_eq!(format("%s", &["abcdef".into()]), "abcdef");
    assert_eq!(format("%.3s", &["abcdef".into()]), "abc");
    assert_eq!(format("%+d", &["5".into()]), "+5");
    assert_eq!(format("% d", &["5".into()]), " 5");
}

#[test]
fn escapes() {
    assert_eq!(format("\\t", &[]), "\t");
    assert_eq!(format("\\0101", &[]), "A");
    assert_eq!(format("%b", &["a\\nb".into()]), "a\nb");
}

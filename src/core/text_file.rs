//! Reading a text file whatever editor saved it: UTF-8 (with or without a
//! byte order mark), UTF-16 (Notepad's "Unicode") or an old single-byte code
//! page. Nothing here fails: a wrong guess costs a few odd characters in a
//! preset's name, while refusing the file would cost all of it.

/// A file's text, and whether it was plain UTF-8 (what the app writes).
#[derive(Debug, PartialEq)]
pub struct Decoded {
    pub text: String,
    pub utf8: bool,
}

/// Windows-1252's characters for the bytes 0x80 to 0x9f; every other byte is
/// the character of the same number.
const CP1252: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

pub fn decode(bytes: &[u8]) -> Decoded {
    let other = |text| Decoded { text, utf8: false };
    match bytes {
        [0xff, 0xfe, rest @ ..] => return other(utf16(rest, u16::from_le_bytes)),
        [0xfe, 0xff, rest @ ..] => return other(utf16(rest, u16::from_be_bytes)),
        // UTF-16 with no mark: the settings are plain ASCII to start with.
        [a, 0, b, 0, ..] if *a != 0 && *b != 0 => return other(utf16(bytes, u16::from_le_bytes)),
        [0, a, 0, b, ..] if *a != 0 && *b != 0 => return other(utf16(bytes, u16::from_be_bytes)),
        _ => {}
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(t) => Decoded {
            text: t.to_string(),
            utf8: true,
        },
        Err(_) => other(
            bytes
                .iter()
                .map(|&b| match b {
                    0x80..=0x9f => CP1252[usize::from(b - 0x80)],
                    _ => char::from(b),
                })
                .collect(),
        ),
    }
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&c| unit(c)).collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str =
        "# Snowdrift\nstyle = classic\n[preset]\nname = No\u{eb}l \u{201c}2\u{201d}\n";

    #[test]
    fn reads_utf8_with_and_without_a_mark() {
        let plain = decode(TEXT.as_bytes());
        assert_eq!((plain.text.as_str(), plain.utf8), (TEXT, true));
        let marked = decode(&[b"\xef\xbb\xbf", TEXT.as_bytes()].concat());
        assert_eq!((marked.text.as_str(), marked.utf8), (TEXT, true));
    }

    #[test]
    fn reads_utf16_with_and_without_a_mark() {
        let le: Vec<u8> = TEXT.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = TEXT.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let marked_le = [&[0xff, 0xfe], le.as_slice()].concat();
        let marked_be = [&[0xfe, 0xff], be.as_slice()].concat();
        for bytes in [le, be, marked_le, marked_be] {
            let d = decode(&bytes);
            assert_eq!((d.text.as_str(), d.utf8), (TEXT, false));
        }
    }

    #[test]
    fn reads_an_ansi_file() {
        let d = decode(b"name = No\xebl \x932\x94\n");
        assert_eq!(d.text, "name = No\u{eb}l \u{201c}2\u{201d}\n");
        assert!(!d.utf8);
    }

    #[test]
    fn never_fails() {
        for bytes in [&b""[..], b"\xff", b"\xff\xfe", b"\xff\xfea", b"\0\0\0\0"] {
            decode(bytes);
        }
    }
}

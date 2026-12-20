//! ZIP entry names. Entries without the UTF-8 flag are in the creating PC's OEM code page:
//! Explorer's "Compressed (zipped) folder" on Turkish Windows writes CP857, so the `zip` crate's
//! CP437 fallback turns "Şirket" into "×irket". Decode like Explorer does instead.

use std::borrow::Cow;
use std::sync::OnceLock;

/// CP437, the code page the zip crate and rarchive fall back to.
const CP437: u32 = 437;

#[cfg(windows)]
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IDEFAULTCODEPAGE, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
#[cfg(windows)]
use windows::core::PCWSTR;

/// The user locale's traditional OEM code page (857 for tr-TR, 437 for en-US). Deliberately
/// not `GetOEMCP()`: with "Use Unicode UTF-8 for worldwide language support" enabled that is
/// 65001, but old archives were still written in the legacy page.
#[cfg(windows)]
pub fn legacy_oem_codepage() -> u32 {
    static CP: OnceLock<u32> = OnceLock::new();
    *CP.get_or_init(|| {
        let mut buf = [0u16; 8];
        let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IDEFAULTCODEPAGE, Some(&mut buf)) };
        let cp = if n > 1 { String::from_utf16_lossy(&buf[..n as usize - 1]).trim().parse().unwrap_or(437) } else { 437 };
        if cp == 0 || cp == 65001 { 437 } else { cp }
    })
}

#[cfg(windows)]
fn decode_codepage(raw: &[u8], cp: u32) -> Option<String> {
    let n = unsafe { MultiByteToWideChar(cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), raw, None) };
    if n <= 0 {
        return None;
    }
    let mut out = vec![0u16; n as usize];
    let n = unsafe { MultiByteToWideChar(cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), raw, Some(&mut out)) };
    (n > 0).then(|| String::from_utf16_lossy(&out[..n as usize]))
}

/// Off Windows there is no OEM code page setting; take the one Windows would use for the
/// user's language (LC_ALL / LC_CTYPE / LANG, then the macOS preferred languages), since the
/// archives in question were made on Windows PCs of that language.
#[cfg(not(windows))]
pub fn legacy_oem_codepage() -> u32 {
    static CP: OnceLock<u32> = OnceLock::new();
    *CP.get_or_init(|| {
        let lang = ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
            .or_else(apple_language)
            .unwrap_or_default()
            .to_ascii_lowercase();
        oem_codepage_for_language(lang.get(..2).unwrap_or(""))
    })
}

#[cfg(not(windows))]
fn apple_language() -> Option<String> {
    // `defaults read -g AppleLanguages` prints `( "tr-TR", "en-US" )`
    let out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    text.split('"').nth(1).map(str::to_string)
}

/// Windows' default OEM code page per language (LOCALE_IDEFAULTCODEPAGE).
#[cfg(not(windows))]
fn oem_codepage_for_language(lang: &str) -> u32 {
    match lang {
        "tr" => 857,
        "ru" | "uk" | "be" | "bg" | "sr" | "mk" | "kk" | "ky" | "tt" => 866,
        "el" => 737,
        "pl" | "cs" | "sk" | "hu" | "hr" | "sl" | "ro" | "bs" | "sq" => 852,
        "lt" | "lv" | "et" => 775,
        "he" => 862,
        "ar" | "fa" | "ur" => 720,
        "pt" => 850,
        "de" | "fr" | "es" | "it" | "nl" | "da" | "nb" | "nn" | "no" | "sv" | "fi" | "is" | "ca" | "eu" | "gl" => 850,
        "th" => 874,
        "ja" => 932,
        "zh" => 936,
        "ko" => 949,
        "vi" => 1258,
        _ => 437,
    }
}

#[cfg(not(windows))]
fn decode_codepage(raw: &[u8], cp: u32) -> Option<String> {
    let table = oem_cp::code_table::DECODING_TABLE_CP_MAP.get(&(cp as u16))?;
    Some(table.decode_string_lossy(raw))
}

/// Best name for an entry: valid UTF-8 bytes are UTF-8 (flagged or not); anything else is the
/// legacy OEM code page; `fallback` (the zip crate's own decoding) if that fails too.
pub fn entry_name<'a>(raw: &[u8], fallback: Cow<'a, str>) -> Cow<'a, str> {
    if raw.is_ascii() {
        return fallback;
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return Cow::Owned(s.to_string());
    }
    match decode_codepage(raw, legacy_oem_codepage()) {
        Some(s) => Cow::Owned(s),
        None => fallback,
    }
}

/// The best name of an entry our own reader (rarchive) lists: its name already carries what the
/// archive itself proved — the Info-ZIP Unicode Path extra field, kept only when its CRC-32
/// matches the stored name's bytes (ZIP APPNOTE 4.6.9), or the UTF-8 flag. A Shift-JIS name with
/// a Unicode Path field arrives as the right UTF-8 here, and the OEM code page would turn it
/// back into mojibake. So the reader's name stands unless it can only have come from its code
/// page 437 fallback (the stored bytes are not UTF-8, and the name is what 437 makes of them,
/// with the reader's own `\\` → `/` and the trailing `/` of a folder applied): then the user's
/// legacy OEM page decodes better, as [`entry_name`] does for the zip crate's CP437 fallback.
pub fn entry_name_of_reader(raw: &[u8], reader_name: &str, is_dir: bool) -> String {
    let fell_back_to_cp437 = !raw.is_ascii()
        && std::str::from_utf8(raw).is_err()
        && decode_codepage(raw, CP437).is_some_and(|guess| {
            let mut guess = guess.replace('\\', "/");
            if is_dir {
                while guess.ends_with('/') {
                    guess.pop();
                }
            }
            guess == reader_name
        });
    if !fell_back_to_cp437 {
        return reader_name.to_string();
    }
    decode_codepage(raw, legacy_oem_codepage()).unwrap_or_else(|| reader_name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cp857_names() {
        // "Şirket ığüşöç" in CP857
        let raw = [0x9E, b'i', b'r', b'k', b'e', b't', b' ', 0x8D, 0xA7, 0x81, 0x9F, 0x94, 0x87];
        assert_eq!(decode_codepage(&raw, 857).as_deref(), Some("Şirket ığüşöç"));
        if legacy_oem_codepage() == 857 {
            assert_eq!(entry_name(&raw, Cow::Borrowed("?")), "Şirket ığüşöç");
        }
        assert_eq!(entry_name("Şirket".as_bytes(), Cow::Borrowed("?")), "Şirket");
        assert_eq!(entry_name(b"plain.txt", Cow::Borrowed("plain.txt")), "plain.txt");
    }

    /// Issue 4346: a Shift-JIS name that a valid Unicode Path extra field answers — rarchive's
    /// name is the field's UTF-8 — must not be decoded again with the OEM code page, whatever
    /// page that is. (The Shift-JIS bytes of "zipテスト": 83 65 83 58 83 62.)
    #[test]
    fn a_name_the_archive_itself_proved_stands() {
        let raw = b"zip\x83e\x83X\x83b";
        let reader = "zipテスト";
        assert_eq!(entry_name_of_reader(raw, reader, false), reader);
        assert_eq!(entry_name_of_reader(raw, reader, true), reader, "a folder entry too");
        // the same when the stored name is UTF-8 (or ASCII) of something else and the field names it better
        let raw = "20261217ürün".as_bytes();
        assert_eq!(entry_name_of_reader(raw, reader, false), reader);
    }

    /// A name rarchive could only have guessed with its code page 437 fallback is decoded with
    /// the user's legacy OEM page, as the zip crate's fallback is by [`entry_name`].
    #[test]
    fn a_cp437_fallback_is_still_decoded_with_the_oem_page() {
        // "Şirket ığüşöç" in CP857, no Unicode Path field
        let raw = [0x9E, b'i', b'r', b'k', b'e', b't', b' ', 0x8D, 0xA7, 0x81, 0x9F, 0x94, 0x87];
        let reader = decode_codepage(&raw, CP437).unwrap();
        let oem = decode_codepage(&raw, legacy_oem_codepage()).unwrap_or_else(|| reader.clone());
        assert_eq!(entry_name_of_reader(&raw, &reader, false), oem);
        if legacy_oem_codepage() == 857 {
            assert_eq!(entry_name_of_reader(&raw, &reader, false), "Şirket ığüşöç");
        }
        // a folder entry: rarchive pops the trailing '/', the guess has to match that shape first
        let raw = [0x9E, b'i', b'r', b'k', b'e', b't', b'/'];
        let reader = decode_codepage(&raw, CP437).unwrap();
        let reader = reader.trim_end_matches('/').to_string();
        let oem = decode_codepage(&raw, legacy_oem_codepage()).unwrap_or_else(|| reader.clone());
        assert_eq!(entry_name_of_reader(&raw, &reader, true), oem);
        if legacy_oem_codepage() == 857 {
            assert_eq!(entry_name_of_reader(&raw, &reader, true), "Şirket/");
        }
    }
}

#[cfg(test)]
mod live {
    /// `RF_ZIP857=<zip without UTF-8 flag, CP857 names>`: listing must show the Turkish names.
    #[test]
    fn lists_cp857_zip() {
        let Ok(p) = std::env::var("RF_ZIP857") else { return };
        let names: Vec<String> = crate::list(std::path::Path::new(&p)).unwrap().into_iter().map(|e| e.path).collect();
        eprintln!("{names:?}");
        assert!(names.iter().any(|n| n == "Şirket raporu.txt"), "{names:?}");
    }
}

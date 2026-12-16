//! Built-in categories and everyday file-type detection.
//!
//! The category list is data, not a `match`, so a new category or a new file
//! type is one line of data plus its row in the settings. Detection looks at
//! the whole filename first so compound and split archives land in Compressed
//! before the ordinary extension is tried.

use std::path::Path;

/// Every built-in category, in the order the UI shows them.
pub const CATEGORY_NAMES: [&str; 8] = [
    "Documents",
    "Music",
    "Video",
    "Images",
    "Compressed",
    "Programs",
    "Games",
    "Other",
];

/// One group per category: the category name and its lowercase extensions.
/// Ambiguous formats (`.bin`, `.dat`, `.sav`, `.torrent`) are deliberately
/// absent and fall back to "Other".
pub const FILE_TYPES: &[(&str, &[&str])] = &[
    (
        "Documents",
        &[
            "pdf",
            "doc",
            "docx",
            "docm",
            "dot",
            "dotx",
            "dotm",
            "xls",
            "xlsx",
            "xlsm",
            "xlsb",
            "xlt",
            "xltx",
            "xltm",
            "csv",
            "tsv",
            "ppt",
            "pptx",
            "pptm",
            "pps",
            "ppsx",
            "ppsm",
            "pot",
            "potx",
            "potm",
            "odt",
            "ott",
            "ods",
            "ots",
            "odp",
            "otp",
            "odg",
            "odf",
            "rtf",
            "txt",
            "md",
            "markdown",
            "tex",
            "epub",
            "mobi",
            "azw",
            "azw3",
            "kfx",
            "fb2",
            "djvu",
            "djv",
            "cbz",
            "cbr",
            "cb7",
            "cbt",
            "pages",
            "numbers",
            "key",
            "one",
            "onetoc2",
            "onepkg",
            "vsd",
            "vsdx",
            "vssx",
            "vstx",
            "pub",
            "hwp",
            "hwpx",
            "wps",
            "wpd",
            "xps",
            "oxps",
            "ofd",
            "html",
            "htm",
            "mht",
            "mhtml",
            "webarchive",
            "xml",
            "json",
            "yaml",
            "yml",
            "log",
            "nfo",
        ],
    ),
    (
        "Music",
        &[
            "mp3", "m4a", "m4b", "m4r", "m4p", "aac", "flac", "wav", "wma", "ogg", "oga", "opus",
            "aiff", "aif", "aifc", "alac", "ape", "wv", "mka", "mid", "midi", "amr", "3ga", "au",
            "caf", "dsf", "dff", "aax", "aa", "ra", "ram", "m3u", "pls", "cue", "lrc",
        ],
    ),
    (
        "Video",
        &[
            "mp4", "m4v", "mkv", "webm", "avi", "mov", "qt", "wmv", "asf", "flv", "f4v", "mpg",
            "mpeg", "mpe", "m1v", "m2v", "m2ts", "mts", "ts", "vob", "ogv", "3gp", "3g2", "3gpp",
            "3gpp2", "divx", "rm", "rmvb", "mxf", "dv", "h264", "h265", "hevc", "swf", "dvr-ms",
            "wtv", "amv", "srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "sbv",
        ],
    ),
    (
        "Images",
        &[
            "jpg", "jpeg", "jpe", "jfif", "jif", "png", "apng", "gif", "webp", "avif", "bmp",
            "dib", "tif", "tiff", "ico", "cur", "svg", "svgz", "heic", "heif", "jxl", "jp2", "j2k",
            "jpx", "raw", "cr2", "cr3", "crw", "nef", "nrf", "arw", "srf", "sr2", "dng", "orf",
            "rw2", "raf", "pef", "r3d", "3fr", "fff", "iiq", "k25", "kdc", "mef", "mos", "mrw",
            "x3f", "tga", "exr", "hdr", "psd", "psb", "xcf", "ai", "eps", "cdr", "sketch", "fig",
            "xd", "dds",
        ],
    ),
    (
        "Compressed",
        &[
            "zip", "zipx", "rar", "7z", "tar", "gz", "gzip", "tgz", "bz2", "bzip2", "tbz", "tbz2",
            "xz", "txz", "zst", "zstd", "tzst", "lz", "lzma", "lz4", "z", "cab", "arj", "ace",
            "lha", "lzh", "sit", "sitx", "cpio", "wim", "swm", "esd",
        ],
    ),
    (
        "Programs",
        &[
            "exe",
            "msi",
            "msix",
            "msixbundle",
            "appx",
            "appxbundle",
            "appinstaller",
            "apk",
            "xapk",
            "apks",
            "aab",
            "ipa",
            "dmg",
            "pkg",
            "mpkg",
            "deb",
            "rpm",
            "appimage",
            "flatpak",
            "snap",
            "jar",
            "war",
            "ear",
            "crx",
            "xpi",
            "bat",
            "cmd",
            "ps1",
            "sh",
            "bash",
            "com",
            "scr",
            "cpl",
            "msu",
            "iso",
            "img",
            "nrg",
            "mdf",
            "mds",
            "ccd",
        ],
    ),
    (
        "Games",
        &[
            "nes",
            "sfc",
            "smc",
            "gb",
            "gbc",
            "gba",
            "nds",
            "dsi",
            "3ds",
            "cia",
            "cci",
            "cxi",
            "n64",
            "z64",
            "v64",
            "gcm",
            "rvz",
            "wbfs",
            "wad",
            "nsp",
            "xci",
            "smd",
            "gen",
            "32x",
            "gg",
            "pbp",
            "cso",
            "chd",
            "gdi",
            "cdi",
            "xbe",
            "xex",
            "rom",
            "pak",
            "pk3",
            "pk4",
            "vpk",
            "bsp",
            "esp",
            "esm",
            "esl",
            "bsa",
            "ba2",
            "obb",
            "mcworld",
            "mcpack",
            "mcaddon",
            "mctemplate",
            "mcstructure",
            "schematic",
            "litematic",
            "nbt",
            "ts4script",
            "sims3pack",
            "rbxl",
            "rbxlx",
            "rbxm",
            "unitypackage",
        ],
    ),
];

/// Compound archive tails recognised before the single-extension lookup.
const COMPOUND_TAILS: [&str; 7] = [
    ".tar.gz",
    ".tar.bz2",
    ".tar.xz",
    ".tar.zst",
    ".tar.lz",
    ".tar.lzma",
    ".tar.z",
];

/// Pick a category from a filename. Unknown extensions fall back to "Other".
pub fn detect(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();

    if COMPOUND_TAILS.iter().any(|tail| lower.ends_with(tail)) {
        return "Compressed";
    }

    let extension = Path::new(&lower)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();

    // Known extensions win, so `game.z64` stays a Games ROM rather than
    // being read as a `.z64` split volume.
    for (category, extensions) in FILE_TYPES {
        if extensions.contains(&extension) {
            return category;
        }
    }

    // Split archives: `movie.7z.001`, `parts.zip.001`, `parts.rar.001`.
    if extension.len() == 3
        && extension.bytes().all(|byte| byte.is_ascii_digit())
        && (lower.contains(".7z.") || lower.contains(".zip.") || lower.contains(".rar."))
    {
        return "Compressed";
    }

    // Multi-part volumes: `parts.r00`..`parts.r99`, `parts.z01`..`parts.z99`.
    if is_volume_tail(extension) {
        return "Compressed";
    }

    "Other"
}

/// True for `.r00`-style and `.z01`-style volume tails.
fn is_volume_tail(extension: &str) -> bool {
    let bytes = extension.as_bytes();
    if bytes.len() != 3 {
        return false;
    }
    let numbered =
        |first: u8| bytes[0] == first && bytes[1].is_ascii_digit() && bytes[2].is_ascii_digit();
    numbered(b'r') || numbered(b'z')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn every_group_is_a_builtin_category_and_games_exists() {
        for (category, extensions) in FILE_TYPES {
            assert!(
                CATEGORY_NAMES.contains(category),
                "{category} is not a built-in category"
            );
            assert!(!extensions.is_empty(), "{category} has no extensions");
        }
        assert!(CATEGORY_NAMES.contains(&"Games"));
    }

    #[test]
    fn no_extension_appears_in_two_groups() {
        let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
        for (category, extensions) in FILE_TYPES {
            for extension in *extensions {
                let previous = seen.insert(extension, category);
                assert!(
                    previous.is_none(),
                    "{extension} is in both {} and {category}",
                    previous.unwrap_or_default()
                );
            }
        }
    }

    #[test]
    fn representative_files_land_in_their_category() {
        assert_eq!(detect("film.mkv"), "Video");
        assert_eq!(detect("song.flac"), "Music");
        assert_eq!(detect("note.pdf"), "Documents");
        assert_eq!(detect("photo.jpg"), "Images");
        assert_eq!(detect("archive.7z"), "Compressed");
        assert_eq!(detect("app.exe"), "Programs");
        assert_eq!(detect("pokemon.gba"), "Games");
        assert_eq!(detect("blob.xyz"), "Other");
    }

    #[test]
    fn ambiguous_formats_go_where_the_spec_says() {
        assert_eq!(detect("game.exe"), "Programs");
        assert_eq!(detect("game.z64"), "Games");
        assert_eq!(detect("game.zip"), "Compressed");
        assert_eq!(detect("game.iso"), "Programs");
        assert_eq!(detect("mod.jar"), "Programs");
        assert_eq!(detect("game.apk"), "Programs");
        assert_eq!(detect("comic.cbz"), "Documents");
        assert_eq!(detect("movie.srt"), "Video");
        assert_eq!(detect("save.dat"), "Other");
        assert_eq!(detect("save.sav"), "Other");
        assert_eq!(detect("movie.torrent"), "Other");
    }

    #[test]
    fn detection_ignores_case() {
        assert_eq!(detect("FILM.MKV"), "Video");
        assert_eq!(detect("Photo.JPG"), "Images");
    }

    #[test]
    fn compound_and_split_archives_are_compressed() {
        assert_eq!(detect("backup.tar.gz"), "Compressed");
        assert_eq!(detect("movie.7z.001"), "Compressed");
        assert_eq!(detect("parts.r00"), "Compressed");
        assert_eq!(detect("parts.z01"), "Compressed");
        assert_eq!(detect("notes.001"), "Other");
    }

    #[test]
    fn one_extension_from_each_group_maps_back_to_it() {
        for (category, extensions) in FILE_TYPES {
            let sample = format!("sample.{}", extensions[0]);
            assert_eq!(detect(&sample), *category, "{sample} should be {category}");
        }
    }
}

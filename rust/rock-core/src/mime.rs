//! `URLConnection.guessContentTypeFromName` (JDK 21).
//!
//! In a default JVM only the built-in `sun/net/www/content-types.properties` feeds it: the one
//! override is the `content.types.user.table` system property (a file replacing the table), or a
//! program calling `URLConnection.setFileNameMap`. `~/.mime.types`, `/etc/mime.types` and mailcap
//! files are not read. `URLConnection.guessContentTypeFromStream(new FileInputStream(f))` is always
//! null (a `FileInputStream` does not support mark), so it has no port.

/// Extension (without the dot) to type, as JDK 21 resolves `"f." + ext`; sorted for binary search.
/// Generated from the JDK's content-types.properties, each row checked by calling the JDK.
static TABLE: &[(&str, &str)] = &[
    ("7z", "application/x-7z-compressed"),
    ("a", "application/octet-stream"),
    ("aac", "audio/aac"),
    ("adoc", "text/plain"),
    ("ai", "application/postscript"),
    ("aif", "audio/x-aiff"),
    ("aifc", "audio/x-aiff"),
    ("aiff", "audio/x-aiff"),
    ("arc", "application/octet-stream"),
    ("au", "audio/basic"),
    ("avi", "application/x-troff-msvideo"),
    ("bcpio", "application/x-bcpio"),
    ("bin", "application/octet-stream"),
    ("bmp", "image/bmp"),
    ("bz2", "application/bz2"),
    ("c", "text/plain"),
    ("c++", "text/plain"),
    ("cc", "text/plain"),
    ("cdf", "application/x-netcdf"),
    ("cpio", "application/x-cpio"),
    ("css", "text/css"),
    ("csv", "text/csv"),
    ("doc", "application/msword"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    ("dump", "application/octet-stream"),
    ("dvi", "application/x-dvi"),
    ("el", "text/plain"),
    ("eps", "application/postscript"),
    ("etx", "text/x-setext"),
    ("exe", "application/octet-stream"),
    ("flac", "audio/flac"),
    ("fpix", "image/vnd.fpx"),
    ("fpx", "image/vnd.fpx"),
    ("gif", "image/gif"),
    ("gtar", "application/x-gtar"),
    ("gz", "application/gzip"),
    ("h", "text/plain"),
    ("hdf", "application/x-hdf"),
    ("hqx", "application/octet-stream"),
    ("htm", "text/html"),
    ("html", "text/html"),
    ("ief", "image/ief"),
    ("jar", "application/java-archive"),
    ("java", "text/plain"),
    ("jfif", "image/jpeg"),
    ("jfif-tbnl", "image/jpeg"),
    ("jpe", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"),
    ("js", "text/javascript"),
    ("json", "application/json"),
    ("latex", "application/x-latex"),
    ("m4a", "audio/mp4"),
    ("m4v", "video/mp4"),
    ("man", "application/x-troff-man"),
    ("markdown", "text/markdown"),
    ("md", "text/markdown"),
    ("me", "application/x-troff-me"),
    ("mime", "message/rfc822"),
    ("mov", "video/quicktime"),
    ("movie", "video/x-sgi-movie"),
    ("mp2", "audio/mpeg"),
    ("mp3", "audio/mpeg"),
    ("mp4", "video/mp4"),
    ("mpe", "video/mpeg"),
    ("mpeg", "video/mpeg"),
    ("mpg", "video/mpeg"),
    ("ms", "application/x-troff-ms"),
    ("mv", "video/x-sgi-movie"),
    ("nc", "application/x-netcdf"),
    ("o", "application/octet-stream"),
    ("oda", "application/oda"),
    ("odp", "application/vnd.oasis.opendocument.presentation"),
    ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
    ("odt", "application/vnd.oasis.opendocument.text"),
    ("oga", "audio/ogg"),
    ("ogg", "audio/ogg"),
    ("ogv", "video/ogg"),
    ("opus", "audio/ogg"),
    ("pbm", "image/x-portable-bitmap"),
    ("pdf", "application/pdf"),
    ("pgm", "image/x-portable-graymap"),
    ("php", "text/plain"),
    ("pl", "text/plain"),
    ("png", "image/png"),
    ("pnm", "image/x-portable-anymap"),
    ("ppm", "image/x-portable-pixmap"),
    ("ppt", "application/vnd.ms-powerpoint"),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("ps", "application/postscript"),
    ("py", "text/plain"),
    ("qt", "video/quicktime"),
    ("rar", "application/vnd.rar"),
    ("ras", "image/x-cmu-rast"),
    ("rgb", "image/x-rgb"),
    ("roff", "application/x-troff"),
    ("rtf", "application/rtf"),
    ("saveme", "application/octet-stream"),
    ("sh", "application/x-shar"),
    ("shar", "application/x-shar"),
    ("snd", "audio/basic"),
    ("spx", "audio/ogg"),
    ("src", "application/x-wais-source"),
    ("sv4cpio", "application/x-sv4cpio"),
    ("sv4crc", "application/x-sv4crc"),
    ("svg", "image/svg+xml"),
    ("svgz", "image/svg+xml"),
    ("t", "application/x-troff"),
    ("tar", "application/x-tar"),
    ("tex", "application/x-tex"),
    ("texi", "application/x-texinfo"),
    ("texinfo", "application/x-texinfo"),
    ("text", "text/plain"),
    ("tif", "image/tiff"),
    ("tiff", "image/tiff"),
    ("tr", "application/x-troff"),
    ("tsv", "text/tab-separated-values"),
    ("txt", "text/plain"),
    ("ustar", "application/x-ustar"),
    ("wasm", "application/wasm"),
    ("wav", "audio/x-wav"),
    ("webm", "video/webm"),
    ("webp", "image/webp"),
    ("wsrc", "application/x-wais-source"),
    ("xbm", "image/x-xbitmap"),
    ("xls", "application/vnd.ms-excel"),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    ("xml", "application/xml"),
    ("xpm", "image/x-xbitmap"),
    ("xwd", "image/x-xwindowdump"),
    ("z", "application/octet-stream"),
    ("zip", "application/zip"),
];

/// `MimeTable.findViaFileExtension`: the extension starts at the last '.', unless a '/' or '?'
/// comes later; lowercased (`Locale.ROOT`: only ASCII and the Kelvin sign can reach a key).
fn by_extension(name: &str) -> Option<&'static str> {
    let i = name.rfind(['.', '/', '?'])?;
    let ext = name[i..].strip_prefix('.')?.to_lowercase();
    TABLE
        .binary_search_by(|(e, _)| (*e).cmp(&ext))
        .ok()
        .map(|k| TABLE[k].1)
}

/// `URLConnection.guessContentTypeFromName(name)`: first without the part after the last '#'
/// (when '#' is not the first char), then with the whole name.
pub fn guess_content_type_from_name(name: &str) -> Option<String> {
    let without_fragment = name.rfind('#').filter(|&i| i > 0).map(|i| &name[..i]);
    without_fragment
        .and_then(by_extension)
        .or_else(|| by_extension(name))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_like_jdk21() {
        let g = guess_content_type_from_name;
        assert_eq!(g("a.CSV").as_deref(), Some("text/csv"));
        assert_eq!(g("report.tar.gz").as_deref(), Some("application/gzip"));
        assert_eq!(g("x.json#frag.zip").as_deref(), Some("application/json"));
        assert_eq!(g("x.nope#frag.zip").as_deref(), Some("application/zip"));
        assert_eq!(g("#x.zip").as_deref(), Some("application/zip"));
        assert_eq!(g("dir.zip/file"), None);
        assert_eq!(g("f.zip?x"), None);
        assert_eq!(g("f?x.zip").as_deref(), Some("application/zip"));
        assert_eq!(g("f.c++").as_deref(), Some("text/plain"));
        assert_eq!(g("f.MAR\u{212a}DOWN").as_deref(), Some("text/markdown"));
        assert_eq!(g("f.zip."), None);
        assert_eq!(g(""), None);
        assert_eq!(g(".r"), None);
        assert!(TABLE.windows(2).all(|w| w[0].0 < w[1].0));
    }
}

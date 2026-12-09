//! Windows paths in tests, written for the platform that runs them.

/// Outside Windows, a drive such as `C:\\` becomes the root `/`, and each
/// backslash becomes a slash.
pub fn native_path(text: &str) -> String {
    if cfg!(windows) {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let has_drive = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    let rest = if has_drive { &text[2..] } else { text };
    rest.replace('\\', "/")
}

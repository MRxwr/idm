//! Server-supplied filenames are untrusted input. Everything goes through `sanitize`.
use percent_encoding::percent_decode_str;

const MAX_BYTES: usize = 180;
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Turns any string into a single safe path component.
pub fn sanitize(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let mut s = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() || s == "." || s == ".." {
        return "download".into();
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    if s.len() > MAX_BYTES {
        let ext = match s.rfind('.') {
            Some(i) if s.len() - i <= 16 => s[i..].to_string(),
            _ => String::new(),
        };
        let mut cut = MAX_BYTES - ext.len();
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s = format!("{}{}", &s[..cut], ext);
    }
    s
}

/// Extracts a filename from a Content-Disposition header value.
pub fn from_content_disposition(value: &str) -> Option<String> {
    let mut plain = None;
    for part in split_params(value) {
        let Some((key, val)) = part.split_once('=') else {
            continue;
        };
        let val = val.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let mut it = val.splitn(3, '\'');
                let (charset, _, enc) = (it.next()?, it.next(), it.next());
                if let (true, Some(enc)) = (charset.eq_ignore_ascii_case("utf-8"), enc) {
                    return Some(percent_decode_str(enc).decode_utf8_lossy().into_owned());
                }
            }
            "filename" => plain = Some(val.trim_matches('"').to_string()),
            _ => {}
        }
    }
    plain
}

/// Splits on `;` outside quotes.
fn split_params(v: &str) -> Vec<&str> {
    let (mut out, mut start, mut quoted) = (Vec::new(), 0, false);
    for (i, c) in v.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                out.push(&v[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&v[start..]);
    out
}

/// Filename from the last URL path segment.
pub fn from_url(u: &url::Url) -> String {
    let seg = u
        .path_segments()
        .and_then(|mut s| s.next_back())
        .unwrap_or("");
    sanitize(&percent_decode_str(seg).decode_utf8_lossy())
}

/// `file.tar` -> `file (2).tar`
pub fn numbered(name: &str, n: u32) -> String {
    if n == 0 {
        return name.to_string();
    }
    match name.rfind('.') {
        Some(i) if i > 0 => format!("{} ({n}){}", &name[..i], &name[i..]),
        _ => format!("{name} ({n})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocks_traversal_and_reserved_names() {
        assert_eq!(sanitize("../../etc/passwd"), "passwd");
        assert_eq!(sanitize("..\\..\\evil.exe"), "evil.exe");
        assert_eq!(sanitize(".."), "download");
        assert_eq!(sanitize("con.txt"), "_con.txt");
        assert_eq!(sanitize("a:b?.txt. "), "a_b_.txt");
        assert!(sanitize(&"é".repeat(300)).len() <= MAX_BYTES);
    }
    #[test]
    fn content_disposition() {
        let v = "attachment; filename=\"a;b.zip\"";
        assert_eq!(from_content_disposition(v).unwrap(), "a;b.zip");
        let v = "attachment; filename=x; filename*=UTF-8''%D9%85%D9%84%D9%81.pdf";
        assert_eq!(from_content_disposition(v).unwrap(), "ملف.pdf");
    }
    #[test]
    fn numbering() {
        assert_eq!(numbered("a.zip", 2), "a (2).zip");
        assert_eq!(numbered(".env", 1), ".env (1)");
    }
}

/// Returns a URL that is safe to show in messages: no credentials, query or fragment.
pub fn url_for_log(u: &url::Url) -> String {
    let mut u = u.clone();
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.set_query(None);
    u.set_fragment(None);
    u.to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips_secrets() {
        let u = url::Url::parse("https://user:pw@example.com/f.zip?token=abc#x").unwrap();
        assert_eq!(super::url_for_log(&u), "https://example.com/f.zip");
    }
}

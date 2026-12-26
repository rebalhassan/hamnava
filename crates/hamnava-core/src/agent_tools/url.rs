//! Validate links again at the actuator boundary.
pub(crate) trait UrlOpener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), String>;
}
pub(crate) struct SystemUrlOpener;
impl UrlOpener for SystemUrlOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        open::that_detached(url).map_err(|error| error.to_string())
    }
}
pub(crate) fn open_url(opener: &dyn UrlOpener, value: &str) -> Result<String, String> {
    let url = url::Url::parse(value).map_err(|_| "invalid web link")?;
    if !matches!(url.scheme(), "http" | "https") || value.chars().count() > 2048 {
        return Err("only http and https links can be opened".into());
    }
    opener.open(url.as_str())?;
    Ok("opened link".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Refuse;
    impl UrlOpener for Refuse {
        fn open(&self, _: &str) -> Result<(), String> {
            panic!("invalid URL reached opener")
        }
    }
    #[test]
    fn non_web_urls_never_reach_the_system_opener() {
        assert!(open_url(&Refuse, "file:///secret").is_err());
        assert!(open_url(&Refuse, "javascript:alert(1)").is_err());
    }
}

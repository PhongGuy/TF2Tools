//! The web pages the app sends a player to for help.

/// GitHub's new-issue chooser, where a player reports a problem.
pub const REPORT_PROBLEM_URL: &str = "https://github.com/PhongGuy/TF2Tools/issues/new/choose";

/// The README, the app's help page.
pub const HELP_URL: &str = "https://github.com/PhongGuy/TF2Tools#readme";

/// mastercomfig's own documentation, linked from the Graphics status row.
pub const MASTERCOMFIG_DOCS_URL: &str = "https://docs.mastercomfig.com/";

/// `url` when it is an `https://` page on a named host, else `None`. Store data passes through
/// here before it reaches the system opener, which on Windows would also run a file, a share
/// or a search; no userinfo, backslash, whitespace or control character gets through.
pub fn web_page(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = authority
        .split_once(':')
        .map_or(authority, |(host, _)| host);
    let clean = !url.contains(|c: char| c == '\\' || c.is_whitespace() || c.is_control());
    (clean && !authority.contains('@') && !host.is_empty()).then_some(url)
}

/// GameBanana's own page for mod `id`: `profile_url` when it is on gamebanana.com over HTTPS,
/// else the page built from the id, so a listing can never send the player elsewhere.
pub fn gamebanana_page(profile_url: &str, id: tf2tools_core::GbId) -> String {
    if let Some(page) = web_page(profile_url).filter(|u| u.starts_with("https://gamebanana.com/")) {
        page.to_owned()
    } else {
        format!("https://gamebanana.com/mods/{}", id.get())
    }
}

#[cfg(test)]
mod tests {
    use super::{gamebanana_page, web_page};
    use tf2tools_core::GbId;

    #[test]
    fn only_an_https_page_on_a_named_host_is_opened() {
        for page in [
            "https://github.com/a/b",
            "https://discord.gg/hTdtK9vBhE",
            "https://example.com",
            "https://example.com:8443/a?b=c#d",
        ] {
            assert_eq!(web_page(page), Some(page));
        }
        for other in [
            "",
            "file:///C:/x.exe",
            r"\\host\share\x.exe",
            "search-ms:query=x",
            "http://example.com",
            "javascript:alert(1)",
            "https://user@evil",
            r"https://x@\\host\x.exe",
            "https:///x",
            "https://",
            "https://:443/x",
            r"https://example.com\x",
            "https://exa mple.com",
            "https://example.com/a b",
            "https://example.com/\nx",
            "https://example.com/\tx",
            " https://example.com",
            "HTTPS://example.com",
        ] {
            assert_eq!(web_page(other), None, "{other:?}");
        }
    }

    #[test]
    fn only_a_gamebanana_profile_url_is_opened_as_given() {
        let id = GbId::new(8);
        let own = "https://gamebanana.com/mods/8";
        assert_eq!(gamebanana_page(own, id), own);
        for other in [
            "",
            "http://gamebanana.com/mods/8",
            "https://gamebanana.com.evil.example/mods/8",
            "https://evil.example/?https://gamebanana.com/",
            "javascript:alert(1)",
            r"https://gamebanana.com/mods/8\\x",
        ] {
            assert_eq!(gamebanana_page(other, id), own, "{other}");
        }
    }
}

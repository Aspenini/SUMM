//! Install-rule pattern matching.

/// Matches an asset-relative `path` against a rule pattern, case-insensitively.
///
/// * `a/b/c` matches exactly that path.
/// * `**/b/c` matches any path whose trailing components are `b/c`.
pub fn rule_matches(pattern: &str, path: &str) -> bool {
    let pat: Vec<String> = pattern.split('/').filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()).collect();
    let comps: Vec<String> = path.split('/').filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()).collect();
    match pat.first().map(String::as_str) {
        Some("**") => {
            let tail = &pat[1..];
            comps.len() >= tail.len() && comps[comps.len() - tail.len()..] == *tail
        }
        _ => pat == comps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_suffix_patterns() {
        assert!(rule_matches("**/exefs/subsdk9", "exefs/subsdk9"));
        assert!(rule_matches("**/exefs/subsdk9", "atmosphere/contents/01006a800016e000/EXEFS/subsdk9"));
        assert!(!rule_matches("**/exefs/subsdk9", "exefs/subsdk8"));
        assert!(rule_matches("libsmashline_plugin.nro", "libsmashline_plugin.nro"));
        assert!(!rule_matches("libsmashline_plugin.nro", "x/libsmashline_plugin.nro"));
    }
}

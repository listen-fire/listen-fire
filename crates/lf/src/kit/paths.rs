//! How the kit matches a request's path against the paths a module names: whole segments only.

/// Whether `path` ends with `suffix` where a segment begins: `/xv1` does not end with `/v1`.
pub fn ends_at_segment(path: &str, suffix: &str) -> bool {
    let (path, suffix) = (path.trim_end_matches('/'), suffix.trim_end_matches('/'));
    path.strip_suffix(suffix).is_some_and(|rest| suffix.starts_with('/') || rest.is_empty() || rest.ends_with('/'))
}

/// `path` without `prefix`, when the prefix ends where a segment ends; `/` when nothing is left.
pub fn segment_prefix_removed<'p>(path: &'p str, prefix: &str) -> Option<&'p str> {
    let prefix = prefix.trim_end_matches('/');
    match path.strip_prefix(prefix)? {
        "" => Some("/"),
        rest if rest.starts_with('/') => Some(rest),
        _ => None,
    }
}

/// Whether `path` is one of the sign in paths in `skip`. An empty entry would end every path, so it names nothing.
pub fn is_sign_in(path: &str, skip: &[String]) -> bool {
    skip.iter().any(|sign_in| !sign_in.trim_end_matches('/').is_empty() && ends_at_segment(path, sign_in))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_ends_with_another_only_at_a_segment() {
        assert!(ends_at_segment("/v1/oauth/token", "token"));
        assert!(ends_at_segment("/v1/oauth/token/", "/oauth/token"));
        assert!(!ends_at_segment("/v1/mytoken", "token"));
        assert!(!ends_at_segment("/xv1", "/v1"));
    }

    #[test]
    fn a_prefix_comes_off_only_at_a_segment() {
        assert_eq!(segment_prefix_removed("/fake/v1/a", "/fake"), Some("/v1/a"));
        assert_eq!(segment_prefix_removed("/fake", "/fake/"), Some("/"));
        assert_eq!(segment_prefix_removed("/fakeish/a", "/fake"), None);
    }

    #[test]
    fn a_sign_in_path_matches_whole_segments_and_an_empty_one_matches_nothing() {
        let skip = vec!["token".to_string(), String::new(), "/".to_string()];
        assert!(is_sign_in("/oauth/token", &skip));
        assert!(!is_sign_in("/v1/mytoken", &skip));
        assert!(!is_sign_in("/v1/things", &skip));
    }
}

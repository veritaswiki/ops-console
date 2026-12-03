use regex::Regex;
use std::sync::LazyLock;

static PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(r"(?i)(Bearer\s+)[A-Za-z0-9._\-~+/]+=*").unwrap(),
            "${1}[REDACTED]",
        ),
        (
            Regex::new(r#"(?i)((?:api[_-]?key|token|secret|password|passwd|auth)\s*[:=]\s*)([^\s,;'"`]+)"#).unwrap(),
            "${1}[REDACTED]",
        ),
        (
            Regex::new(r"\b(?:ghp|gho|github_pat|sk|ops|tskey)_[A-Za-z0-9_\-]{12,}\b").unwrap(),
            "[REDACTED_TOKEN]",
        ),
        (
            Regex::new(r"-----BEGIN [A-Z0-9 ]+ PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]+ PRIVATE KEY-----").unwrap(),
            "[REDACTED_PRIVATE_KEY]",
        ),
    ]
});

pub fn redact_text(input: &str) -> String {
    let mut out = input.to_string();
    for (re, repl) in PATTERNS.iter() {
        out = re.replace_all(&out, *repl).into_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_bearer_tokens_and_keys() {
        let raw = "Authorization: Bearer dummy_token_value api_key=dummy_key_999 ops_1234567890abcdef";
        let clean = redact_text(raw);
        assert!(!clean.contains("dummy_token_value"));
        assert!(!clean.contains("dummy_key_999"));
        assert!(!clean.contains("ops_1234567890abcdef"));
        assert!(clean.contains("Bearer [REDACTED]"));
        assert!(clean.contains("api_key=[REDACTED]"));
        assert!(clean.contains("[REDACTED_TOKEN]"));
    }
}

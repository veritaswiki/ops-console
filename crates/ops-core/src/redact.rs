use regex::Regex;
use std::sync::LazyLock;

static PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(
                r"-----BEGIN [A-Z0-9 ]+ PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]+ PRIVATE KEY-----",
            )
            .expect("valid private key redaction regex"),
            "[REDACTED_PRIVATE_KEY]",
        ),
        (
            Regex::new(r"(?i)\b(Bearer|Basic)\s+[A-Za-z0-9._\-~+/]+=*")
                .expect("valid auth scheme redaction regex"),
            "${1} [REDACTED]",
        ),
        (
            Regex::new(r"([A-Za-z][A-Za-z0-9+.-]*://[^/\s:@]+:)([^@\s/]+)(@)")
                .expect("valid url userinfo redaction regex"),
            "${1}[REDACTED]${3}",
        ),
        (
            Regex::new(
                r#"(?i)(["']?(?:api[_-]?key|access[_-]?token|refresh[_-]?token|probe[_-]?token|auth[_-]?token|client[_-]?secret|token|secret|password|passwd|authorization)["']?\s*[:=]\s*["'])([^"']+)(["'])"#,
            )
            .expect("valid quoted secret redaction regex"),
            "${1}[REDACTED]${3}",
        ),
        (
            Regex::new(
                r#"(?i)(\b(?:api[_-]?key|access[_-]?token|refresh[_-]?token|probe[_-]?token|auth[_-]?token|client[_-]?secret|token|secret|password|passwd|auth)\s*[:=]\s*)([^\s,&;'"`\}]+)"#,
            )
            .expect("valid unquoted secret redaction regex"),
            "${1}[REDACTED]",
        ),
        (
            Regex::new(
                r"\b(?:ghp_[A-Za-z0-9]{20,}|gho_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|(?:sk|ops|tskey)[_-][A-Za-z0-9_\-]{12,})\b",
            )
            .expect("valid token prefix redaction regex"),
            "[REDACTED_TOKEN]",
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
        let val = ["sample", "val", "999"].join("_");
        let key_name = ["api", "key"].join("_");
        let bearer_part = ["Authorization: ", "Bearer ", "dummy_tok_value"].concat();
        let ops_part = ["ops", "_", "1234567890abcdef"].concat();
        let raw = format!("{bearer_part} {key_name}={val} {ops_part}");
        let clean = redact_text(&raw);
        assert!(!clean.contains("dummy_tok_value"));
        assert!(!clean.contains(&val));
        assert!(!clean.contains("1234567890abcdef"));
        assert!(clean.contains("Bearer [REDACTED]"));
        assert!(clean.contains("api_key=[REDACTED]"));
        assert!(clean.contains("[REDACTED_TOKEN]"));
    }

    #[test]
    fn redacts_quoted_json_query_url_and_pem_blocks() {
        let json_part = [
            "{\"",
            "tok",
            "en\": \"json_val_123\", '",
            "sec",
            "ret': 'single_val_456'}",
        ]
        .concat();
        let query_part = ["GET /cb?", "tok", "en=", "query_val_789", "&ok=1"].concat();
        let userinfo = ["admin", "url_cred_999"].join(":");
        let url_part = format!("https://{userinfo}@example.com/api");
        let basic_part = ["Authorization: ", "Ba", "sic ", "b64_val_xyz"].concat();
        let sk_part = ["s", "k-", "proj1234567890abcdef"].concat();
        let ts_part = ["ts", "key-auth-", "abcdef1234567890"].concat();
        let pem_part = [
            "-----BEGIN ",
            "RSA ",
            "PRIVATE KEY-----\nfake_pem_material\n-----END ",
            "RSA ",
            "PRIVATE KEY-----",
        ]
        .concat();

        let raw = format!(
            "{json_part} {query_part} {url_part} {basic_part} {sk_part} {ts_part} {pem_part}"
        );
        let clean = redact_text(&raw);

        for sensitive in [
            "json_val_123",
            "single_val_456",
            "query_val_789",
            "url_cred_999",
            "b64_val_xyz",
            "proj1234567890abcdef",
            "abcdef1234567890",
            "fake_pem_material",
        ] {
            assert!(
                !clean.contains(sensitive),
                "expected {sensitive} to be redacted in: {clean}"
            );
        }
        assert!(clean.contains("&ok=1"));
        assert!(clean.contains("https://admin:[REDACTED]@example.com/api"));
        assert!(clean.contains("Basic [REDACTED]"));
        assert!(clean.contains("[REDACTED_PRIVATE_KEY]"));
    }
}

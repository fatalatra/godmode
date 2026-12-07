use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

static PRIVATE_KEY_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----")
        .expect("private key redaction regex")
});
static GITHUB_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:github_pat|ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9_]{20,}")
        .expect("GitHub token redaction regex")
});
static SLACK_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"xox[baprs]-[A-Za-z0-9-]{10,}").expect("Slack token redaction regex")
});
static API_STYLE_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"sk-[A-Za-z0-9_-]{20,}").expect("API token redaction regex"));
static AWS_ACCESS_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b").expect("AWS key redaction regex")
});
static BEARER_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(bearer\s+)([A-Za-z0-9._~+/=-]{20,})").expect("bearer token redaction regex")
});
static GENERIC_SECRET_ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(api[_-]?key|access[_-]?token|auth[_-]?token|secret|password)(\s*[=:]\s*)(["']?)([^\s"',;]{12,})"#,
    )
    .expect("generic secret redaction regex")
});

static PRIVATE_KEY_BLOCK_BYTES: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(
        r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
    )
    .expect("private key byte redaction regex")
});
static GITHUB_TOKEN_BYTES: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"(?:github_pat|ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9_]{20,}")
        .expect("GitHub token byte redaction regex")
});
static SLACK_TOKEN_BYTES: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"xox[baprs]-[A-Za-z0-9-]{10,}")
        .expect("Slack token byte redaction regex")
});
static API_STYLE_TOKEN_BYTES: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"sk-[A-Za-z0-9_-]{20,}").expect("API token byte redaction regex")
});
static AWS_ACCESS_KEY_BYTES: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b")
        .expect("AWS key byte redaction regex")
});
static BEARER_TOKEN_BYTES: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"(?i)(bearer\s+)([A-Za-z0-9._~+/=-]{20,})")
        .expect("bearer token byte redaction regex")
});
static GENERIC_SECRET_ASSIGNMENT_BYTES: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(
        r#"(?i)\b(api[_-]?key|access[_-]?token|auth[_-]?token|secret|password)(\s*[=:]\s*)(["']?)([^\s"',;]{12,})"#,
    )
    .expect("generic secret byte redaction regex")
});

#[derive(Debug, Clone, Default)]
pub struct Redactor {
    secret_values: Vec<String>,
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_secret_value(mut self, value: impl Into<String>) -> Self {
        let value = value.into();
        if value.len() >= 8 {
            self.secret_values.push(value);
        }
        self
    }

    pub fn redact(&self, input: &str) -> RedactionOutcome {
        let mut redacted = input.to_string();
        let mut rules_applied = BTreeSet::new();

        for (index, secret) in self.secret_values.iter().enumerate() {
            if redacted.contains(secret) {
                redacted = redacted.replace(secret, "[REDACTED registered-secret]");
                rules_applied.insert(format!("registered-secret-{}", index + 1));
            }
        }

        redacted = apply_pattern(
            &PRIVATE_KEY_BLOCK,
            &redacted,
            "[REDACTED private-key-block]",
            "private-key-block",
            &mut rules_applied,
        );
        redacted = apply_pattern(
            &GITHUB_TOKEN,
            &redacted,
            "[REDACTED github-token]",
            "github-token-shape",
            &mut rules_applied,
        );
        redacted = apply_pattern(
            &SLACK_TOKEN,
            &redacted,
            "[REDACTED slack-token]",
            "slack-token-shape",
            &mut rules_applied,
        );
        redacted = apply_pattern(
            &API_STYLE_TOKEN,
            &redacted,
            "[REDACTED api-token]",
            "api-token-shape",
            &mut rules_applied,
        );
        redacted = apply_pattern(
            &AWS_ACCESS_KEY,
            &redacted,
            "[REDACTED aws-access-key]",
            "aws-access-key-shape",
            &mut rules_applied,
        );
        redacted = apply_pattern(
            &BEARER_TOKEN,
            &redacted,
            "$1[REDACTED bearer-token]",
            "bearer-token-shape",
            &mut rules_applied,
        );
        redacted = apply_pattern(
            &GENERIC_SECRET_ASSIGNMENT,
            &redacted,
            "$1$2$3[REDACTED generic-secret]",
            "generic-secret-assignment",
            &mut rules_applied,
        );

        RedactionOutcome {
            text: redacted,
            rules_applied: rules_applied.into_iter().collect(),
        }
    }

    pub fn redact_bytes(&self, input: &[u8]) -> RedactedBytes {
        let mut redacted = input.to_vec();
        let mut rules_applied = BTreeSet::new();

        for (index, secret) in self.secret_values.iter().enumerate() {
            let secret_bytes = secret.as_bytes();
            if contains_subslice(&redacted, secret_bytes) {
                redacted =
                    replace_subslice(&redacted, secret_bytes, b"[REDACTED registered-secret]");
                rules_applied.insert(format!("registered-secret-{}", index + 1));
            }
        }

        redacted = apply_byte_pattern(
            &PRIVATE_KEY_BLOCK_BYTES,
            &redacted,
            b"[REDACTED private-key-block]",
            "private-key-block",
            &mut rules_applied,
        );
        redacted = apply_byte_pattern(
            &GITHUB_TOKEN_BYTES,
            &redacted,
            b"[REDACTED github-token]",
            "github-token-shape",
            &mut rules_applied,
        );
        redacted = apply_byte_pattern(
            &SLACK_TOKEN_BYTES,
            &redacted,
            b"[REDACTED slack-token]",
            "slack-token-shape",
            &mut rules_applied,
        );
        redacted = apply_byte_pattern(
            &API_STYLE_TOKEN_BYTES,
            &redacted,
            b"[REDACTED api-token]",
            "api-token-shape",
            &mut rules_applied,
        );
        redacted = apply_byte_pattern(
            &AWS_ACCESS_KEY_BYTES,
            &redacted,
            b"[REDACTED aws-access-key]",
            "aws-access-key-shape",
            &mut rules_applied,
        );
        redacted = apply_byte_pattern(
            &BEARER_TOKEN_BYTES,
            &redacted,
            b"$1[REDACTED bearer-token]",
            "bearer-token-shape",
            &mut rules_applied,
        );
        redacted = apply_byte_pattern(
            &GENERIC_SECRET_ASSIGNMENT_BYTES,
            &redacted,
            b"$1$2$3[REDACTED generic-secret]",
            "generic-secret-assignment",
            &mut rules_applied,
        );

        RedactedBytes {
            bytes: redacted,
            rules_applied: rules_applied.into_iter().collect(),
        }
    }
}

fn apply_byte_pattern(
    pattern: &regex::bytes::Regex,
    input: &[u8],
    replacement: &[u8],
    rule: &str,
    rules_applied: &mut BTreeSet<String>,
) -> Vec<u8> {
    if pattern.is_match(input) {
        rules_applied.insert(rule.to_string());
        pattern.replace_all(input, replacement).into_owned()
    } else {
        input.to_vec()
    }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn replace_subslice(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return haystack.to_vec();
    }
    let mut output = Vec::with_capacity(haystack.len());
    let mut position = 0;
    while position < haystack.len() {
        if haystack[position..].starts_with(needle) {
            output.extend_from_slice(replacement);
            position += needle.len();
        } else {
            output.push(haystack[position]);
            position += 1;
        }
    }
    output
}

fn apply_pattern(
    pattern: &Regex,
    input: &str,
    replacement: &str,
    rule: &str,
    rules_applied: &mut BTreeSet<String>,
) -> String {
    if pattern.is_match(input) {
        rules_applied.insert(rule.to_string());
        pattern.replace_all(input, replacement).into_owned()
    } else {
        input.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactionOutcome {
    pub text: String,
    pub rules_applied: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactedBytes {
    pub bytes: Vec<u8>,
    pub rules_applied: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_common_token_shapes() {
        let input = "openai=sk-1234567890abcdefghijklmn github=ghp_1234567890abcdefghij slack=xoxb-1234567890abcdef aws=AKIA1234567890ABCDEF";
        let outcome = Redactor::new().redact(input);
        assert!(!outcome.text.contains("sk-1234567890"));
        assert!(!outcome.text.contains("ghp_1234567890"));
        assert!(!outcome.text.contains("xoxb-1234567890"));
        assert!(!outcome.text.contains("AKIA1234567890ABCDEF"));
        assert!(outcome
            .rules_applied
            .contains(&"api-token-shape".to_string()));
        assert!(outcome
            .rules_applied
            .contains(&"github-token-shape".to_string()));
        assert!(outcome
            .rules_applied
            .contains(&"slack-token-shape".to_string()));
        assert!(outcome
            .rules_applied
            .contains(&"aws-access-key-shape".to_string()));
    }

    #[test]
    fn redacts_generic_secret_assignment_and_registered_secret() {
        let redactor = Redactor::new().with_secret_value("provider-key-123456789");
        let outcome =
            redactor.redact("prefix provider-key-123456789 password=hunter2hunter2 suffix");
        assert!(!outcome.text.contains("provider-key-123456789"));
        assert!(!outcome.text.contains("hunter2hunter2"));
        assert!(outcome.text.contains("password=[REDACTED generic-secret]"));
    }

    #[test]
    fn redacts_private_key_blocks() {
        let input = "before\n-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\nafter";
        let outcome = Redactor::new().redact(input);
        assert!(!outcome.text.contains("abc"));
        assert!(outcome.text.contains("[REDACTED private-key-block]"));
    }

    #[test]
    fn byte_redaction_preserves_non_secret_non_utf8_bytes() {
        let mut input = vec![0xff, 0x00, 0xfe];
        input.extend_from_slice(b" sk-1234567890abcdefghijklmn ");
        input.extend_from_slice(&[0x80, 0x81]);
        let outcome = Redactor::new().redact_bytes(&input);
        assert_eq!(&outcome.bytes[..3], &[0xff, 0x00, 0xfe]);
        assert!(outcome.bytes.ends_with(&[0x80, 0x81]));
        assert!(!outcome
            .bytes
            .windows(b"sk-1234567890".len())
            .any(|window| window == b"sk-1234567890"));
    }
}

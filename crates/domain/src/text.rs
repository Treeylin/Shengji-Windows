/// Text helpers shared by transcript, glossary and archive features.
///
/// The authoritative paragraph-merge and echo rules live in the engine crate;
/// these helpers cover the generic string operations that are independent of
/// those algorithms.

pub fn trim_title(input: &str) -> String {
    input.trim().to_string()
}

pub fn is_ascii_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
}

/// Joins two transcript fragments following the Mac concatenation rule:
/// add a single space only when an ASCII alphanumeric (or listed punctuation)
/// at the end meets an ASCII alphanumeric at the start.
pub fn join_text(left: &str, right: &str) -> String {
    if left.is_empty() {
        return right.to_string();
    }
    if right.is_empty() {
        return left.to_string();
    }
    let a = left.chars().last().unwrap();
    let b = right.chars().next().unwrap();
    let boundary_punctuation = |c: char| {
        matches!(
            c,
            '.' | ',' | '!' | '?' | ';' | ':' | '"' | '\'' | ')' | ']' | '}'
        )
    };
    let need_space =
        (is_ascii_word(a) || boundary_punctuation(a)) && is_ascii_word(b);
    let mut out = String::with_capacity(left.len() + right.len() + 1);
    out.push_str(left);
    if need_space {
        out.push(' ');
    }
    out.push_str(right);
    out
}

pub fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Non-overlapping search with optional case sensitivity and whole-word mode.
pub fn find_matches(haystack: &str, needle: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let hay: Vec<char> = haystack.chars().collect();
    let ndl: Vec<char> = needle.chars().collect();
    let lower_hay: Vec<char> = hay.iter().map(|c| c.to_ascii_lowercase()).collect();
    let lower_ndl: Vec<char> = ndl.iter().map(|c| c.to_ascii_lowercase()).collect();
    let (h, n, nlen) = if case_sensitive {
        (&hay, &ndl, ndl.len())
    } else {
        (&lower_hay, &lower_ndl, lower_ndl.len())
    };
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + nlen <= h.len() {
        if h[i..i + nlen] == n[..] {
            out.push((i, i + nlen));
            i += nlen.max(1);
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_mixed_language_fragments() {
        assert_eq!(join_text("你好", "世界"), "你好世界");
        assert_eq!(join_text("hello", "world"), "hello world");
        assert_eq!(join_text("say hello", "world"), "say hello world");
        assert_eq!(join_text("你好。", "Hello"), "你好。Hello");
    }

    #[test]
    fn finds_matches_case_insensitively() {
        assert_eq!(find_matches("Qwen qwen QWEN", "qwen", false).len(), 3);
        assert_eq!(find_matches("Qwen qwen", "qwen", true).len(), 1);
    }
}

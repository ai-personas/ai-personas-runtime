//! Shared UTF-8-safe case-insensitive match utilities.

/// Find all non-overlapping UTF-8-safe case-insensitive byte spans `(start, end)` of
/// `needle` in `haystack`.
///
/// Every returned `(start, end)` pair is guaranteed to fall on valid UTF-8 char
/// boundaries in `haystack`, even for Unicode characters whose lowercase expansion
/// changes UTF-8 byte length.
pub fn find_matches_ci(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    if haystack.is_ascii() && needle.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle.as_bytes();
        if nb.len() > hb.len() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut i = 0_usize;
        while i + nb.len() <= hb.len() {
            if hb[i..i + nb.len()].eq_ignore_ascii_case(nb) {
                out.push((i, i + nb.len()));
                i += nb.len();
            } else {
                i += 1;
            }
        }
        return out;
    }
    let needle_lower: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_lower.is_empty() {
        return Vec::new();
    }
    let h_chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let mut out = Vec::new();
    let mut start_ci = 0_usize;
    while start_ci < h_chars.len() {
        let mut hi = start_ci;
        let mut ni = 0_usize;
        let mut matched = true;
        while ni < needle_lower.len() {
            if hi >= h_chars.len() {
                matched = false;
                break;
            }
            let (_, hc) = h_chars[hi];
            let mut ok = true;
            for lc in hc.to_lowercase() {
                if ni >= needle_lower.len() || lc != needle_lower[ni] {
                    ok = false;
                    break;
                }
                ni += 1;
            }
            if !ok {
                matched = false;
                break;
            }
            hi += 1;
        }
        if matched {
            let byte_start = h_chars[start_ci].0;
            let byte_end = if hi < h_chars.len() {
                h_chars[hi].0
            } else {
                haystack.len()
            };
            out.push((byte_start, byte_end));
            start_ci = hi.max(start_ci + 1);
        } else {
            start_ci += 1;
        }
    }
    out
}

/// Count non-overlapping case-insensitive occurrences of `needle` in `haystack`.
pub fn count_ci(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() || haystack.is_empty() {
        return 0;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle.as_bytes();
        if nb.len() > hb.len() {
            return 0;
        }
        let mut count = 0_usize;
        let mut i = 0_usize;
        while i + nb.len() <= hb.len() {
            if hb[i..i + nb.len()].eq_ignore_ascii_case(nb) {
                count += 1;
                i += nb.len();
            } else {
                i += 1;
            }
        }
        return count;
    }
    find_matches_ci(haystack, needle).len()
}

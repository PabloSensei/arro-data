//! Smart, case-insensitive name matching for database objects.
//!
//! The query is compared with the name as a whole and, when it is made of several
//! separator-delimited tokens, token by token. An exact name ranks above a prefix, a word
//! start, a substring and the scattered letters of a name; ties are broken by density, the
//! place the match starts at and the length of the name. The returned positions count the
//! characters of the original text, so a caller can highlight the matched parts.

/// One successful match of a query in a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmartMatch {
    /// Higher is better.
    pub score: u32,
    /// Character indices of the text that matched, in ascending order without duplicates.
    pub positions: Vec<usize>,
}

/// The query is the whole text.
const EXACT_TIER: u32 = 5_000;
/// The text begins with the query.
const PREFIX_TIER: u32 = 4_000;
/// The query begins at a word boundary of the text.
const WORD_TIER: u32 = 3_000;
/// The query is a substring of the text.
const SUBSTRING_TIER: u32 = 2_000;
/// The letters of the query appear in the text with others between them.
const SUBSEQUENCE_TIER: u32 = 1_000;

/// Whether a character splits words in a database name or in a query.
fn is_separator(character: char) -> bool {
    matches!(character, '_' | '.' | '-' | ' ' | '/')
}

/// Whether the character at `at` starts a word: the start of the text, the character after
/// a separator, or an upper-case letter after a lower-case letter or a digit.
fn starts_word(original: &[char], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let before = original[at - 1];
    let current = original[at];
    is_separator(before)
        || ((before.is_lowercase() || before.is_numeric()) && current.is_uppercase())
}

/// Whether the match ending at `end` ends a word: the end of the text, before a separator,
/// or before an upper-case letter that follows a lower-case letter or a digit.
fn ends_word(original: &[char], end: usize) -> bool {
    if end >= original.len() {
        return true;
    }
    let after = original[end];
    let before = original[end - 1];
    is_separator(after) || ((before.is_lowercase() || before.is_numeric()) && after.is_uppercase())
}

/// The characters of a text in lower case, one for one, so a position of a match counts the
/// characters of the original text.
fn lower_chars(text: &str) -> Vec<char> {
    text.chars()
        .map(|character| character.to_lowercase().next().unwrap_or(character))
        .collect()
}

/// The tier bonus: a tight match on a short name that starts early scores higher.
fn bonus(span: usize, len: usize, start: usize, extra: u32) -> u32 {
    let tight = 120u32.saturating_sub(span.min(120) as u32);
    let short = 60u32.saturating_sub(len.min(60) as u32);
    let early = 40u32.saturating_sub(start.min(40) as u32);
    tight + short + early + extra
}

/// Smart, case-insensitive match of `query` in `text`.
///
/// Returns `None` when the query is empty after trimming, the text is empty or nothing
/// matches. The positions are character indices of `text` in ascending order.
pub fn smart_match(text: &str, query: &str) -> Option<SmartMatch> {
    let query = query.trim();
    if query.is_empty() || text.is_empty() {
        return None;
    }
    let chars = lower_chars(text);
    let original: Vec<char> = text.chars().collect();
    let query_chars = lower_chars(query);
    if query_chars.is_empty() {
        return None;
    }
    if query_chars == chars {
        let score = EXACT_TIER + bonus(chars.len(), chars.len(), 0, 0);
        return Some(SmartMatch {
            score,
            positions: (0..chars.len()).collect(),
        });
    }
    if query_chars.len() < chars.len() && chars[..query_chars.len()] == query_chars[..] {
        let score = PREFIX_TIER + bonus(query_chars.len(), chars.len(), 0, 0);
        return Some(SmartMatch {
            score,
            positions: (0..query_chars.len()).collect(),
        });
    }

    let tokens: Vec<Vec<char>> = query
        .split(is_separator)
        .filter(|token| !token.is_empty())
        .map(lower_chars)
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let found = if tokens.len() > 1 {
        match_tokens(&chars, &original, &tokens).or_else(|| {
            let joined = query
                .chars()
                .filter(|character| !is_separator(*character))
                .collect::<String>();
            let joined_chars = lower_chars(&joined);
            let direct = match_single(&chars, &original, &query_chars);
            let stripped = if joined_chars != query_chars {
                match_single(&chars, &original, &joined_chars)
            } else {
                None
            };
            match (direct, stripped) {
                (Some(left), Some(right)) => Some(if right.score > left.score {
                    right
                } else {
                    left
                }),
                (Some(found), None) | (None, Some(found)) => Some(found),
                (None, None) => None,
            }
        })
    } else {
        match_single(&chars, &original, &tokens[0])
    };
    found.map(|found| SmartMatch {
        score: found.score,
        positions: found.positions,
    })
}

/// A single token matched in the text.
struct TokenMatch {
    positions: Vec<usize>,
    end: usize,
    word_start: bool,
    subsequence: bool,
}

/// Matches the tokens in order, each at or after the end of the previous one.
fn match_tokens(chars: &[char], original: &[char], tokens: &[Vec<char>]) -> Option<SmartMatch> {
    let mut cursor = 0;
    let mut positions = Vec::new();
    let mut all_word_start = true;
    let mut any_subsequence = false;
    let mut word_starts = 0u32;
    let mut whole_words = 0u32;
    for token in tokens {
        let found = match_token_from(chars, original, token, cursor)?;
        all_word_start &= found.word_start && !found.subsequence;
        any_subsequence |= found.subsequence;
        if found.word_start {
            word_starts += 1;
            if ends_word(original, found.end) {
                whole_words += 1;
            }
        }
        cursor = found.end;
        positions.extend(found.positions);
    }
    if positions.is_empty() {
        return None;
    }
    let first = positions[0];
    let last = *positions.last()?;
    let tier = if any_subsequence {
        SUBSEQUENCE_TIER
    } else if all_word_start {
        WORD_TIER
    } else {
        SUBSTRING_TIER
    };
    let extra = (word_starts * 8 + whole_words * 12).min(120);
    let score = tier + bonus(last - first + 1, chars.len(), first, extra);
    Some(SmartMatch { score, positions })
}

/// The best match of one token at or after `from` in the text: a whole substring first, then
/// a scattered subsequence.
fn match_token_from(
    chars: &[char],
    original: &[char],
    token: &[char],
    from: usize,
) -> Option<TokenMatch> {
    if token.is_empty() || from >= chars.len() {
        return None;
    }
    let mut best: Option<(u32, usize)> = None;
    if token.len() <= chars.len() {
        let last_start = chars.len() - token.len();
        if from <= last_start {
            for start in from..=last_start {
                if chars[start..start + token.len()] != token[..] {
                    continue;
                }
                let word_start = starts_word(original, start);
                let whole_word = word_start && ends_word(original, start + token.len());
                let tier = if word_start {
                    WORD_TIER
                } else {
                    SUBSTRING_TIER
                };
                let extra = if word_start { 8 } else { 0 } + if whole_word { 12 } else { 0 };
                let score = tier + bonus(token.len(), chars.len(), start, extra);
                if best.is_none_or(|(known, _)| score > known) {
                    best = Some((score, start));
                }
            }
        }
    }
    if let Some((_, start)) = best {
        return Some(TokenMatch {
            positions: (start..start + token.len()).collect(),
            end: start + token.len(),
            word_start: starts_word(original, start),
            subsequence: false,
        });
    }
    // Fall back to the letters of the token scattered over the rest of the text.
    let mut positions = Vec::with_capacity(token.len());
    let mut at = from;
    for letter in token {
        let offset = chars[at..].iter().position(|known| known == letter)?;
        let position = at + offset;
        positions.push(position);
        at = position + 1;
    }
    let first = positions[0];
    let last = *positions.last()?;
    Some(TokenMatch {
        positions,
        end: last + 1,
        word_start: starts_word(original, first),
        subsequence: true,
    })
}

/// The best whole-query match of one token: exact, prefix, word start, substring or
/// scattered letters.
fn match_single(chars: &[char], original: &[char], wanted: &[char]) -> Option<SmartMatch> {
    if wanted.is_empty() || wanted.len() > chars.len() {
        return None;
    }
    let len = chars.len();
    let last_start = len - wanted.len();
    let mut best: Option<SmartMatch> = None;
    for start in 0..=last_start {
        if chars[start..start + wanted.len()] != wanted[..] {
            continue;
        }
        let tier = if start == 0 && wanted.len() == len {
            EXACT_TIER
        } else if start == 0 {
            PREFIX_TIER
        } else if starts_word(original, start) {
            WORD_TIER
        } else {
            SUBSTRING_TIER
        };
        let extra = if tier >= WORD_TIER
            && starts_word(original, start)
            && ends_word(original, start + wanted.len())
        {
            12
        } else {
            0
        };
        let score = tier + bonus(wanted.len(), len, start, extra);
        if best.as_ref().is_none_or(|known| score > known.score) {
            best = Some(SmartMatch {
                score,
                positions: (start..start + wanted.len()).collect(),
            });
        }
    }
    if let Some(found) = best {
        return Some(found);
    }
    // Scattered letters, earliest greedily, as a subsequence of the whole text.
    let mut positions = Vec::with_capacity(wanted.len());
    let mut at = 0;
    for letter in wanted {
        let offset = chars[at..].iter().position(|known| known == letter)?;
        let position = at + offset;
        positions.push(position);
        at = position + 1;
    }
    let first = positions[0];
    let last = *positions.last()?;
    let extra = if starts_word(original, first) { 8 } else { 0 };
    let score = SUBSEQUENCE_TIER + bonus(last - first + 1, len, first, extra);
    Some(SmartMatch { score, positions })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn positions(text: &str, query: &str) -> Vec<usize> {
        smart_match(text, query).expect("a match").positions
    }

    #[test]
    fn test_table_finds_the_underscored_table_in_both_cases() {
        for text in ["test_data_base_table", "TEST_DATA_BASE_TABLE"] {
            let found = smart_match(text, "test_table").expect("the table matches");
            assert_eq!(
                found.positions,
                vec![0, 1, 2, 3, 15, 16, 17, 18, 19],
                "{text}"
            );
            let mut sorted = found.positions.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted, found.positions);
            assert!(found.score >= WORD_TIER, "{found:?}");
        }
    }

    #[test]
    fn test_table_tokens_match_through_space_and_hyphen() {
        let expected = vec![0, 1, 2, 3, 15, 16, 17, 18, 19];
        for query in [
            "test table",
            "test-table",
            "TEST TABLE",
            "test.table",
            "test/table",
        ] {
            let found = smart_match("TEST_DATA_BASE_TABLE", query).expect(query);
            assert_eq!(found.positions, expected, "{query}");
        }
    }

    #[test]
    fn camel_case_words_start_with_an_upper_case_letter() {
        assert_eq!(positions("userSessions", "us"), vec![0, 1]);
        assert_eq!(
            positions("userSessions", "userSess"),
            (0..8).collect::<Vec<_>>()
        );
        let found = smart_match("userSessions", "user sessions").expect("two camel tokens");
        assert_eq!(found.positions, (0..12).collect::<Vec<_>>());
        let camel = smart_match("userSessions", "sessions").expect("camel word");
        let substring = smart_match("usersessions", "sessions").expect("plain substring");
        assert_eq!(camel.positions, (4..12).collect::<Vec<_>>());
        assert!(camel.score > substring.score, "{camel:?} <= {substring:?}");
    }

    #[test]
    fn quality_tiers_score_in_order() {
        let exact = smart_match("users", "users").unwrap().score;
        let prefix = smart_match("users_archive", "users").unwrap().score;
        let word = smart_match("archive_users", "users").unwrap().score;
        let substring = smart_match("myusers", "users").unwrap().score;
        let subsequence = smart_match("user_sessions", "users").unwrap().score;
        assert!(exact > prefix, "{exact} <= {prefix}");
        assert!(prefix > word, "{prefix} <= {word}");
        assert!(word > substring, "{word} <= {substring}");
        assert!(substring > subsequence, "{substring} <= {subsequence}");
    }

    #[test]
    fn word_starts_follow_every_separator() {
        for (text, query) in [
            ("data_users", "users"),
            ("data.users", "users"),
            ("data-users", "users"),
            ("data users", "users"),
            ("data/users", "users"),
        ] {
            let found = smart_match(text, query).expect(text);
            assert_eq!(found.positions, vec![5, 6, 7, 8, 9], "{text}");
            assert!(found.score >= WORD_TIER, "{text}: {found:?}");
        }
    }

    #[test]
    fn dense_early_matches_score_higher() {
        let tight = smart_match("ab_cd", "abcd").unwrap().score;
        let sparse = smart_match("a123456789b_c_d", "abcd").unwrap().score;
        assert!(tight > sparse, "{tight} <= {sparse}");
        let early = smart_match("abcxxxx", "abc").unwrap().score;
        let late = smart_match("xxxabc", "abc").unwrap().score;
        assert!(early > late, "{early} <= {late}");
        let short = smart_match("users_table", "users").unwrap().score;
        let long = smart_match("users_very_long_table_name", "users")
            .unwrap()
            .score;
        assert!(short > long, "{short} <= {long}");
    }

    #[test]
    fn scattered_letters_and_abbreviations_match() {
        let found = smart_match("test_data_base_table", "tt").expect("tt");
        assert_eq!(found.positions, vec![0, 3]);
        let found = smart_match("test_data_base_table", "testdb").expect("testdb");
        assert_eq!(found.positions, vec![0, 1, 2, 3, 5, 10]);
        let found = smart_match("test_data_base_table", "usr").is_none();
        assert!(found);
        let found = smart_match("user_sessions", "usr").expect("scattered");
        assert_eq!(found.positions, vec![0, 1, 3]);
    }

    #[test]
    fn positions_are_character_indices_for_unicode_text() {
        let found = smart_match("Таблица_Пользователи", "таблица").expect("cyrillic");
        assert_eq!(found.positions, (0..7).collect::<Vec<_>>());
        let found = smart_match("Таблица_Пользователи", "польз").expect("cyrillic word");
        assert_eq!(found.positions, vec![8, 9, 10, 11, 12]);
        let found = smart_match("Таблица Пользователи", "табл польз").expect("cyrillic tokens");
        assert_eq!(found.positions, vec![0, 1, 2, 3, 8, 9, 10, 11, 12]);
        assert!(smart_match("Таблица", "таблица").is_some());
        assert!(smart_match("Таблица", "ТАБЛИЦА").is_some());
    }

    #[test]
    fn empty_queries_texts_and_misses_are_none() {
        assert!(smart_match("", "users").is_none());
        assert!(smart_match("users", "").is_none());
        assert!(smart_match("users", "   ").is_none());
        assert!(smart_match("users", "zzz").is_none());
        assert!(smart_match("users", "   users   ").is_some());
    }

    #[test]
    fn punctuation_and_quotes_do_not_panic() {
        assert!(smart_match("users", "\"users\"").is_none());
        assert!(smart_match("some text", "a/b-c").is_none());
        assert!(smart_match("some text", "'.*+?[]()").is_none());
        assert!(smart_match("a'b", "a'b").is_some());
        assert!(smart_match("a\"b", "a\"b").is_some());
    }
}

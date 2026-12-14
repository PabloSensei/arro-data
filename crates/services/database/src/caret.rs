//! The database object named at a caret: the identifier or qualified name around a byte
//! offset of SQL text.
//!
//! A part of a name is a word of letters, digits, `_` and `$`, or a quoted identifier in
//! double quotes, backticks or square brackets. Dots join the parts of a qualified name such
//! as `schema.table` or `table.column`; the quotes come off the parts of the answer, and a
//! dot or a comma at the edge belongs to no name.

/// Whether a character may stand inside an unquoted identifier.
fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

/// One part of a qualified name that starts at `start`: the byte after its end and its text
/// without the quotes. An opening quote without its closing quote is not a part.
fn parse_part(text: &str, start: usize) -> Option<(usize, String)> {
    let first = text[start..].chars().next()?;
    let closing = match first {
        '"' => '"',
        '`' => '`',
        '[' => ']',
        _ => {
            if !is_word_char(first) {
                return None;
            }
            let mut end = start;
            for (offset, character) in text[start..].char_indices() {
                if !is_word_char(character) {
                    break;
                }
                end = start + offset + character.len_utf8();
            }
            return Some((end, text[start..end].to_owned()));
        }
    };
    let mut value = String::new();
    let after_open = start + first.len_utf8();
    let mut characters = text[after_open..].char_indices().peekable();
    while let Some((offset, character)) = characters.next() {
        let at = after_open + offset;
        if character == closing {
            if characters.peek().is_some_and(|(_, next)| *next == closing) {
                characters.next();
                value.push(closing);
                continue;
            }
            return Some((at + character.len_utf8(), value));
        }
        value.push(character);
    }
    None
}

/// Every identifier and qualified name of `text` in order, with its byte range.
fn qualified_names(text: &str) -> Vec<(usize, usize, String)> {
    let mut names = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let Some((first_end, first)) = parse_part(text, index) else {
            if let Some(character) = text[index..].chars().next() {
                index += character.len_utf8();
            } else {
                break;
            }
            continue;
        };
        let start = index;
        let mut parts = vec![first];
        let mut end = first_end;
        loop {
            if !text[end..].starts_with('.') {
                break;
            }
            let after_dot = end + 1;
            let Some((part_end, part)) = parse_part(text, after_dot) else {
                break;
            };
            parts.push(part);
            end = part_end;
        }
        names.push((start, end, parts.join(".")));
        index = end;
    }
    names
}

/// The identifier or qualified name at `byte_offset` of `text`, with the quotes of its parts
/// removed. The offset may stand inside the name, at either of its ends, on one of its dots
/// or on one of its quotes; a dot or a comma beside the name is never part of the answer.
/// A caret on whitespace, past the text or in empty text gives nothing.
pub fn identifier_at(text: &str, byte_offset: usize) -> Option<String> {
    if byte_offset > text.len() || !text.is_char_boundary(byte_offset) {
        return None;
    }
    let names = qualified_names(text);
    if let Some((_, _, name)) = names
        .iter()
        .find(|(start, end, _)| *start < byte_offset && byte_offset < *end)
    {
        return Some(name.clone());
    }
    if let Some((_, _, name)) = names.iter().find(|(start, _, _)| *start == byte_offset) {
        return Some(name.clone());
    }
    if let Some((_, _, name)) = names.iter().find(|(_, end, _)| *end == byte_offset) {
        return Some(name.clone());
    }
    // A caret on the dot that stands right before a name still belongs to that name.
    if text[byte_offset..].starts_with('.')
        && let Some((_, _, name)) = names.iter().find(|(start, _, _)| *start == byte_offset + 1)
    {
        return Some(name.clone());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::identifier_at;

    #[test]
    fn a_word_is_found_from_any_place_of_it() {
        let text = "SELECT owner_id FROM owners";
        assert_eq!(identifier_at(text, 7).as_deref(), Some("owner_id"));
        assert_eq!(identifier_at(text, 10).as_deref(), Some("owner_id"));
        assert_eq!(identifier_at(text, 14).as_deref(), Some("owner_id"));
        assert_eq!(identifier_at(text, 15).as_deref(), Some("owner_id"));
        assert_eq!(identifier_at(text, 21).as_deref(), Some("owners"));
        assert_eq!(identifier_at(text, 27).as_deref(), Some("owners"));
        let unicode = "SELECT имя_1$ FROM t";
        assert_eq!(identifier_at(unicode, 7).as_deref(), Some("имя_1$"));
        assert_eq!(identifier_at("$col", 0).as_deref(), Some("$col"));
    }

    #[test]
    fn a_qualified_name_keeps_its_parts_and_dots() {
        let text = "SELECT public.owners.id FROM public.owners";
        let dot = text.find("owners").expect("the table");
        assert_eq!(
            identifier_at(text, dot + 2).as_deref(),
            Some("public.owners.id")
        );
        assert_eq!(
            identifier_at(text, text.find(".owners").expect("the dot") + 1).as_deref(),
            Some("public.owners.id")
        );
        assert_eq!(
            identifier_at(text, dot - 1).as_deref(),
            Some("public.owners.id"),
            "a caret on the dot belongs to the qualified name"
        );
        let last = text.rfind("owners").expect("the last table");
        assert_eq!(
            identifier_at(text, last + 3).as_deref(),
            Some("public.owners")
        );
    }

    #[test]
    fn quoted_identifiers_lose_their_quotes() {
        let double = "SELECT \"my schema\".\"my table\" FROM x";
        let offset = double.find("my table").expect("the table");
        assert_eq!(
            identifier_at(double, offset).as_deref(),
            Some("my schema.my table")
        );
        assert_eq!(
            identifier_at(double, 7).as_deref(),
            Some("my schema.my table"),
            "a caret on the opening quote belongs to the quoted name"
        );
        let closing = double.find("\"my table\"").expect("the table") + 9;
        assert_eq!(
            identifier_at(double, closing).as_deref(),
            Some("my schema.my table")
        );
        let backtick = "SELECT `t`.`c` FROM t";
        assert_eq!(identifier_at(backtick, 10).as_deref(), Some("t.c"));
        let bracket = "SELECT [dbo].[owners] FROM owners";
        assert_eq!(identifier_at(bracket, 12).as_deref(), Some("dbo.owners"));
        assert_eq!(
            identifier_at("SELECT \"a\"\"b\" FROM t", 9).as_deref(),
            Some("a\"b")
        );
    }

    #[test]
    fn punctuation_at_the_edges_stays_out() {
        let text = "SELECT * FROM OWNERS, PETS;";
        let owners = text.find("OWNERS").expect("the table");
        assert_eq!(identifier_at(text, owners).as_deref(), Some("OWNERS"));
        assert_eq!(
            identifier_at(text, owners + 6).as_deref(),
            Some("OWNERS"),
            "the comma after the name is not part of it"
        );
        let pets = text.find("PETS").expect("the second table");
        assert_eq!(identifier_at(text, pets + 1).as_deref(), Some("PETS"));
        assert_eq!(identifier_at(text, pets + 4).as_deref(), Some("PETS"));
        assert_eq!(identifier_at("table.", 5).as_deref(), Some("table"));
        assert_eq!(identifier_at("table.", 3).as_deref(), Some("table"));
        assert_eq!(identifier_at(".table", 0).as_deref(), Some("table"));
        assert_eq!(identifier_at(".table", 3).as_deref(), Some("table"));
        assert_eq!(identifier_at("table, other", 3).as_deref(), Some("table"));
        assert_eq!(
            identifier_at("schema . table", 5).as_deref(),
            Some("schema")
        );
        assert_eq!(identifier_at("schema . table", 8), None, "a space");
        assert_eq!(identifier_at("schema . table", 9).as_deref(), Some("table"));
    }

    #[test]
    fn empty_and_whitespace_text_give_nothing() {
        assert_eq!(identifier_at("", 0), None);
        assert_eq!(identifier_at(" \t\n\r ", 2), None);
        assert_eq!(
            identifier_at("SELECT * FROM t", 0).as_deref(),
            Some("SELECT")
        );
    }

    #[test]
    fn whitespace_and_the_end_of_the_text_give_nothing_under_a_space() {
        let text = "SELECT * FROM OWNERS;";
        assert_eq!(identifier_at(text, 7), None, "on the star");
        assert_eq!(identifier_at(text, 16).as_deref(), Some("OWNERS"));
        assert_eq!(identifier_at(text, text.len()), None, "after the semicolon");
        assert_eq!(identifier_at("SELECT  FROM t", 7), None, "on a blank");
        assert_eq!(identifier_at("abc", 4), None, "past the end");
    }
}

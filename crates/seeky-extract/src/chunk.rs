const CHUNK_CHARS: usize = 1_200;
const OVERLAP_CHARS: usize = 200;

pub fn chunk_text(text: &str) -> Vec<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let mut end = (start + CHUNK_CHARS).min(chars.len());
        if end < chars.len() {
            // Prefer a paragraph/sentence/whitespace boundary near the end.
            let window_start = end.saturating_sub(180);
            if let Some(position) = (window_start..end)
                .rev()
                .find(|index| matches!(chars[*index], '\n' | '.' | '!' | '?' | ';' | ' '))
            {
                end = position + 1;
            }
        }
        let chunk: String = chars[start..end].iter().collect();
        let trimmed = chunk.trim();
        if trimmed.chars().count() >= 40 {
            let leading = chunk
                .chars()
                .take_while(|character| character.is_whitespace())
                .count();
            let trailing = chunk
                .chars()
                .rev()
                .take_while(|character| character.is_whitespace())
                .count();
            chunks.push((trimmed.to_string(), start + leading, end - trailing));
        }
        if end >= chars.len() {
            break;
        }
        start = end.saturating_sub(OVERLAP_CHARS);
    }
    // SPEC-0008-R35, ADR-0090: a document shorter than the 40-character
    // fragment floor is one chunk when it has any alphanumeric text. It fires
    // only when the window loop kept nothing, so every document the floor
    // already chunked keeps byte-identical `poc-v1` passages.
    if chunks.is_empty() && chars.iter().any(|character| character.is_alphanumeric()) {
        let leading = chars
            .iter()
            .take_while(|character| character.is_whitespace())
            .count();
        let trailing = chars
            .iter()
            .rev()
            .take_while(|character| character.is_whitespace())
            .count();
        chunks.push((text.trim().to_string(), leading, chars.len() - trailing));
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The `poc-v1` chunker as it was before ADR-0090, frozen as the oracle for
    /// the byte-identity property (D1 of plan `2026-12-08-short-document-passages`).
    fn chunk_text_before_adr_0090(text: &str) -> Vec<(String, usize, usize)> {
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return Vec::new();
        }
        let mut chunks = Vec::new();
        let mut start = 0usize;
        while start < chars.len() {
            let mut end = (start + CHUNK_CHARS).min(chars.len());
            if end < chars.len() {
                let window_start = end.saturating_sub(180);
                if let Some(position) = (window_start..end)
                    .rev()
                    .find(|index| matches!(chars[*index], '\n' | '.' | '!' | '?' | ';' | ' '))
                {
                    end = position + 1;
                }
            }
            let chunk: String = chars[start..end].iter().collect();
            let trimmed = chunk.trim();
            if trimmed.chars().count() >= 40 {
                let leading = chunk
                    .chars()
                    .take_while(|character| character.is_whitespace())
                    .count();
                let trailing = chunk
                    .chars()
                    .rev()
                    .take_while(|character| character.is_whitespace())
                    .count();
                chunks.push((trimmed.to_string(), start + leading, end - trailing));
            }
            if end >= chars.len() {
                break;
            }
            start = end.saturating_sub(OVERLAP_CHARS);
        }
        chunks
    }

    // SPEC-0008-R35: a short document with alphanumeric text is one chunk, the
    // whole trimmed text, with offsets into the original text.
    #[test]
    fn chunk_text_keeps_a_short_text_document_as_one_chunk() {
        assert_eq!(
            chunk_text("  Strategy\nQ4 roadmap  \n"),
            vec![("Strategy\nQ4 roadmap".to_string(), 2, 21)]
        );
        assert_eq!(chunk_text("é"), vec![("é".to_string(), 0, 1)]);
        assert_eq!(chunk_text("東京"), vec![("東京".to_string(), 0, 2)]);
    }

    // SPEC-0008-R35: text with no alphanumeric character still yields nothing.
    #[test]
    fn chunk_text_emits_nothing_for_punctuation_only_text() {
        for text in ["", "   \n\t ", "- • … —", "!!!???", "\u{a0}\u{2003}"] {
            assert!(chunk_text(text).is_empty(), "{text:?} gave a chunk");
        }
    }

    proptest! {
        // SPEC-0008-R35, ADR-0090 decision 3: whenever the old floor kept a
        // chunk, the output is byte-identical, so `poc-v1` passages of every
        // indexed document are unchanged and the key does not move.
        #[test]
        fn chunk_text_is_unchanged_when_the_old_floor_kept_a_chunk(
            text in prop_oneof![
                ".{0,120}",
                "[ \n\t]{0,40}[a-z .]{0,60}[ \n\t]{0,40}",
                "([a-zA-Z0-9]{1,12}[ .\n;!?]{1,3}){0,400}",
                "[ \n]{0,300}[a-z]{0,5}[ \n]{0,300}",
            ]
        ) {
            let before = chunk_text_before_adr_0090(&text);
            let after = chunk_text(&text);
            if before.is_empty() {
                let alphanumeric = text.chars().any(char::is_alphanumeric);
                prop_assert_eq!(after.len(), usize::from(alphanumeric));
                if let Some((chunk, start, end)) = after.first() {
                    prop_assert_eq!(chunk.as_str(), text.trim());
                    let span: String = text.chars().skip(*start).take(end - start).collect();
                    prop_assert_eq!(span.as_str(), text.trim());
                }
            } else {
                prop_assert_eq!(after, before);
            }
        }
    }
}

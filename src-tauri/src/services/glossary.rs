//! Glossary terms read from book-wide and current-run instructions, for the
//! Translation model prompt style.
//!
//! Translation models such as Hy-MT3 either ignore glossary lines or drop
//! inline tags when the lines come before the instruction (see the T0
//! results in `docs/small-context-models-plan.md`). Replacing each source
//! term with its target term in the text that is sent worked reliably, so
//! that is what this module does. The replacement only touches the request:
//! the stored source, the snapshot and the reader never change.

use quick_xml::events::Event;

/// Upper bounds that keep a stray paragraph of instructions from turning
/// into hundreds of "terms".
const MAX_TERMS: usize = 500;
const MAX_TERM_CHARS: usize = 80;
const MAX_SOURCE_WORDS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlossaryTerm {
    pub source: String,
    pub target: String,
    /// Match capitals exactly. Set for entries of the book's name list, so
    /// the person "Will" never replaces the verb "will".
    pub exact_case: bool,
}

/// Reads term pairs from book-wide and current-run instructions. Current-run
/// pairs win over book-wide pairs for the same source term. Lines that are
/// not term pairs are ignored.
pub fn parse_terms(book: &str, current: &str) -> Vec<GlossaryTerm> {
    let mut terms: Vec<GlossaryTerm> = Vec::new();
    for line in book.lines().chain(current.lines()) {
        let Some(term) = parse_line(line) else {
            continue;
        };
        if let Some(existing) = terms
            .iter_mut()
            .find(|existing| same_source(&existing.source, &term.source))
        {
            existing.target = term.target;
        } else if terms.len() < MAX_TERMS {
            terms.push(term);
        }
    }
    // Longest first, so "Order of the Lotus" wins over "Lotus".
    terms.sort_by_key(|term| std::cmp::Reverse(term.source.chars().count()));
    terms
}

/// True when the text has a non-empty line that is not a term pair, that
/// is, an instruction the Translation model style does not send.
pub fn has_other_lines(text: &str) -> bool {
    text.lines()
        .any(|line| !line.trim().is_empty() && parse_line(line).is_none())
}

/// How many of the terms appear in the text nodes of an XHTML fragment.
pub fn terms_used(html: &str, terms: &[GlossaryTerm]) -> usize {
    terms
        .iter()
        .filter(|term| apply(html, std::slice::from_ref(term)).1 > 0)
        .count()
}

pub(super) fn same_source(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn parse_line(line: &str) -> Option<GlossaryTerm> {
    let line = strip_list_marker(line.trim());
    if line.is_empty() {
        return None;
    }
    if let Some((source, target)) = split_once_ignore_case(line, " translates to ") {
        return pair(source, target);
    }
    for arrow in ["→", "->", "=>", "⇒"] {
        if let Some((source, target)) = line.split_once(arrow) {
            return pair(source, target);
        }
    }
    // These forms also start ordinary instructions ("Tone: formal", "Use
    // formal prose for dialogue."), so they count only when the two sides
    // are in different scripts, as in "Use ဖန်ရှန်း for Fan Xian.".
    let candidate = if let Some(rest) = strip_prefix_ignore_case(line, "use ")
        && let Some((target, source)) = split_once_ignore_case(rest, " for ")
    {
        pair(source, target)
    } else if let Some(rest) = strip_prefix_ignore_case(line, "translate ")
        && let Some((source, target)) = split_once_ignore_case(rest, " as ")
    {
        pair(source, target)
    } else {
        ["=", ":", " - ", " – "].iter().find_map(|separator| {
            line.split_once(separator)
                .and_then(|(source, target)| pair(source, target))
        })
    }?;
    (has_ascii_letter(&candidate.source) != has_ascii_letter(&candidate.target))
        .then_some(candidate)
}

fn strip_list_marker(line: &str) -> &str {
    let line = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("• "))
        .unwrap_or(line);
    // "1. " or "1) "
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = &line[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return rest.trim_start();
        }
    }
    line
}

fn pair(source: &str, target: &str) -> Option<GlossaryTerm> {
    let source = clean(source);
    let target = clean(target);
    let valid = |text: &str| !text.is_empty() && text.chars().count() <= MAX_TERM_CHARS;
    (valid(&source)
        && valid(&target)
        && source != target
        && source.split_whitespace().count() <= MAX_SOURCE_WORDS
        && !source.contains(['<', '>', '&']))
    .then_some(GlossaryTerm {
        source,
        target,
        exact_case: false,
    })
}

/// Trims spaces, a final full stop and surrounding quotes.
fn clean(text: &str) -> String {
    let text = text
        .trim()
        .trim_end_matches(['.', '။', '。', ';', ','])
        .trim();
    let quotes = ['"', '\'', '“', '”', '‘', '’', '「', '」', '«', '»'];
    text.trim_matches(|c| quotes.contains(&c))
        .trim()
        .to_string()
}

fn has_ascii_letter(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_alphabetic())
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

fn split_once_ignore_case<'a>(text: &'a str, needle: &str) -> Option<(&'a str, &'a str)> {
    let lower = text.to_ascii_lowercase();
    let at = lower.find(&needle.to_ascii_lowercase())?;
    Some((&text[..at], &text[at + needle.len()..]))
}

/// Replaces glossary terms in the text nodes of an XHTML fragment. Tags,
/// attributes, comments, entities and the contents of `script` and `style`
/// are copied byte for byte. Returns the input unchanged when it cannot be
/// read, and the number of replacements made.
pub fn apply(html: &str, terms: &[GlossaryTerm]) -> (String, usize) {
    if terms.is_empty() {
        return (html.to_string(), 0);
    }
    let mut reader = quick_xml::Reader::from_str(html);
    let mut out = String::with_capacity(html.len());
    let mut skip_depth = 0usize;
    let mut count = 0usize;
    loop {
        let start = reader.buffer_position() as usize;
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) => return (html.to_string(), 0),
        };
        let end = reader.buffer_position() as usize;
        let Some(raw) = html.get(start..end) else {
            return (html.to_string(), 0);
        };
        match event {
            Event::Eof => break,
            Event::Start(tag) => {
                if is_raw_text(tag.local_name().as_ref()) || skip_depth > 0 {
                    skip_depth += 1;
                }
                out.push_str(raw);
            }
            Event::End(_) => {
                skip_depth = skip_depth.saturating_sub(1);
                out.push_str(raw);
            }
            Event::Text(_) if skip_depth == 0 => {
                let (text, made) = replace_terms(raw, terms);
                count += made;
                out.push_str(&text);
            }
            _ => out.push_str(raw),
        }
    }
    (out, count)
}

fn is_raw_text(name: &str) -> bool {
    name.eq_ignore_ascii_case("script") || name.eq_ignore_ascii_case("style")
}

/// Replaces terms in one text node, longest first and without overlaps.
/// ASCII terms match whole words, ignoring ASCII case unless the term asks
/// for exact case; other terms match exactly, and scripts such as Burmese
/// and Chinese match anywhere because they have no word spaces.
fn replace_terms(text: &str, terms: &[GlossaryTerm]) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut count = 0usize;
    let mut at = 0usize;
    'scan: while at < text.len() {
        let rest = &text[at..];
        for term in terms {
            if let Some(len) = match_at(text, at, &term.source, term.exact_case) {
                out.push_str(&escape(&term.target));
                count += 1;
                at += len;
                continue 'scan;
            }
        }
        let next = rest.chars().next().map_or(1, char::len_utf8);
        out.push_str(&rest[..next]);
        at += next;
    }
    (out, count)
}

/// The length of `source` when it starts at byte `at` of `text`.
pub(super) fn match_at(text: &str, at: usize, source: &str, exact_case: bool) -> Option<usize> {
    let rest = text.get(at..)?;
    if source.is_ascii() && !exact_case {
        if !rest.get(..source.len())?.eq_ignore_ascii_case(source) {
            return None;
        }
    } else if !rest.starts_with(source) {
        return None;
    }
    // A word ends only next to a letter of a spaced script, so "Mya" is
    // found in "Mya说" but not in "Myanmar".
    let joins = |a: Option<char>, b: Option<char>| {
        a.is_some_and(in_spaced_script) && b.is_some_and(in_spaced_script)
    };
    let before = text[..at].chars().next_back();
    let after = rest[source.len()..].chars().next();
    (!joins(before, source.chars().next()) && !joins(source.chars().next_back(), after))
        .then_some(source.len())
}

/// Letters and digits of scripts that put spaces between words: Latin,
/// Greek, Cyrillic and Armenian.
fn in_spaced_script(c: char) -> bool {
    c.is_alphanumeric() && (c < '\u{0590}' || ('\u{1E00}'..='\u{1FFF}').contains(&c))
}

/// Text-node escaping; the target term is plain text.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(source: &str, target: &str) -> GlossaryTerm {
        GlossaryTerm {
            source: source.into(),
            target: target.into(),
            exact_case: false,
        }
    }

    #[test]
    fn every_pair_format_is_read() {
        let book = "Fan Xian → ဖန်ရှန်း\n\
            - Order of the Lotus -> ကြာဂိုဏ်း\n\
            1. Thura = သူရ\n\
            Mya: မြ\n\
            \"Golden Hall\" translates to ရွှေခန်းမ\n\
            Use ချင်းယု for Qing Yu.\n\
            Translate Wu Zhu as ဝူကျူ.\n\
            Jade Gate – ကျောက်စိမ်းတံခါး";
        let terms = parse_terms(book, "");
        for (source, target) in [
            ("Fan Xian", "ဖန်ရှန်း"),
            ("Order of the Lotus", "ကြာဂိုဏ်း"),
            ("Thura", "သူရ"),
            ("Mya", "မြ"),
            ("Golden Hall", "ရွှေခန်းမ"),
            ("Qing Yu", "ချင်းယု"),
            ("Wu Zhu", "ဝူကျူ"),
            ("Jade Gate", "ကျောက်စိမ်းတံခါး"),
        ] {
            assert!(terms.contains(&term(source, target)), "{source}: {terms:?}");
        }
        assert_eq!(terms.len(), 8);
        assert_eq!(terms[0].source, "Order of the Lotus", "longest first");
    }

    #[test]
    fn ordinary_instructions_are_not_terms() {
        let book = "Tone: formal\n\
            Keep dialogue natural.\n\
            Style - literary\n\
            Use formal prose for narration and casual speech for dialogue in every chapter of the book.\n\
            Use formal prose for dialogue.\n\
            Translate titles as plain text.\n\
            Note: keep honorifics";
        assert_eq!(parse_terms(book, ""), vec![]);
    }

    #[test]
    fn current_run_terms_win_over_book_terms() {
        let terms = parse_terms("Mya → မြ", "mya → မြမြ");
        assert_eq!(terms, vec![term("Mya", "မြမြ")]);
    }

    #[test]
    fn terms_are_replaced_only_in_text_nodes() {
        let terms = parse_terms("Mya → မြ\nLotus → ကြာ\nOrder of the Lotus → ကြာဂိုဏ်း", "");
        let html = "<p id=\"Mya\" title=\"Mya\" class=\"Lotus\">Mya met the <em>Order of the Lotus</em>; Myanmar &amp; MYA's lotus.</p><!-- Mya --><style>.Mya{}</style>";
        let (out, count) = apply(html, &terms);
        assert_eq!(
            out,
            "<p id=\"Mya\" title=\"Mya\" class=\"Lotus\">မြ met the <em>ကြာဂိုဏ်း</em>; Myanmar &amp; မြ's ကြာ.</p><!-- Mya --><style>.Mya{}</style>"
        );
        assert_eq!(count, 4);
    }

    #[test]
    fn exact_case_terms_and_word_edges_are_respected() {
        let mut will = term("Will", "ဝီလ်");
        will.exact_case = true;
        assert_eq!(
            apply("<p>Will will go. Willow说Will说</p>", &[will]).0,
            "<p>ဝီလ် will go. Willow说ဝီလ်说</p>"
        );
        assert_eq!(apply("<p>Émilie</p>", &[term("Émi", "x")]).1, 0);
    }

    #[test]
    fn non_latin_terms_match_exactly_and_targets_are_escaped() {
        let terms = vec![term("范闲", "Fan <Xian> & co")];
        let (out, count) = apply("<p>范闲说：范闲</p>", &terms);
        assert_eq!(
            out,
            "<p>Fan &lt;Xian&gt; &amp; co说：Fan &lt;Xian&gt; &amp; co</p>"
        );
        assert_eq!(count, 2);
    }

    #[test]
    fn other_lines_and_used_terms_are_counted() {
        assert!(!has_other_lines("Mya → မြ\n\n- Thura = သူရ"));
        assert!(has_other_lines("Mya → မြ\nKeep dialogue natural."));
        assert!(!has_other_lines("  \n"));
        let terms = parse_terms("Mya → မြ\nThura → သူရ\nLotus → ကြာ", "");
        assert_eq!(
            terms_used(
                "<p>Mya and <em>mya</em></p><p title=\"Lotus\">x</p>",
                &terms
            ),
            1
        );
    }

    #[test]
    fn unreadable_markup_and_no_terms_leave_the_text_unchanged() {
        let terms = vec![term("Mya", "မြ")];
        assert_eq!(apply("<p>Mya</q>", &terms), ("<p>Mya</q>".to_string(), 0));
        assert_eq!(apply("<p>Mya</p>", &[]), ("<p>Mya</p>".to_string(), 0));
    }
}

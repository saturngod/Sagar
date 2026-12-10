//! Chapter XHTML ↔ Markdown lines for small on-device translation models.
//!
//! Models such as VoxNexus-MT translate one short plain-text line at a time:
//! they take no instructions, treat line breaks as spaces and accept about
//! 500 tokens. The chapter is therefore cut into text blocks (paragraphs,
//! headings, list items, table cells, …). Each block's inline content becomes
//! one Markdown line per `<br/>`-separated line:
//!
//! - bare `<em>` → `*…*`, bare `<strong>` → `**…**`, bare `<code>` → `` `…` ``;
//! - any other element with text (links, spans, `<i>`, …) → `[…](N)`, where
//!   `N` numbers the element's original tags so they come back unchanged;
//! - an element without text worth translating (images, note references,
//!   ruby, …) → `![](N)`, restored byte-for-byte.
//!
//! Everything outside text blocks (the block tags themselves, tables,
//! images, whitespace) is kept byte-for-byte. Translated lines are parsed as
//! Markdown and written back as escaped XHTML inside the original block tags.
//! An element the model dropped is appended to the end of its block, so no
//! image or note reference disappears; a dropped link or span loses only its
//! wrapper, which the formatting-loss check then reports.

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use crate::error::AppError;

const FRAGMENT_OPENING: &str = "<w xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">";

/// Elements whose own content is translated as one block when they contain
/// no other block element.
const TEXT_BLOCKS: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "dt",
    "dd",
    "td",
    "th",
    "caption",
    "figcaption",
    "blockquote",
    "div",
    "summary",
    "legend",
    "label",
];

/// Elements that make their parent a container rather than a text block.
const BLOCK_ELEMENTS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "caption",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// Content that is never translated and is kept byte-for-byte.
const VERBATIM: &[&str] = &[
    "pre", "script", "style", "svg", "math", "code", "kbd", "samp",
];

/// Inline elements kept whole: their text is not prose to translate.
const ATOMIC_INLINE: &[&str] = &[
    "img", "sup", "sub", "ruby", "svg", "math", "wbr", "br", "object", "video", "audio", "iframe",
    "input", "button", "select", "textarea",
];

/// A piece of the chapter body: markup kept as-is, or a text block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Keep(String),
    Block(TextBlock),
}

/// One text block: its original opening and closing markup, its lines as
/// Markdown, the raw `<br/>` markup between lines, and the original markup
/// of every numbered inline element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBlock {
    pub open: String,
    pub close: String,
    pub lines: Vec<String>,
    pub breaks: Vec<String>,
    /// `[…](N)`: the element's opening and closing tags.
    pub wrappers: Vec<(String, String)>,
    /// `![](N)`: the element's whole markup.
    pub atoms: Vec<String>,
}

impl TextBlock {
    /// True when a line holds something worth sending to the model.
    pub fn line_needs_translation(line: &str) -> bool {
        line.chars().any(char::is_alphabetic)
    }
}

/// Splits a chapter body into pieces. Fails only when the XHTML cannot be read.
pub fn segment(body_html: &str) -> Result<Vec<Piece>, AppError> {
    let wrapped = format!("{FRAGMENT_OPENING}{body_html}</w>");
    let document = roxmltree::Document::parse(&wrapped).map_err(|_| {
        AppError::new(
            "proposal_structure",
            "This chapter's markup could not be read for the on-device model.",
        )
    })?;
    let offset = FRAGMENT_OPENING.len();
    let mut pieces = Vec::new();
    let root = document.root_element();
    let mut cursor = root
        .first_child()
        .map(|child| child.range().start)
        .unwrap_or(offset);
    walk_children(&wrapped, root, &mut cursor, &mut pieces);
    let end = wrapped.len() - "</w>".len();
    push_keep(&mut pieces, &wrapped[cursor..end]);
    // Merge neighbouring kept markup so rebuilding is a simple join.
    let mut merged: Vec<Piece> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match (merged.last_mut(), piece) {
            (Some(Piece::Keep(previous)), Piece::Keep(next)) => previous.push_str(&next),
            (_, piece) => merged.push(piece),
        }
    }
    Ok(merged)
}

fn push_keep(pieces: &mut Vec<Piece>, text: &str) {
    if !text.is_empty() {
        pieces.push(Piece::Keep(text.to_string()));
    }
}

fn name_of(node: roxmltree::Node) -> String {
    node.tag_name().name().to_ascii_lowercase()
}

fn has_block_child(node: roxmltree::Node) -> bool {
    node.descendants()
        .skip(1)
        .any(|child| child.is_element() && BLOCK_ELEMENTS.contains(&name_of(child).as_str()))
}

/// Walks the children of a container. `cursor` is the first source byte not
/// yet emitted; markup between blocks is kept as-is.
fn walk_children(
    source: &str,
    parent: roxmltree::Node,
    cursor: &mut usize,
    pieces: &mut Vec<Piece>,
) {
    let children: Vec<_> = parent.children().collect();
    let mut index = 0;
    while index < children.len() {
        let child = children[index];
        if child.is_element() {
            let name = name_of(child);
            if VERBATIM.contains(&name.as_str()) || child.first_child().is_none() {
                index += 1;
                continue;
            }
            if TEXT_BLOCKS.contains(&name.as_str()) && !has_block_child(child) {
                let range = child.range();
                let (Some(first), Some(last)) = (child.first_child(), child.last_child()) else {
                    index += 1;
                    continue;
                };
                let inner_start = first.range().start;
                let inner_end = last.range().end;
                push_keep(pieces, &source[*cursor..range.start]);
                let block = text_block(
                    source,
                    &source[range.start..inner_start],
                    &source[inner_end..range.end],
                    child.children(),
                );
                match block {
                    Some(block) => pieces.push(Piece::Block(block)),
                    None => push_keep(pieces, &source[range.start..range.end]),
                }
                *cursor = range.end;
                index += 1;
                continue;
            }
            if has_block_child(child) {
                walk_children(source, child, cursor, pieces);
                index += 1;
                continue;
            }
        }
        // A run of loose inline content directly inside a container (text
        // beside a block, as in `<div>Text<p>…</p></div>`) is one block.
        let start = index;
        while index < children.len() {
            let node = children[index];
            if node.is_element() {
                let name = name_of(node);
                if BLOCK_ELEMENTS.contains(&name.as_str())
                    || VERBATIM.contains(&name.as_str())
                    || has_block_child(node)
                {
                    break;
                }
            }
            index += 1;
        }
        if index == start {
            index += 1;
            continue;
        }
        let run = &children[start..index];
        let has_text = run.iter().any(|node| {
            node.is_text() && node.text().is_some_and(|text| !text.trim().is_empty())
                || node.is_element()
        });
        if !has_text {
            continue;
        }
        let run_start = run[0].range().start;
        let run_end = run[run.len() - 1].range().end;
        if let Some(block) = text_block(source, "", "", run.iter().copied()) {
            push_keep(pieces, &source[*cursor..run_start]);
            pieces.push(Piece::Block(block));
            *cursor = run_end;
        }
    }
}

/// Builds a text block from inline nodes, or `None` when nothing in it is
/// worth translating.
fn text_block<'a, 'input: 'a>(
    source: &str,
    open: &str,
    close: &str,
    nodes: impl Iterator<Item = roxmltree::Node<'a, 'input>>,
) -> Option<TextBlock> {
    let mut block = TextBlock {
        open: open.to_string(),
        close: close.to_string(),
        lines: vec![String::new()],
        breaks: Vec::new(),
        wrappers: Vec::new(),
        atoms: Vec::new(),
    };
    for node in nodes {
        inline(source, node, &mut block, true);
    }
    // Leading and trailing whitespace belongs to the block's markup.
    let first = block.lines.first().cloned().unwrap_or_default();
    let lead = first.len() - first.trim_start().len();
    if lead > 0 {
        block.open.push_str(&first[..lead]);
        block.lines[0] = first[lead..].to_string();
    }
    let last_index = block.lines.len() - 1;
    let last = block.lines[last_index].clone();
    let trimmed = last.trim_end().len();
    if trimmed < last.len() {
        block.close.insert_str(0, &last[trimmed..]);
        block.lines[last_index] = last[..trimmed].to_string();
    }
    for line in &mut block.lines {
        *line = collapse_newlines(line.trim());
    }
    block
        .lines
        .iter()
        .any(|line| TextBlock::line_needs_translation(line))
        .then_some(block)
}

fn inline(source: &str, node: roxmltree::Node, block: &mut TextBlock, top: bool) {
    if node.is_text() {
        // Line breaks inside a paragraph are only layout; they become one
        // space once the block's outer whitespace is set aside.
        let text = node.text().unwrap_or_default();
        current_line(block).push_str(&escape_markdown(text));
        return;
    }
    if !node.is_element() {
        // Comments and processing instructions keep their place as atoms.
        let range = node.range();
        if range.end > range.start {
            let index = block.atoms.len();
            block.atoms.push(source[range.clone()].to_string());
            current_line(block).push_str(&format!("![]({index})"));
        }
        return;
    }
    let name = name_of(node);
    let range = node.range();
    if name == "br" && top {
        block.breaks.push(source[range.clone()].to_string());
        block.lines.push(String::new());
        return;
    }
    let has_words = node
        .descendants()
        .filter(|child| child.is_text())
        .any(|child| child.text().is_some_and(TextBlock::line_needs_translation));
    if ATOMIC_INLINE.contains(&name.as_str())
        || VERBATIM.contains(&name.as_str())
        || !has_words
        || node.first_child().is_none()
        || node
            .descendants()
            .any(|child| child.is_element() && name_of(child) == "br")
    {
        let index = block.atoms.len();
        block.atoms.push(source[range.clone()].to_string());
        current_line(block).push_str(&format!("![]({index})"));
        return;
    }
    let bare = node.attributes().len() == 0;
    let marker = match name.as_str() {
        "em" if bare => Some("*"),
        "strong" if bare => Some("**"),
        _ => None,
    };
    if let Some(marker) = marker {
        current_line(block).push_str(marker);
        for child in node.children() {
            inline(source, child, block, false);
        }
        current_line(block).push_str(marker);
        return;
    }
    let (Some(first), Some(last)) = (node.first_child(), node.last_child()) else {
        return;
    };
    let index = block.wrappers.len();
    block.wrappers.push((
        source[range.start..first.range().start].to_string(),
        source[last.range().end..range.end].to_string(),
    ));
    current_line(block).push('[');
    for child in node.children() {
        inline(source, child, block, false);
    }
    current_line(block).push_str(&format!("]({index})"));
}

fn current_line(block: &mut TextBlock) -> &mut String {
    if block.lines.is_empty() {
        block.lines.push(String::new());
    }
    let last = block.lines.len() - 1;
    &mut block.lines[last]
}

fn collapse_newlines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_break = false;
    for c in text.chars() {
        if c == '\n' || c == '\r' {
            if !in_break {
                out.push(' ');
            }
            in_break = true;
        } else if in_break && (c == ' ' || c == '\t') {
            continue;
        } else {
            in_break = false;
            out.push(c);
        }
    }
    out
}

/// Escapes characters Markdown would read as syntax, so source text always
/// comes back as text.
fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '*' | '_' | '[' | ']' | '`' | '<' | '!' | '#' | '|' | '~'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Writes a translated Markdown line back as XHTML. Numbered elements come
/// back with their original markup; `used` records which ones appeared.
/// `source` is the line that was sent, used to tell the model's broken
/// markers apart from brackets the book itself contains.
fn line_to_xhtml(
    markdown: &str,
    source: &str,
    block: &TextBlock,
    used_wrappers: &mut [bool],
    used_atoms: &mut [bool],
) -> String {
    let literal_brackets = source.contains("\\[") || source.contains("\\]");
    let literal_paren_refs = has_paren_number(&unmarked(source));
    let repaired = if literal_brackets {
        markdown.to_string()
    } else {
        repair_markers(markdown)
    };
    // A line that starts with list or heading syntax must stay a paragraph.
    let guarded = guard_block_syntax(&repaired);
    let mut out = String::new();
    // Consecutive text, cleaned of marker debris before it is written.
    let mut pending = String::new();
    let flush = |pending: &mut String, out: &mut String| {
        if !pending.is_empty() {
            let mut cleaned = strip_marker_debris(pending, !literal_brackets, !literal_paren_refs);
            if cleaned != *pending {
                cleaned = collapse_spaces(&cleaned);
                if out.ends_with(' ') && cleaned.starts_with(' ') {
                    cleaned.remove(0);
                }
            }
            out.push_str(&escape_xml(&cleaned));
            pending.clear();
        }
    };
    // Each open link: its wrapper index (if restored), closing markup and
    // where its output starts.
    let mut open_links: Vec<(Option<usize>, String, usize)> = Vec::new();
    let mut in_image: Option<usize> = None;
    for event in Parser::new(&guarded) {
        if let Some(index) = in_image {
            if matches!(event, Event::End(TagEnd::Image)) {
                if let Some(atom) = block.atoms.get(index) {
                    out.push_str(atom);
                }
                in_image = None;
            }
            continue;
        }
        match event {
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                pending.push_str(&text);
                continue;
            }
            Event::SoftBreak | Event::HardBreak => {
                pending.push(' ');
                continue;
            }
            _ => {}
        }
        flush(&mut pending, &mut out);
        match event {
            Event::Code(text) => out.push_str(&escape_xml(&text)),
            Event::Start(Tag::Emphasis) => out.push_str("<em>"),
            Event::End(TagEnd::Emphasis) => out.push_str("</em>"),
            Event::Start(Tag::Strong) => out.push_str("<strong>"),
            Event::End(TagEnd::Strong) => out.push_str("</strong>"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let start = out.len();
                let index = dest_url.trim().parse::<usize>().ok();
                match index.and_then(|index| block.wrappers.get(index).map(|w| (index, w))) {
                    Some((index, (open, close))) if !used_wrappers[index] => {
                        used_wrappers[index] = true;
                        out.push_str(open);
                        open_links.push((Some(index), close.clone(), start));
                    }
                    _ => open_links.push((None, String::new(), start)),
                }
            }
            Event::End(TagEnd::Link) => {
                if let Some((index, close, start)) = open_links.pop() {
                    if text_has_words(&out[start..]) {
                        out.push_str(&close);
                    } else {
                        // A "link" around no words (`[0](0)`) is a broken
                        // marker, not a translated element.
                        out.truncate(start);
                        if let Some(index) = index {
                            used_wrappers[index] = false;
                        }
                    }
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                match dest_url.trim().parse::<usize>() {
                    Ok(index) if index < block.atoms.len() && !used_atoms[index] => {
                        used_atoms[index] = true;
                        in_image = Some(index);
                    }
                    // An unknown image reference is dropped with its alt text.
                    _ => in_image = Some(usize::MAX),
                }
            }
            _ => {}
        }
    }
    flush(&mut pending, &mut out);
    // Close anything the model left open.
    while let Some((_, close, _)) = open_links.pop() {
        out.push_str(&close);
    }
    out.trim().to_string()
}

/// True when XHTML output has a letter outside its tags.
fn text_has_words(xhtml: &str) -> bool {
    let mut in_tag = false;
    xhtml.chars().any(|c| {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag && c.is_alphabetic() => return true,
            _ => {}
        }
        false
    })
}

/// The source line without its own `[…](N)` / `![](N)` markers.
fn unmarked(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ']'
            && let Some(end) = marker_ref_end(&chars, i + 1, true)
        {
            out.push(']');
            i = end;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// True when text contains `(` + digits + `)`, as in a numbered list item.
fn has_paren_number(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    (0..chars.len()).any(|i| chars[i] == '(' && paren_number_end(&chars, i).is_some())
}

/// At `chars[start]`, matches an index reference `(N)` (with `strict`) or
/// the mangled forms a model writes: `[N)`, `(N]`, `[N]`, inner spaces.
/// Returns the index just past it.
fn marker_ref_end(chars: &[char], start: usize, strict: bool) -> Option<usize> {
    let mut i = start;
    let skip = |i: &mut usize| {
        while *i < chars.len() && !strict && chars[*i] == ' ' {
            *i += 1;
        }
    };
    skip(&mut i);
    let open = *chars.get(i)?;
    if !(open == '(' || (!strict && open == '[')) {
        return None;
    }
    i += 1;
    skip(&mut i);
    let digits = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits {
        return None;
    }
    skip(&mut i);
    let close = *chars.get(i)?;
    if !(close == ')' || (!strict && close == ']')) {
        return None;
    }
    Some(i + 1)
}

fn paren_number_end(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start + 1;
    while i < chars.len() && chars[i] == ' ' {
        i += 1;
    }
    let digits = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits {
        return None;
    }
    while i < chars.len() && chars[i] == ' ' {
        i += 1;
    }
    (chars.get(i) == Some(&')')).then_some(i + 1)
}

/// Rewrites near-miss marker endings (`][1)`, `] (1)`, `](1]`) as `](1)`
/// so the element they name is restored in place.
fn repair_markers(markdown: &str) -> String {
    let chars: Vec<char> = markdown.chars().collect();
    let mut out = String::with_capacity(markdown.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ']'
            && let Some(end) = marker_ref_end(&chars, i + 1, false)
        {
            let digits: String = chars[i + 1..end]
                .iter()
                .filter(|c| c.is_ascii_digit())
                .collect();
            out.push_str("](");
            out.push_str(&digits);
            out.push(')');
            i = end;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Removes what is left of markers the model broke beyond repair: stray
/// `[`, `]`, `![`, `[0]`, `(0)`. Only done when the source line had no such
/// characters of its own.
fn strip_marker_debris(text: &str, brackets: bool, paren_refs: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if brackets {
            if c == '!' && chars.get(i + 1) == Some(&'[') {
                i += 1;
                continue;
            }
            if c == '[' || c == ']' {
                // `[0]`, `[0)` and the like go whole; a lone bracket alone.
                i = marker_ref_end(&chars, i, false)
                    .filter(|_| c == '[')
                    .unwrap_or(i + 1);
                continue;
            }
        }
        if paren_refs
            && c == '('
            && let Some(end) = paren_number_end(&chars, i)
        {
            i = end;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Collapses the double spaces left in text where debris was removed.
fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous_space = false;
    for c in text.chars() {
        if c == ' ' && previous_space {
            continue;
        }
        previous_space = c == ' ';
        out.push(c);
    }
    out
}

/// Escapes a leading `#`, `>`, `-`, `+`, `*`+space or `1.` so the line is
/// read as inline text, not as a heading, quote or list.
fn guard_block_syntax(line: &str) -> String {
    let trimmed = line.trim_start();
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    let after_digits = &trimmed[digits..];
    let needs_guard = trimmed.starts_with('#')
        || trimmed.starts_with('>')
        || trimmed.starts_with("- ")
        || trimmed.starts_with("+ ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("=")
        || trimmed.starts_with("    ")
        || (digits > 0 && (after_digits.starts_with(". ") || after_digits.starts_with(") ")));
    let body = if line.starts_with("    ") || line.starts_with('\t') {
        trimmed
    } else {
        line
    };
    if needs_guard && digits > 0 {
        // `1\.` is the escape for an ordered-list marker.
        let body = body.trim_start();
        format!("{}\\{}", &body[..digits], &body[digits..])
    } else if needs_guard && !trimmed.starts_with("    ") {
        format!("\\{}", body.trim_start())
    } else {
        body.to_string()
    }
}

/// Rebuilds a block from translated lines (one per original line; a line
/// that was not sent keeps its original Markdown).
pub fn rebuild_block(block: &TextBlock, translated: &[String]) -> String {
    let mut used_wrappers = vec![false; block.wrappers.len()];
    let mut used_atoms = vec![false; block.atoms.len()];
    let mut out = block.open.clone();
    for (index, line) in block.lines.iter().enumerate() {
        if index > 0
            && let Some(br) = block.breaks.get(index - 1)
        {
            out.push_str(br);
        }
        let markdown = translated.get(index).unwrap_or(line);
        out.push_str(&line_to_xhtml(
            markdown,
            line,
            block,
            &mut used_wrappers,
            &mut used_atoms,
        ));
    }
    // Elements the model dropped: atoms (images, note references) are kept
    // at the end of the block so nothing is lost.
    for (index, atom) in block.atoms.iter().enumerate() {
        if !used_atoms[index] {
            out.push_str(atom);
        }
    }
    out.push_str(&block.close);
    out
}

/// Cuts a Markdown line into parts of at most `budget` estimated tokens, at
/// sentence boundaries where possible.
pub fn split_line(line: &str, budget: usize, estimate: impl Fn(&str) -> usize) -> Vec<String> {
    use unicode_segmentation::UnicodeSegmentation;
    if estimate(line) <= budget {
        return vec![line.to_string()];
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    let push = |current: &mut String, parts: &mut Vec<String>| {
        if !current.trim().is_empty() {
            parts.push(current.trim().to_string());
        }
        current.clear();
    };
    // Burmese ends sentences with ။, which Unicode sentence rules know.
    for sentence in line.split_sentence_bounds() {
        if !current.is_empty() && estimate(&current) + estimate(sentence) > budget {
            push(&mut current, &mut parts);
        }
        if estimate(sentence) > budget {
            // A very long sentence: cut between words.
            for word in sentence.split_word_bounds() {
                if !current.is_empty() && estimate(&current) + estimate(word) > budget {
                    push(&mut current, &mut parts);
                }
                current.push_str(word);
            }
        } else {
            current.push_str(sentence);
        }
    }
    push(&mut current, &mut parts);
    parts
}

/// Joins translated parts of one line. Scripts written without spaces
/// between sentences (Chinese, Japanese, Thai, Khmer) are joined directly.
pub fn join_parts(parts: &[String], target_language: &str) -> String {
    let primary = target_language
        .trim()
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let separator = if matches!(primary.as_str(), "zh" | "ja" | "th" | "km") {
        ""
    } else {
        " "
    };
    parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

/// Joins pieces whose blocks were translated into the chapter body.
pub fn rebuild(pieces: &[Piece], translations: &[Vec<String>]) -> String {
    let mut out = String::new();
    let mut block_index = 0;
    for piece in pieces {
        match piece {
            Piece::Keep(markup) => out.push_str(markup),
            Piece::Block(block) => {
                let lines = translations
                    .get(block_index)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                out.push_str(&rebuild_block(block, lines));
                block_index += 1;
            }
        }
    }
    out
}

/// Strips anything a model adds around one translated line: surrounding
/// whitespace and line breaks.
pub fn clean_output(text: &str) -> String {
    collapse_newlines(text.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(pieces: &[Piece]) -> Vec<&TextBlock> {
        pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Block(block) => Some(block),
                Piece::Keep(_) => None,
            })
            .collect()
    }

    fn identity(html: &str) -> String {
        let pieces = segment(html).unwrap();
        let lines: Vec<Vec<String>> = blocks(&pieces)
            .iter()
            .map(|block| block.lines.clone())
            .collect();
        rebuild(&pieces, &lines)
    }

    #[test]
    fn paragraphs_become_markdown_lines_and_markup_is_kept() {
        let html = "<h1 id=\"c1\">Chapter <em>One</em></h1>\n<p class=\"x\">A <strong>bold</strong> <a href=\"n.xhtml#1\">link</a>.</p>";
        let pieces = segment(html).unwrap();
        let found = blocks(&pieces);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].open, "<h1 id=\"c1\">");
        assert_eq!(found[0].lines, vec!["Chapter *One*"]);
        assert_eq!(found[1].lines, vec!["A **bold** [link](0)."]);
        assert_eq!(found[1].wrappers[0].0, "<a href=\"n.xhtml#1\">");
        assert_eq!(identity(html), html);
    }

    #[test]
    fn translated_lines_come_back_inside_original_tags() {
        let html = "<p class=\"x\">A <a href=\"n.xhtml#1\">note</a> here.</p>";
        let pieces = segment(html).unwrap();
        let out = rebuild(&pieces, &[vec!["ဤနေရာတွင် [မှတ်ချက်](0) ရှိသည်။".to_string()]]);
        assert_eq!(
            out,
            "<p class=\"x\">ဤနေရာတွင် <a href=\"n.xhtml#1\">မှတ်ချက်</a> ရှိသည်။</p>"
        );
    }

    #[test]
    fn images_and_note_references_are_never_lost() {
        let html =
            "<p>Text<sup><a href=\"#n1\">1</a></sup> and <img src=\"a.png\" alt=\"\"/> end.</p>";
        let pieces = segment(html).unwrap();
        let block = blocks(&pieces)[0];
        assert_eq!(block.lines, vec!["Text![](0) and ![](1) end."]);
        // The model dropped both references: they come back at the end.
        let out = rebuild(&pieces, &[vec!["Texto y fin.".to_string()]]);
        assert_eq!(
            out,
            "<p>Texto y fin.<sup><a href=\"#n1\">1</a></sup><img src=\"a.png\" alt=\"\"/></p>"
        );
    }

    #[test]
    fn line_breaks_split_a_block_into_lines() {
        let html = "<p>First line<br/>Second line</p>";
        let pieces = segment(html).unwrap();
        assert_eq!(blocks(&pieces)[0].lines, vec!["First line", "Second line"]);
        assert_eq!(identity(html), html);
        let out = rebuild(&pieces, &[vec!["Uno".into(), "Dos".into()]]);
        assert_eq!(out, "<p>Uno<br/>Dos</p>");
    }

    #[test]
    fn containers_tables_and_code_are_kept() {
        let html = "<section><div><p>One</p><p>Two</p></div></section><table><tr><td>Cell</td><td>3</td></tr></table><pre>code here</pre><hr/>";
        let pieces = segment(html).unwrap();
        let found = blocks(&pieces);
        let lines: Vec<_> = found.iter().map(|block| block.lines[0].as_str()).collect();
        assert_eq!(lines, vec!["One", "Two", "Cell"]);
        assert_eq!(identity(html), html);
    }

    #[test]
    fn markdown_characters_in_source_text_stay_text() {
        let html = "<p>2 * 3 = 6 and a_b [x] #1</p>";
        let pieces = segment(html).unwrap();
        let line = blocks(&pieces)[0].lines[0].clone();
        assert_eq!(identity(html), html);
        let out = rebuild(&pieces, &[vec![line]]);
        assert_eq!(out, html);
        let list_like = "<p>1. Not a list</p>";
        assert_eq!(identity(list_like), list_like);
        let entities = "<p>Fish &amp; chips &lt;3</p>";
        assert_eq!(identity(entities), entities);
    }

    #[test]
    fn mixed_content_beside_blocks_is_translated() {
        let html = "<div>Loose text<p>Para</p></div>";
        let pieces = segment(html).unwrap();
        let lines: Vec<_> = blocks(&pieces)
            .iter()
            .map(|block| block.lines[0].clone())
            .collect();
        assert_eq!(lines, vec!["Loose text", "Para"]);
        assert_eq!(identity(html), html);
    }

    #[test]
    fn whitespace_and_number_only_blocks_are_not_sent() {
        let html = "<p>  </p><p>* * *</p><p>12</p>";
        let pieces = segment(html).unwrap();
        assert!(blocks(&pieces).is_empty());
        assert_eq!(identity(html), html);
    }

    #[test]
    fn long_lines_split_at_sentences() {
        let line = "One two three. Four five six. Seven eight nine.";
        let parts = split_line(line, 4, |text| text.split_whitespace().count());
        assert_eq!(
            parts,
            vec!["One two three.", "Four five six.", "Seven eight nine."]
        );
        assert_eq!(join_parts(&parts, "my"), line);
        assert_eq!(
            join_parts(&["你好。".into(), "再见。".into()], "zh-Hans"),
            "你好。再见。"
        );
    }

    #[test]
    fn leading_and_trailing_whitespace_stays_in_markup() {
        let html = "<p>\n  Indented text\n</p>";
        let pieces = segment(html).unwrap();
        let block = blocks(&pieces)[0];
        assert_eq!(block.lines, vec!["Indented text"]);
        assert_eq!(identity(html), html);
    }

    #[test]
    fn dropped_link_keeps_its_translated_text() {
        let html = "<p>See <a href=\"x\">here</a>.</p>";
        let pieces = segment(html).unwrap();
        let out = rebuild(&pieces, &[vec!["Ver aquí.".into()]]);
        assert_eq!(out, "<p>Ver aquí.</p>");
    }

    #[test]
    fn model_added_html_is_escaped() {
        let html = "<p>Hello</p>";
        let pieces = segment(html).unwrap();
        let out = rebuild(&pieces, &[vec!["<script>x</script> Hola".into()]]);
        assert!(!out.contains("<script>"));
    }

    #[test]
    fn mangled_markers_are_repaired_or_removed() {
        let html = "<p>He said <img src=\"a.png\" alt=\"\"/> and <a href=\"x\">left</a> now.</p>";
        let pieces = segment(html).unwrap();
        assert_eq!(
            blocks(&pieces)[0].lines,
            vec!["He said ![](0) and [left](0) now."]
        );
        // `![][0)` and `[…][0)` are near misses: restored in place.
        let out = rebuild(&pieces, &[vec!["သူ ![][0) ပြီး [ထွက်](0] သွားသည်။".into()]]);
        assert_eq!(
            out,
            "<p>သူ <img src=\"a.png\" alt=\"\"/> ပြီး <a href=\"x\">ထွက်</a> သွားသည်။</p>"
        );
    }

    #[test]
    fn marker_debris_does_not_reach_the_translation() {
        let html = "<p>People <img src=\"a.png\" alt=\"\"/> rose.</p>";
        let pieces = segment(html).unwrap();
        let out = rebuild(
            &pieces,
            &[vec!["လူတွေက ](0)![[[0][0)နေထွက်တဲ့ [“ကောင်းပြီ” [0]".into()]],
        );
        assert_eq!(
            out,
            "<p>လူတွေက နေထွက်တဲ့ “ကောင်းပြီ”<img src=\"a.png\" alt=\"\"/></p>"
        );
    }

    #[test]
    fn source_brackets_and_numbers_survive_cleanup() {
        let html = "<p>See [sic] and (1) here.</p>";
        let pieces = segment(html).unwrap();
        let out = rebuild(&pieces, &[vec!["[sic] နှင့် (1) ကြည့်ပါ။".into()]]);
        assert_eq!(out, "<p>[sic] နှင့် (1) ကြည့်ပါ။</p>");
    }
}

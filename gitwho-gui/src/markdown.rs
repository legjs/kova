//! Markdown rendering for the file preview, GitHub-style.
//!
//! A repository opens on its README, and a README shown as raw text is a
//! README the user has to parse themselves. This renders the constructs a
//! project README actually uses -- headings, lists, quotes, code blocks,
//! inline emphasis and links -- into CPUI's rich text. What it does not
//! render is left as the text it came from: half-rendered markdown that
//! *hides* its own source is wrong-and-quiet (R8), and visible source is
//! merely unrendered.
//!
//! The parser is written by hand and deliberately small: a README is not
//! a CommonMark conformance test, and a dependency that pulls in a full
//! AST for six constructs is weight the preview does not need.

use cpui::{IconName, Ui};

/// A block of the document: one thing the renderer draws on its own.
#[derive(Debug, PartialEq)]
enum Block {
    /// `#` to `######`, and its text.
    Heading(u8, String),
    /// A paragraph, of lines joined.
    Paragraph(String),
    /// A list item: its indent level, its marker (· or the number), and
    /// its text. A task item carries its checkbox state.
    ListItem {
        level: usize,
        marker: String,
        task: Option<bool>,
        text: String,
    },
    /// `> quote`, of lines joined.
    Quote(String),
    /// A fenced code block: its lines, and the language after the fence.
    Code(String, Vec<String>),
    /// A table: its header row, its alignment per column, and its body
    /// rows. Rendered with a rule under the header, as GitHub does.
    Table {
        header: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    /// An image: its alt text and its source. A local path is shown as
    /// the picture; a remote url is shown as the link it is, because a
    /// preview that fetches the network is a preview that reaches out
    /// with credentials it was never given (R10).
    Image { alt: String, source: String },
    /// `---`, the rule.
    Rule,
}

/// Renders `lines` as markdown into the pane.
///
/// Returns the local file a link pointed at, when one was clicked: a
/// README's relative links (`docs/INSTALL.md`) open inside the app, as
/// GitHub's own READMEs navigate; only real urls go to the browser.
pub fn render(
    ui: &mut Ui<'_>,
    lines: &[String],
    repo: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    let theme = ui.theme();
    let blocks = parse(lines);
    let mut opened = None;
    let pane = ui
        .scroll()
        .w_fill()
        .h_fill()
        .px(10)
        .py(12)
        .gap(10)
        .children_with_response(|ui| {
            for block in blocks {
                match block {
                    Block::Heading(level, text) => {
                        let size = match level {
                            1 => 22.0,
                            2 => 18.0,
                            3 => 15.0,
                            _ => 13.0,
                        };
                        ui.rich_text::<String>(|t| {
                            inline(t, &text, true);
                        })
                        .text_size(size);
                        // GitHub's own underline: h1 and h2 carry a rule under
                        // them, which is what makes a README's sections read as
                        // sections rather than large text.
                        if level <= 2 {
                            ui.row().w_fill().h(1.0).bg(theme.border);
                        }
                    }
                    Block::Paragraph(text) => {
                        if let Some(path) = render_linked(ui, &text, repo) {
                            opened = Some(path);
                        }
                    }
                    Block::ListItem {
                        level,
                        marker,
                        task,
                        text,
                    } => {
                        ui.row().w_fill().gap(8).items_start().children(|ui| {
                            // The indent: one step per level, in from the
                            // list's own edge.
                            ui.column().w((level * 16) as f32);
                            // The task's checkbox, drawn as a mark -- a
                            // README's task list is a status, not a form.
                            match task {
                                Some(done) => {
                                    let (icon, colour) = if done {
                                        (IconName::Check, theme.success)
                                    } else {
                                        (IconName::Circle, theme.muted_foreground)
                                    };
                                    ui.icon(icon).text_color(colour);
                                }
                                None => {
                                    ui.text(marker.clone()).text_color(theme.accent).text_sm();
                                }
                            }
                            if let Some(path) = render_linked(ui, &text, repo) {
                                opened = Some(path);
                            }
                        });
                    }
                    Block::Quote(text) => {
                        ui.row().w_fill().gap(8).items_start().children(|ui| {
                            ui.column().w(3.0).rounded(2.0).bg(theme.border_strong);
                            ui.rich_text::<String>(|t| {
                                inline(t, &text, false);
                            })
                            .muted()
                            .w_fill();
                        });
                    }
                    Block::Code(language, code) => {
                        render_code(ui, &language, &code);
                    }
                    Block::Table { header, rows } => {
                        render_table(ui, &header, &rows);
                    }
                    Block::Image { alt, source } => {
                        render_image(ui, &alt, &source, repo);
                    }
                    Block::Rule => {
                        ui.row().w_fill().h(1.0).bg(theme.border);
                    }
                }
            }
        });
    crate::widgets::boost_wheel_scroll(ui, &pane.1, 3.0);
    opened
}

/// A paragraph with its links live: the runs are built, and a clicked
/// link opens -- a relative path in the app (the file exists in the
/// repository), a real url in the browser, as GitHub's README does.
fn render_linked(
    ui: &mut Ui<'_>,
    text: &str,
    repo: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    let opened = ui
        .rich_text::<String>(|t| {
            inline(t, text, false);
        })
        .w_fill()
        .clicked_key();
    let url = opened?;
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
        // macOS only, as the GUI is; a failure to spawn is the OS's to say.
        std::process::Command::new("open").arg(&url).spawn().ok();
        return None;
    }
    local_link_target(&url, repo?)
}

/// The file a repository-relative link points at: `docs/INSTALL.md`,
/// `./Cargo.toml`; the anchor of `#section` is dropped, and a target
/// that does not exist is not opened -- quietly opening nothing is
/// better than opening the wrong file (R8). `None` for an empty target.
pub fn local_link_target(url: &str, repo: &std::path::Path) -> Option<std::path::PathBuf> {
    let without_anchor = url.split('#').next().unwrap_or(url);
    let relative = without_anchor.trim_start_matches("./");
    if relative.is_empty() {
        return None;
    }
    let target = repo.join(relative);
    target.exists().then_some(target)
}

/// A code block: the highlighter's answer, line by line, on the paper,
/// with the language named at its top right and the line numbers in a
/// gutter -- the preview is a viewer, and a viewer that counts lines is
/// one that can be pointed at ("look at line 40").
fn render_code(ui: &mut Ui<'_>, language: &str, code: &[String]) {
    let theme = ui.theme();
    let dark = theme.is_dark();
    let paper = crate::highlight::background(dark);
    let file_name = format!("snippet.{language}");
    ui.column()
        .w_fill()
        .p(10)
        .gap(2)
        .rounded(theme.radius)
        .bg(paper)
        .children(|ui| {
            if !language.is_empty() {
                ui.row().w_fill().children(|ui| {
                    ui.spacer();
                    ui.text(language).text_size(11.0).muted().mono();
                });
            }
            for (index, line) in code.iter().enumerate() {
                let highlighted = crate::highlight::line_for(dark, &file_name, index, code);
                ui.row().w_fill().gap(10).children(|ui| {
                    ui.text(format!("{:>3}", index + 1))
                        .mono()
                        .muted()
                        .text_size(11.0);
                    match highlighted {
                        Some(styled) => {
                            ui.rich_text::<()>(|t| {
                                for (text, colour) in styled.runs {
                                    t.text(text).text_color(colour).mono();
                                }
                            });
                        }
                        None => {
                            ui.text(line.as_str()).mono().text_sm();
                        }
                    }
                });
            }
        });
}

/// A table: the header row on the muted ground, a rule under it, and the
/// body rows separated by hairlines -- GitHub's own table, which is the
/// one a README's reader has already learned.
fn render_table(ui: &mut Ui<'_>, header: &[String], rows: &[Vec<String>]) {
    let theme = ui.theme();
    let columns = header.len();
    ui.column()
        .w_fill()
        .border(1.0, theme.border)
        .rounded(theme.radius)
        .children(|ui| {
            for (row_index, row) in std::iter::once(&header.to_vec())
                .chain(rows.iter())
                .enumerate()
            {
                if row_index == 1 {
                    // The rule under the header.
                    ui.row().w_fill().h(2.0).bg(theme.border);
                }
                ui.row().w_fill().children(|ui| {
                    for column in 0..columns {
                        let cell = row.get(column).map(String::as_str).unwrap_or("");
                        let is_header = row_index == 0;
                        ui.column().w_fill().p(8).children(|ui| {
                            ui.rich_text::<String>(|t| {
                                inline(t, cell, is_header);
                            })
                            .text_sm();
                        });
                        if column + 1 < columns {
                            ui.column().w(1.0).h_fill().bg(theme.border);
                        }
                    }
                });
            }
        });
}

/// An image: a repository-relative local path is decoded (PNG or JPEG)
/// and shown; a remote url is never fetched (R10) and is shown as the link
/// it is, opened in the browser on a click.
fn render_image(ui: &mut Ui<'_>, alt: &str, source: &str, repo: Option<&std::path::Path>) {
    let theme = ui.theme();
    let remote = source.starts_with("http://") || source.starts_with("https://");
    let shown = if remote {
        None
    } else {
        let path = if std::path::Path::new(source).is_absolute() {
            std::path::PathBuf::from(source)
        } else if let Some(repo) = repo {
            repo.join(source)
        } else {
            std::path::PathBuf::from(source)
        };
        std::fs::read(path).ok().and_then(|bytes| {
            if bytes.starts_with(&[0xff, 0xd8]) {
                cpui::Bitmap::from_jpeg(&bytes).ok()
            } else {
                cpui::Bitmap::from_png(&bytes).ok()
            }
        })
    };
    match shown {
        Some(bitmap) => {
            ui.image(&bitmap).w(480.0);
        }
        None => {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.icon(cpui::IconName::Image)
                    .text_color(theme.muted_foreground);
                if remote {
                    let opened = ui
                        .rich_text::<String>(|t| {
                            t.link(format!("{alt}（{source}）"), source.to_string());
                        })
                        .clicked_key();
                    if let Some(url) = opened {
                        if url.starts_with("http://") || url.starts_with("https://") {
                            std::process::Command::new("open").arg(&url).spawn().ok();
                        }
                    }
                } else {
                    ui.text(format!("{alt}（{source}）"))
                        .muted()
                        .text_size(12.0)
                        .truncate();
                }
                let _ = theme;
            });
        }
    }
}

/// The inline constructs of one line: code spans, bold/italic/strike,
/// links and inline images (as links), autolinks, bare urls, simple HTML
/// tags (stripped, `<br>` a newline) and entities. A marker that does not
/// form a complete construct is copied literally instead of swallowing
/// the rest of the line, so one unmatched bracket does not blank out the
/// remaining formatting (R8).
fn inline(t: &mut cpui::RichTextUi<'_, '_, String>, text: &str, bold: bool) {
    let mut rest = text;
    while !rest.is_empty() {
        // Find the earliest complete construct.
        #[derive(Clone, Copy)]
        enum Hit {
            Code(usize, usize),
            Bold(usize, usize, usize),
            Italic(usize, usize),
            Strike(usize, usize),
            Link(usize, usize, usize),
            BareUrl(usize, usize),
            Html(usize, usize),
            Escape(usize),
        }
        let mut hit: Option<(usize, Hit)> = None;
        let mut consider = |at: usize, candidate: Hit| {
            if hit.as_ref().is_none_or(|(best, _)| at < *best) {
                hit = Some((at, candidate));
            }
        };
        if let Some(at) = rest.find('`') {
            if let Some(close) = rest[at + 1..].find('`') {
                if close > 0 {
                    consider(at, Hit::Code(at + 1, at + 1 + close));
                }
            }
        }
        for marker_len in [3usize, 2usize] {
            let marker = if marker_len == 3 { "***" } else { "**" };
            if let Some(at) = rest.find(marker) {
                if let Some(close) = rest[at + marker_len..].find(marker) {
                    if close > 0 {
                        consider(
                            at,
                            Hit::Bold(at + marker_len, at + marker_len + close, marker_len),
                        );
                    }
                }
            }
        }
        if let Some(at) = rest.find("__") {
            if let Some(close) = rest[at + 2..].find("__") {
                if close > 0
                    && (at == 0
                        || !rest[..at]
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_alphanumeric()))
                {
                    consider(at, Hit::Bold(at + 2, at + 2 + close, 2));
                }
            }
        }
        if let Some(at) = rest.find("~~") {
            if let Some(close) = rest[at + 2..].find("~~") {
                if close > 0 {
                    consider(at, Hit::Strike(at + 2, at + 2 + close));
                }
            }
        }
        for (marker, ch) in [('*', '*'), ('_', '_')] {
            if let Some(at) = rest.find(marker) {
                let after_ok = rest[at + 1..]
                    .chars()
                    .next()
                    .is_some_and(|c| !c.is_whitespace() && c != marker);
                if after_ok {
                    if let Some(close) = rest[at + 1..].find(ch) {
                        let close_at = at + 1 + close;
                        let not_bold = !rest[close_at..].starts_with(ch);
                        let boundary_ok = ch == '*'
                            || rest[close_at + 1..]
                                .chars()
                                .next()
                                .is_none_or(|c| !c.is_alphanumeric());
                        let before_ok = at == 0
                            || rest[..at]
                                .chars()
                                .next_back()
                                .is_none_or(|c| !c.is_alphanumeric());
                        if close > 0 && not_bold && boundary_ok && before_ok {
                            consider(at, Hit::Italic(at + 1, close_at));
                        }
                    }
                }
            }
        }
        if let Some(at) = rest.find("![") {
            if let Some((_, _, after)) = find_image(&rest[at..]) {
                let consumed = rest[at..].len() - after.len();
                consider(at, Hit::Link(at, at + consumed, 1));
            }
        }
        if let Some(at) = rest.find('[') {
            if let Some((_, _, _, after)) = find_linked_image(&rest[at..]) {
                let consumed = rest[at..].len() - after.len();
                consider(at, Hit::Link(at, at + consumed, 2));
            }
            if let Some((_, _, after)) = find_link(&rest[at..]) {
                let consumed = rest[at..].len() - after.len();
                consider(at, Hit::Link(at, at + consumed, 0));
            }
        }
        if let Some(at) = rest.find("http://").or_else(|| rest.find("https://")) {
            let tail = &rest[at..];
            let end = tail
                .char_indices()
                .find(|(_, c)| c.is_whitespace() || matches!(c, '<' | '>' | '"' | ')' | ']'))
                .map(|(idx, _)| idx)
                .unwrap_or(tail.len());
            let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
            if url.len() > "https://".len() {
                consider(at, Hit::BareUrl(at, at + url.len()));
            }
        }
        if let Some(at) = rest.find('<') {
            if let Some(close) = rest[at..].find('>') {
                consider(at, Hit::Html(at, at + close + 1));
            }
        }
        if let Some(at) = rest.find('\\') {
            if rest[at + 1..].chars().next().is_some() {
                consider(at, Hit::Escape(at));
            }
        }

        let Some((at, hit)) = hit else {
            t.text(decode_entities(rest)).font_bold_if(bold);
            break;
        };
        if at > 0 {
            t.text(decode_entities(&rest[..at])).font_bold_if(bold);
        }
        match hit {
            Hit::Code(start, end) => {
                t.code(&rest[start..end]);
                rest = &rest[end + 1..];
            }
            Hit::Bold(start, end, marker_len) => {
                let inner = &rest[start..end];
                if marker_len == 3 {
                    t.text(decode_entities(inner)).italic().font_bold();
                } else {
                    t.text(decode_entities(inner)).font_bold();
                }
                rest = &rest[end + marker_len..];
            }
            Hit::Italic(start, end) => {
                t.text(decode_entities(&rest[start..end])).italic();
                rest = &rest[end + 1..];
            }
            Hit::Strike(start, end) => {
                t.text(decode_entities(&rest[start..end])).line_through();
                rest = &rest[end + 2..];
            }
            Hit::Link(start, end, kind) => {
                let link = &rest[start..end];
                if kind == 1 {
                    if let Some((alt, source, _)) = find_image(link) {
                        let label = if alt.is_empty() { source } else { alt };
                        t.link(label, source.to_string()).font_bold_if(bold);
                    }
                } else if kind == 2 {
                    if let Some((alt, source, url, _)) = find_linked_image(link) {
                        let label = if alt.is_empty() { source } else { alt };
                        t.link(label, url.to_string()).font_bold_if(bold);
                    }
                } else if let Some((label, url, _)) = find_link(link) {
                    t.link(decode_entities(label), url.to_string())
                        .font_bold_if(bold);
                }
                rest = &rest[end..];
            }
            Hit::BareUrl(start, end) => {
                let url = &rest[start..end];
                t.link(url, url.to_string()).font_bold_if(bold);
                rest = &rest[end..];
            }
            Hit::Html(start, end) => {
                let tag = &rest[start..end];
                if tag.eq_ignore_ascii_case("<br>")
                    || tag.eq_ignore_ascii_case("<br/>")
                    || tag.eq_ignore_ascii_case("<br />")
                {
                    t.text("\n").font_bold_if(bold);
                } else if tag.starts_with("<http://")
                    || tag.starts_with("<https://")
                    || tag.starts_with("<mailto:")
                {
                    let url = &tag[1..tag.len() - 1];
                    t.link(url, url.to_string()).font_bold_if(bold);
                }
                // Other tags are markup, not content: dropped.
                rest = &rest[end..];
            }
            Hit::Escape(at) => {
                let escaped: String = rest[at + 1..].chars().take(1).collect();
                t.text(escaped).font_bold_if(bold);
                rest = &rest[at
                    + 1
                    + rest[at + 1..]
                        .chars()
                        .next()
                        .map(char::len_utf8)
                        .unwrap_or(0)..];
            }
        }
    }
}

/// Decodes the HTML entities READMEs actually use.
fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// A run's weight, when the whole line is a heading.
trait RunBold {
    fn font_bold_if(self, bold: bool) -> Self;
}

impl RunBold for cpui::TextRun<'_> {
    fn font_bold_if(self, bold: bool) -> Self {
        if bold {
            self.font_bold()
        } else {
            self
        }
    }
}

/// `[label](url)` at the start of `text`, or `None`.
///
/// Returns the label, the url, and the text after the construct.
fn find_link(text: &str) -> Option<(&str, &str, &str)> {
    let rest = text.strip_prefix('[')?;
    let label_end = rest.find("](")?;
    let label = &rest[..label_end];
    let url_rest = &rest[label_end + 2..];
    let url_end = url_rest.find(')')?;
    let url = url_rest[..url_end].split_whitespace().next().unwrap_or("");
    if url.is_empty() {
        return None;
    }
    Some((label, url, &url_rest[url_end + 1..]))
}

/// `![alt](source)` at the start of `text`, or `None`.
///
/// Returns the alt, the source, and the text after the construct.
fn find_image(text: &str) -> Option<(&str, &str, &str)> {
    let rest = text.strip_prefix("![")?;
    let alt_end = rest.find("](")?;
    let alt = &rest[..alt_end];
    let source_rest = &rest[alt_end + 2..];
    let source_end = source_rest.find(')')?;
    let source = source_rest[..source_end]
        .split_whitespace()
        .next()
        .unwrap_or("");
    if source.is_empty() {
        return None;
    }
    Some((alt, source, &source_rest[source_end + 1..]))
}

/// `[![alt](img)](url)` at the start of `text`: alt, image, url, rest.
fn find_linked_image(text: &str) -> Option<(&str, &str, &str, &str)> {
    let rest = text.strip_prefix("[![")?;
    let alt_end = rest.find("](")?;
    let alt = &rest[..alt_end];
    let source_rest = &rest[alt_end + 2..];
    let source_end = source_rest.find(')')?;
    let source = source_rest[..source_end]
        .split_whitespace()
        .next()
        .unwrap_or("");
    let after_image = &source_rest[source_end + 1..];
    let url_rest = after_image.strip_prefix("](")?;
    let url_end = url_rest.find(')')?;
    let url = url_rest[..url_end].split_whitespace().next().unwrap_or("");
    if source.is_empty() || url.is_empty() {
        return None;
    }
    Some((alt, source, url, &url_rest[url_end + 1..]))
}

/// The blocks of `lines`.
fn parse(lines: &[String]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut quote: Vec<String> = Vec::new();
    let mut code: Option<(String, Vec<String>)> = None;
    let mut table: Option<(Vec<String>, Vec<Vec<String>>)> = None;
    let mut in_html_comment = false;

    /// The cells of a table row: split on `|`, trimmed, leading/trailing
    /// pipes dropped.
    fn cells(line: &str) -> Vec<String> {
        line.trim()
            .trim_start_matches('|')
            .trim_end_matches('|')
            .split('|')
            .map(|cell| cell.trim().to_string())
            .collect()
    }

    /// Whether a line is a table's rule row: `| --- | :---: |` or
    /// `--- | ---`.
    fn is_table_rule(line: &str) -> bool {
        let trimmed = line.trim();
        if !trimmed.contains('|') || !trimmed.contains('-') {
            return false;
        }
        let cells = trimmed
            .trim_start_matches('|')
            .trim_end_matches('|')
            .split('|');
        let mut count = 0;
        for cell in cells {
            let cell = cell.trim();
            if cell.is_empty() {
                continue;
            }
            if !cell.starts_with('-') || !cell.trim_start_matches('-').trim_matches(':').is_empty()
            {
                return false;
            }
            count += 1;
        }
        count > 0
    }

    fn flush_paragraph(paragraph: &mut Vec<String>, blocks: &mut Vec<Block>) {
        if paragraph.is_empty() {
            return;
        }
        let mut text = String::new();
        for (index, line) in paragraph.iter().enumerate() {
            let hard_break = line.ends_with("  ") || line.ends_with('\\');
            let line = line.trim_end_matches('\\').trim_end();
            if index > 0 {
                if paragraph[index - 1].ends_with("  ") || paragraph[index - 1].ends_with('\\') {
                    text.push('\n');
                } else {
                    text.push(' ');
                }
            }
            text.push_str(line);
            let _ = hard_break;
        }
        blocks.push(Block::Paragraph(text));
        paragraph.clear();
    }

    fn flush_quote(quote: &mut Vec<String>, blocks: &mut Vec<Block>) {
        if !quote.is_empty() {
            blocks.push(Block::Quote(quote.join(" ")));
            quote.clear();
        }
    }

    fn flush_table(table: &mut Option<(Vec<String>, Vec<Vec<String>>)>, blocks: &mut Vec<Block>) {
        if let Some((header, rows)) = table.take() {
            blocks.push(Block::Table { header, rows });
        }
    }

    fn flush(paragraph: &mut Vec<String>, quote: &mut Vec<String>, blocks: &mut Vec<Block>) {
        flush_paragraph(paragraph, blocks);
        flush_quote(quote, blocks);
    }

    for line in lines {
        // Inside a fenced code block, only the closing fence matters.
        if let Some((language, code_lines)) = code.as_mut() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                blocks.push(Block::Code(language.clone(), std::mem::take(code_lines)));
                code = None;
            } else {
                code_lines.push(line.clone());
            }
            continue;
        }
        let trimmed = line.trim();
        // HTML comments: skipped whole, including across lines.
        if in_html_comment {
            if line.contains("-->") {
                in_html_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !line.contains("-->") {
                in_html_comment = true;
            }
            continue;
        }
        // A table ends at the first line that is not a `|` row.
        if table.is_some() && !trimmed.starts_with('|') {
            flush_table(&mut table, &mut blocks);
        }
        if trimmed.is_empty() {
            flush(&mut paragraph, &mut quote, &mut blocks);
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            flush(&mut paragraph, &mut quote, &mut blocks);
            let language = trimmed.trim_start_matches(['`', '~']).trim().to_string();
            code = Some((language, Vec::new()));
            continue;
        }
        // ATX heading: 1–6 hashes followed by a space or the end of line.
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes)
            && (trimmed.len() == hashes || trimmed[hashes..].starts_with(' '))
        {
            let text = trimmed[hashes..]
                .trim()
                .trim_end_matches('#')
                .trim()
                .to_string();
            flush(&mut paragraph, &mut quote, &mut blocks);
            blocks.push(Block::Heading(hashes as u8, text));
            continue;
        }
        // Setext heading: a paragraph line underlined with === or ---.
        if !paragraph.is_empty()
            && !trimmed.contains('|')
            && trimmed.chars().count() >= 2
            && (trimmed.chars().all(|c| c == '=') || trimmed.chars().all(|c| c == '-'))
        {
            let level = if trimmed.starts_with('=') { 1 } else { 2 };
            let text = paragraph.join(" ");
            paragraph.clear();
            flush_quote(&mut quote, &mut blocks);
            blocks.push(Block::Heading(level, text));
            continue;
        }
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            flush(&mut paragraph, &mut quote, &mut blocks);
            blocks.push(Block::Rule);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            flush_paragraph(&mut paragraph, &mut blocks);
            quote.push(rest.trim().to_string());
            continue;
        }
        // A list item: bullet or number, with a task checkbox maybe.
        let list_marker = ["- ", "* ", "+ "]
            .iter()
            .find_map(|marker| trimmed.strip_prefix(marker))
            .map(|rest| ("·".to_string(), rest));
        let list = match list_marker {
            Some((marker, rest)) => Some((marker, rest)),
            None => {
                let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
                if digits > 0
                    && (trimmed[digits..].starts_with(". ") || trimmed[digits..].starts_with(") "))
                {
                    Some((format!("{}.", &trimmed[..digits]), &trimmed[digits + 2..]))
                } else {
                    None
                }
            }
        };
        if let Some((marker, rest)) = list {
            flush(&mut paragraph, &mut quote, &mut blocks);
            let level = (line.len() - line.trim_start().len()) / 2;
            let (task, text) = if let Some(after) = rest.strip_prefix("[ ] ") {
                (Some(false), after)
            } else if let Some(after) = rest
                .strip_prefix("[x] ")
                .or_else(|| rest.strip_prefix("[X] "))
            {
                (Some(true), after)
            } else {
                (None, rest)
            };
            blocks.push(Block::ListItem {
                level,
                marker,
                task,
                text: text.trim().to_string(),
            });
            continue;
        }
        // A continuation line of a list item: folded into the item.
        if line.starts_with("  ") {
            if let Some(Block::ListItem { text, .. }) = blocks.last_mut() {
                if paragraph.is_empty() && quote.is_empty() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(trimmed);
                    continue;
                }
            }
        }
        // A table starts at its rule row; the line above is the header.
        if is_table_rule(trimmed) && !paragraph.is_empty() {
            let header = paragraph
                .pop()
                .expect("the header is the last paragraph line");
            flush(&mut paragraph, &mut quote, &mut blocks);
            table = Some((cells(&header), Vec::new()));
            continue;
        }
        if let Some((_header, rows)) = table.as_mut() {
            if trimmed.starts_with('|') {
                rows.push(cells(trimmed));
                continue;
            }
        }
        // A linked image alone on its line: [![alt](img)](url).
        if trimmed.starts_with("[![") {
            if let Some((alt, source, _, rest)) = find_linked_image(trimmed) {
                flush(&mut paragraph, &mut quote, &mut blocks);
                blocks.push(Block::Image {
                    alt: alt.to_string(),
                    source: source.to_string(),
                });
                if !rest.trim().is_empty() {
                    paragraph.push(rest.trim().to_string());
                }
                continue;
            }
        }
        // An image alone on its line: ![alt](source).
        if trimmed.starts_with("![") {
            if let Some((alt, source, rest)) = find_image(trimmed) {
                flush(&mut paragraph, &mut quote, &mut blocks);
                blocks.push(Block::Image {
                    alt: alt.to_string(),
                    source: source.to_string(),
                });
                if !rest.trim().is_empty() {
                    paragraph.push(rest.trim().to_string());
                }
                continue;
            }
        }
        paragraph.push(trimmed.to_string());
    }
    flush(&mut paragraph, &mut quote, &mut blocks);
    flush_table(&mut table, &mut blocks);
    if let Some((language, code_lines)) = code {
        blocks.push(Block::Code(language, code_lines));
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blocks of a small README, as the renderer sees them.
    #[test]
    fn a_readme_parses_into_its_blocks() {
        let lines = vec![
            "# gitwho".to_string(),
            String::new(),
            "Pick the right git identity. **Automatically.**".to_string(),
            String::new(),
            "- one".to_string(),
            "- two".to_string(),
            String::new(),
            "> a quote".to_string(),
            String::new(),
            "```toml".to_string(),
            "name = \"gitwho\"".to_string(),
            "```".to_string(),
        ];
        assert_eq!(
            parse(&lines),
            vec![
                Block::Heading(1, "gitwho".to_string()),
                Block::Paragraph("Pick the right git identity. **Automatically.**".to_string()),
                Block::ListItem {
                    level: 0,
                    marker: "·".to_string(),
                    task: None,
                    text: "one".to_string(),
                },
                Block::ListItem {
                    level: 0,
                    marker: "·".to_string(),
                    task: None,
                    text: "two".to_string(),
                },
                Block::Quote("a quote".to_string()),
                Block::Code("toml".to_string(), vec!["name = \"gitwho\"".to_string()]),
            ]
        );
    }

    /// An unclosed code fence is still a code block.
    #[test]
    fn an_unclosed_fence_is_still_code() {
        let lines = vec!["```rust".to_string(), "fn main() {}".to_string()];
        assert_eq!(
            parse(&lines),
            vec![Block::Code(
                "rust".to_string(),
                vec!["fn main() {}".to_string()]
            )]
        );
    }

    /// The link scanner takes the whole construct and leaves the rest.
    #[test]
    fn a_link_is_taken_whole() {
        let (label, url, rest) =
            find_link("[read the docs](https://example.com) and more").expect("the link is found");
        assert_eq!(label, "read the docs");
        assert_eq!(url, "https://example.com");
        assert_eq!(rest, " and more");
    }

    /// A README is found at the top level, markdown preferred.
    #[test]
    fn the_readme_is_found_and_markdown_wins() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("README.txt"), "text").expect("write");
        std::fs::write(dir.path().join("Readme.md"), "# md").expect("write");
        let found = crate::files::find_readme(dir.path()).expect("a README is found");
        assert_eq!(
            found.file_name().map(|name| name.to_string_lossy()),
            Some("Readme.md".into())
        );
    }

    /// A table parses: the header from the line above the rule, the
    /// body rows from the `|` lines, and it ends where the pipes do.
    #[test]
    fn a_table_parses_header_rows_and_end() {
        let lines = vec![
            "| 命令 | 作用 |".to_string(),
            "| --- | --- |".to_string(),
            "| whoami | 我是谁 |".to_string(),
            "| doctor | 体检 |".to_string(),
            "".to_string(),
            "after the table".to_string(),
        ];
        let blocks = parse(&lines);
        assert_eq!(
            blocks[0],
            Block::Table {
                header: vec!["命令".to_string(), "作用".to_string()],
                rows: vec![
                    vec!["whoami".to_string(), "我是谁".to_string()],
                    vec!["doctor".to_string(), "体检".to_string()],
                ],
            }
        );
        assert_eq!(blocks[1], Block::Paragraph("after the table".to_string()));
    }

    /// An image parses: its alt, its source, and what follows it.
    #[test]
    fn an_image_parses_whole() {
        let (alt, source, rest) =
            find_image("![logo](docs/logo.png) and then").expect("the image is found");
        assert_eq!(alt, "logo");
        assert_eq!(source, "docs/logo.png");
        assert_eq!(rest, " and then");
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    /// A relative link resolves against the repository root; an anchor is
    /// dropped; a missing target is None, not a wrong guess.
    #[test]
    fn a_local_link_resolves_against_the_repo() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("docs")).expect("mkdir");
        std::fs::write(dir.path().join("docs/INSTALL.md"), "# install").expect("write");

        assert_eq!(
            local_link_target("docs/INSTALL.md", dir.path()),
            Some(dir.path().join("docs/INSTALL.md"))
        );
        assert_eq!(
            local_link_target("./docs/INSTALL.md", dir.path()),
            Some(dir.path().join("docs/INSTALL.md"))
        );
        assert_eq!(
            local_link_target("docs/INSTALL.md#section", dir.path()),
            Some(dir.path().join("docs/INSTALL.md"))
        );
        assert_eq!(local_link_target("docs/MISSING.md", dir.path()), None);
        assert_eq!(local_link_target("#just-an-anchor", dir.path()), None);
    }
}

#[cfg(test)]
mod richer_markdown_tests {
    use super::*;
    use cpui::{App, Context, Offscreen, Ui};

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn quotes_tables_setext_and_continuations_parse() {
        let blocks = parse(&lines(
            "> line one\n> line two\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\nHeading\n===\n\n- item\n  continued\n- [X] done\n",
        ));
        assert_eq!(blocks[0], Block::Quote("line one line two".to_string()));
        assert_eq!(
            blocks[1],
            Block::Table {
                header: vec!["a".to_string(), "b".to_string()],
                rows: vec![vec!["1".to_string(), "2".to_string()]],
            }
        );
        assert_eq!(blocks[2], Block::Heading(1, "Heading".to_string()));
        assert_eq!(
            blocks[3],
            Block::ListItem {
                level: 0,
                marker: "·".to_string(),
                task: None,
                text: "item continued".to_string(),
            }
        );
        assert_eq!(
            blocks[4],
            Block::ListItem {
                level: 0,
                marker: "·".to_string(),
                task: Some(true),
                text: "done".to_string(),
            }
        );
    }

    #[test]
    fn a_table_is_flushed_before_a_following_heading() {
        let blocks = parse(&lines("| a | b |\n| --- | --- |\n| 1 | 2 |\n\n# After\n"));
        assert!(matches!(blocks[0], Block::Table { .. }), "{blocks:?}");
        assert_eq!(blocks[1], Block::Heading(1, "After".to_string()));
    }

    #[test]
    fn html_comments_and_linked_images_parse() {
        let blocks = parse(&lines(
            "<!-- hidden\nstill hidden -->\n[![badge](badge.svg)](https://example.com)\n",
        ));
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        assert_eq!(
            blocks[0],
            Block::Image {
                alt: "badge".to_string(),
                source: "badge.svg".to_string(),
            }
        );
    }

    struct Host {
        lines: Vec<String>,
    }
    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let _ = render(ui, &self.lines, None);
        }
    }

    #[test]
    fn inline_emphasis_links_entities_and_tags_are_rendered() {
        let mut app = Host {
            lines: lines(
                "Some *italic* and **bold** and ~~gone~~ and [docs](https://example.com) &amp; <br><div>text</div>\n",
            ),
        };
        let mut ctx = Context::new(cpui::Theme::light());
        let mut target = Offscreen::new(900.0, 500.0, 1.0).expect("offscreen");
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains("italic"), "{text}");
        assert!(text.contains("bold"), "{text}");
        assert!(text.contains("gone"), "{text}");
        assert!(text.contains("docs"), "{text}");
        assert!(!text.contains("**"), "bold markers must be gone: {text}");
        assert!(!text.contains("&amp;"), "entities decoded: {text}");
        assert!(!text.contains("<div>"), "html tags stripped: {text}");
    }

    #[test]
    fn a_relative_local_image_is_decoded_from_the_repository() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A 1x1 PNG.
        let png: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0xfc, 0xcf, 0xc0, 0x50, 0x0f, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9,
            0x8c, 0x21, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        std::fs::write(dir.path().join("docs/logo.png"), png).unwrap();
        let mut ctx = Context::new(cpui::Theme::light());
        let mut target = Offscreen::new(900.0, 500.0, 1.0).expect("offscreen");
        // Render directly with the repo path so the relative image resolves.
        struct RepoHost {
            lines: Vec<String>,
            repo: std::path::PathBuf,
        }
        impl App for RepoHost {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                let _ = render(ui, &self.lines, Some(&self.repo));
            }
        }
        let mut app = RepoHost {
            lines: lines("![logo](docs/logo.png)\n"),
            repo: dir.path().to_path_buf(),
        };
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            !text.contains("docs/logo.png"),
            "a decoded image is drawn, not its fallback path: {text}"
        );
    }
}

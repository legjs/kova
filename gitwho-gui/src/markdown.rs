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
    ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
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
                    render_image(ui, &alt, &source);
                }
                Block::Rule => {
                    ui.row().w_fill().h(1.0).bg(theme.border);
                }
            }
        }
    });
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

/// An image: a local path is decoded and shown; a remote url is the link
/// it is, opened in the browser on a click.
fn render_image(ui: &mut Ui<'_>, alt: &str, source: &str) {
    let theme = ui.theme();
    // A relative path is read against the repository the preview is of;
    // the caller passes it as an absolute path when there is one.
    let shown = std::fs::read(source)
        .ok()
        .and_then(|bytes| cpui::Bitmap::from_png(&bytes).ok());
    match shown {
        Some(bitmap) => {
            ui.image(&bitmap).w(480.0);
        }
        None => {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.icon(cpui::IconName::Image)
                    .text_color(theme.muted_foreground);
                let opened = ui
                    .rich_text::<String>(|t| {
                        t.link(format!("{alt}（{source}）"), source.to_string());
                    })
                    .clicked_key();
                if let Some(url) = opened {
                    std::process::Command::new("open").arg(&url).spawn().ok();
                }
                let _ = theme;
            });
        }
    }
}

/// The inline constructs of one line: `` `code` ``, `**bold**`,
/// `*italic*`, and `[text](url)` as a link that opens in the browser.
///
/// `bold` is the heading case: every run the line holds is bold, because
/// the heading is -- CPUI styles runs, not paragraphs, so the weight is
/// applied per run as it is made.
///
/// Written as a scanner over the text, not a regex: the constructs nest
/// only one level deep in real READMEs, and a scanner that copies what it
/// does not recognise is easier to keep honest than a pattern list that
/// silently drops what it does not (R8).
fn inline(t: &mut cpui::RichTextUi<'_, '_, String>, text: &str, bold: bool) {
    let mut rest = text;
    while !rest.is_empty() {
        // The next construct, whichever comes first.
        let positions = [
            rest.find('`').map(|at| (at, b'`')),
            rest.find("**").map(|at| (at, b'*')),
            rest.find('[').map(|at| (at, b'[')),
        ];
        let Some((at, kind)) = positions.into_iter().flatten().min_by_key(|(at, _)| *at) else {
            t.text(rest).font_bold_if(bold);
            break;
        };
        if at > 0 {
            let (before, after) = rest.split_at(at);
            t.text(before).font_bold_if(bold);
            rest = after;
        }
        match kind {
            b'`' => match rest[1..].find('`') {
                Some(end) => {
                    let code = &rest[1..1 + end];
                    t.code(code);
                    rest = &rest[2 + end..];
                }
                None => {
                    t.text(rest).font_bold_if(bold);
                    break;
                }
            },
            b'*' => match rest[2..].find("**") {
                Some(end) => {
                    let bold_text = &rest[2..2 + end];
                    t.bold(bold_text);
                    rest = &rest[4 + end..];
                }
                None => {
                    t.text(rest).font_bold_if(bold);
                    break;
                }
            },
            _ => match find_link(rest) {
                Some((label, url, after)) => {
                    t.link(label, url.to_string()).font_bold_if(bold);
                    rest = after;
                }
                None => {
                    t.text(rest).font_bold_if(bold);
                    break;
                }
            },
        }
    }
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
    let label_end = rest.find(']')?;
    let label = &rest[..label_end];
    let after_label = &rest[label_end + 1..];
    let url_rest = after_label.strip_prefix('(')?;
    let url_end = url_rest.find(')')?;
    let url = &url_rest[..url_end];
    Some((label, url, &url_rest[url_end + 1..]))
}

/// `![alt](source)` at the start of `text`, or `None`.
///
/// Returns the alt, the source, and the text after the construct.
fn find_image(text: &str) -> Option<(&str, &str, &str)> {
    let rest = text.strip_prefix("![")?;
    let alt_end = rest.find(']')?;
    let alt = &rest[..alt_end];
    let after_alt = &rest[alt_end + 1..];
    let source_rest = after_alt.strip_prefix('(')?;
    let source_end = source_rest.find(')')?;
    let source = &source_rest[..source_end];
    Some((alt, source, &source_rest[source_end + 1..]))
}

/// The blocks of `lines`.
fn parse(lines: &[String]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut quote: Vec<&str> = Vec::new();
    let mut code: Option<(String, Vec<String>)> = None;
    // A table being gathered: its header cells, and its body rows. A
    // table is recognized by its second line -- the `| --- | --- |` rule
    // -- and ends at the first line that is not a `|` row.
    let mut table: Option<(Vec<String>, Vec<Vec<String>>)> = None;

    /// The cells of a table row: split on `|`, trimmed, empties at the
    /// ends dropped (the leading and trailing pipes are spelling, not
    /// cells).
    fn cells(line: &str) -> Vec<String> {
        line.trim()
            .trim_start_matches('|')
            .trim_end_matches('|')
            .split('|')
            .map(|cell| cell.trim().to_string())
            .collect()
    }

    /// Whether a line is a table's rule row: `| --- | :---: |`.
    fn is_table_rule(line: &str) -> bool {
        let trimmed = line.trim();
        trimmed.starts_with('|')
            && trimmed.ends_with('|')
            && trimmed
                .trim_start_matches('|')
                .trim_end_matches('|')
                .split('|')
                .all(|cell| {
                    let cell = cell.trim();
                    cell.starts_with('-')
                        && cell.trim_start_matches('-').trim_matches(':').is_empty()
                })
    }

    /// A paragraph or quote that was gathering is a block now.
    fn flush(paragraph: &mut Vec<&str>, quote: &mut Vec<&str>, blocks: &mut Vec<Block>) {
        if !paragraph.is_empty() {
            blocks.push(Block::Paragraph(paragraph.join(" ")));
            paragraph.clear();
        }
        if !quote.is_empty() {
            blocks.push(Block::Quote(quote.join(" ")));
            quote.clear();
        }
    }

    for line in lines {
        // Inside a code block, only the closing fence matters.
        if let Some((language, code_lines)) = code.as_mut() {
            if line.trim_start().starts_with("```") {
                blocks.push(Block::Code(language.clone(), std::mem::take(code_lines)));
                code = None;
            } else {
                code_lines.push(line.clone());
            }
            continue;
        }
        if line.trim_start().starts_with("```") {
            flush(&mut paragraph, &mut quote, &mut blocks);
            let language = line.trim()[3..].trim().to_string();
            code = Some((language, Vec::new()));
            continue;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut paragraph, &mut quote, &mut blocks);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#') {
            let level = trimmed.chars().take_while(|c| *c == '#').count() as u8;
            let text = rest.trim().to_string();
            flush(&mut paragraph, &mut quote, &mut blocks);
            blocks.push(Block::Heading(level, text));
            continue;
        }
        if trimmed == "---" || trimmed == "***" {
            flush(&mut paragraph, &mut quote, &mut blocks);
            blocks.push(Block::Rule);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            flush(&mut paragraph, &mut quote, &mut blocks);
            quote.push(rest.trim());
            continue;
        }
        // A list item: its indent (two spaces per level), its marker, and
        // its task state when it is `- [ ]` or `- [x]`.
        let list_marker = ["- ", "* ", "+ "]
            .iter()
            .find_map(|marker| trimmed.strip_prefix(marker))
            .map(|rest| ("·".to_string(), rest));
        let list = match list_marker {
            Some((marker, rest)) => Some((marker, rest)),
            None => {
                let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
                if digits > 0 && trimmed[digits..].starts_with(". ") {
                    Some((format!("{}. ", &trimmed[..digits]), &trimmed[digits + 2..]))
                } else {
                    None
                }
            }
        };
        if let Some((marker, rest)) = list {
            flush(&mut paragraph, &mut quote, &mut blocks);
            // The indent level: leading spaces on the *original* line,
            // two per level, as the writer wrote it.
            let level = line.len() - line.trim_start().len();
            let level = level / 2;
            // The task: `[ ]` unchecked, `[x]` checked.
            let (task, text) = if let Some(after) = rest.strip_prefix("[ ] ") {
                (Some(false), after)
            } else if let Some(after) = rest.strip_prefix("[x] ") {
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

        // A table: its rule row is what starts one (the header was the
        // line above, still in the paragraph), and `|` rows continue it.
        if is_table_rule(trimmed) && !paragraph.is_empty() {
            let header = paragraph
                .pop()
                .expect("the header is the last paragraph line")
                .to_string();
            flush(&mut paragraph, &mut quote, &mut blocks);
            table = Some((cells(&header), Vec::new()));
            continue;
        }
        if let Some((_header, rows)) = table.as_mut() {
            if trimmed.starts_with('|') {
                rows.push(cells(trimmed));
                continue;
            }
            // The table ended: it is a block now.
            let (header, rows) = table.take().expect("checked above");
            blocks.push(Block::Table { header, rows });
        }

        // An image alone on its line: `![alt](source)`.
        if trimmed.starts_with("![") {
            if let Some((alt, source, rest)) = find_image(trimmed) {
                flush(&mut paragraph, &mut quote, &mut blocks);
                blocks.push(Block::Image {
                    alt: alt.to_string(),
                    source: source.to_string(),
                });
                if !rest.trim().is_empty() {
                    paragraph.push(rest.trim());
                }
                continue;
            }
        }

        paragraph.push(trimmed);
    }
    flush(&mut paragraph, &mut quote, &mut blocks);
    // A table that ran to the end of the file is still a table.
    if let Some((header, rows)) = table {
        blocks.push(Block::Table { header, rows });
    }
    if let Some((language, code_lines)) = code {
        // A fence that never closed: the block is still a block, and its
        // lines are still code -- an unclosed fence is a typo, not a
        // signal to render the rest as prose (R8).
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

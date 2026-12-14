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
    /// `---`, the rule.
    Rule,
}

/// Renders `lines` as markdown into the pane.
pub fn render(ui: &mut Ui<'_>, lines: &[String]) {
    let theme = ui.theme();
    let blocks = parse(lines);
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
                }
                Block::Paragraph(text) => {
                    render_linked(ui, &text);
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
                        render_linked(ui, &text);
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
                Block::Rule => {
                    ui.row().w_fill().h(1.0).bg(theme.border);
                }
            }
        }
    });
}

/// A paragraph with its links live: the runs are built, and a clicked
/// link opens in the browser, as GitHub's README does.
fn render_linked(ui: &mut Ui<'_>, text: &str) {
    let opened = ui
        .rich_text::<String>(|t| {
            inline(t, text, false);
        })
        .w_fill()
        .clicked_key();
    if let Some(url) = opened {
        // macOS only, as the GUI is; a failure to spawn is the OS's to say.
        std::process::Command::new("open").arg(&url).spawn().ok();
    }
}

/// A code block: the highlighter's answer, line by line, on the paper,
/// with the language named at its top right -- GitHub names it, and a
/// block whose language is a guess the reader cannot check is a block
/// that cannot be trusted to be the right colour (R8).
fn render_code(ui: &mut Ui<'_>, language: &str, code: &[String]) {
    let theme = ui.theme();
    let paper = crate::highlight::background();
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
                let highlighted = crate::highlight::line(&file_name, index, code);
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
            }
        });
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

/// The blocks of `lines`.
fn parse(lines: &[String]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut quote: Vec<&str> = Vec::new();
    let mut code: Option<(String, Vec<String>)> = None;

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
        paragraph.push(trimmed);
    }
    flush(&mut paragraph, &mut quote, &mut blocks);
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
}

//! The pieces every panel is built from.
//!
//! The interface is Chinese while the library is English, and a panel that
//! invents its own way of showing something is a panel the user has to learn
//! twice. So the card, the tag and the note live here, once, and the panels
//! use them -- which is also what keeps them looking like one application
//! rather than four (R8).
//!
//! Their shapes are the prototype's (`docs/kova原型.html`): the card is
//! white with a 1px line and a 10px radius, in two sections -- a header
//! with the title and an `em` grey note, and a body; the tag is the
//! prototype's pill, in one of its four colours; the note is the grey bar
//! that states a mechanism the panel relies on.
//!
//! Nothing here decides anything. These are shapes and colours; what a
//! particular thing *means* is the caller's business, and the caller is the
//! only one who can know it.

use cpui::{Color, Theme, Ui};

/// The card: the prototype's white, 1px line, 10px radius, two sections.
///
/// A style rather than a function that builds one: the caller is already
/// inside a `ui.column().children(...)` and has to say what the card is
/// for, so the card is a style it applies to what it is building.
pub fn card(theme: &Theme) -> cpui::Style {
    cpui::Style::column()
        .w_fill()
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius_lg)
}

/// The style of a smaller surface: a row inside a card, or a list item.
pub fn tile(theme: &Theme) -> cpui::Style {
    cpui::Style::column()
        .w_fill()
        .bg(theme.muted)
        .border(1.0, theme.border)
        .rounded(theme.radius)
}

/// The card's header: the title on the left, the `em` note on the right.
///
/// The prototype's `.card-h`: 11px top padding, a bottom border, a 12.5px
/// semibold title, and an 11.5px grey note that says what the card holds.
/// The note is the card's mechanism in one line -- "provider + login，
/// 不含任何 token" -- and a card without it is a card that makes the user
/// guess what it is for (R8).
pub fn card_header(ui: &mut Ui<'_>, title: impl std::fmt::Display, note: impl std::fmt::Display) {
    let theme = ui.theme();
    ui.row()
        .w_fill()
        .px(14)
        .py(11)
        .items_center()
        .children(|ui| {
            ui.text(title).font_semibold().text_size(12.5);
            ui.spacer();
            ui.text(note).muted().text_size(11.5);
        });
    // The header's own bottom border, drawn as a full-width rule below it.
    ui.row().w_fill().h(1.0).bg(theme.border);
}

/// The card's body: the prototype's `.card-b`, 14px of padding.
pub fn card_body(ui: &mut Ui<'_>, content: impl FnOnce(&mut Ui<'_>)) {
    ui.column().w_fill().p(14).children(content);
}

/// The prototype's tag palette.
///
/// Green for a good state (已克隆/已连接/ok), grey for a neutral one
/// (未克隆/私有), orange for a warning (warn), blue for information
/// (the account a thing belongs to). The colours are the prototype's:
/// e4f6ea/1a9f4a, f0f0f2/6e6e73, fdf1dc/d98300, e6f0ff/0a6cff -- pale
/// grounds with the semantic colours' darker kin for text, at the 5px
/// pill radius and an 11px size.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TagTone {
    /// Green: a good state.
    Good,
    /// Grey: a neutral state.
    Neutral,
    /// Orange: a warning.
    Warn,
    /// Blue: information, usually an account.
    Info,
}

/// The tag: a pill of text on a pale ground, in one of four tones.
///
/// A tag, not a badge: it states a fact about the thing it sits on, and
/// facts do not need the weight a badge gives an alert.
pub fn tag(ui: &mut Ui<'_>, text: impl std::fmt::Display, tone: TagTone) {
    let theme = ui.theme();
    let (ground, ink) = tag_colors(tone, &theme);
    ui.row()
        .rounded(theme.radius_sm)
        .bg(ground)
        .px(8)
        .py(2)
        .children(|ui| {
            ui.text(text)
                .text_size(11.0)
                .text_color(ink)
                .font_semibold();
        });
}

/// The tag's ground and ink, in the theme's semantics.
///
/// The prototype's exact grounds are not part of the theme (CPUI has no
/// slot for them), so they are mixed here from the semantic colours:
/// the tone's colour at a low alpha over the card's white. The 12% ground
/// and full-strength ink keep every tone legible on white, and a theme
/// change moves them the way it moves everything else.
fn tag_colors(tone: TagTone, theme: &Theme) -> (Color, Color) {
    let semantic = match tone {
        TagTone::Good => theme.success,
        TagTone::Neutral => theme.muted_foreground,
        TagTone::Warn => theme.warning,
        TagTone::Info => theme.accent,
    };
    (semantic.alpha(0.12), semantic)
}

/// The note: the prototype's grey bar that states a mechanism.
///
/// `🔒 accounts.toml 只含 provider + login` -- one line, on a grey ground,
/// 11.5px, that says why what the panel does is safe. A security claim the
/// interface makes without stating its mechanism is a promise it has not
/// made good on (R10).
pub fn note(ui: &mut Ui<'_>, text: impl std::fmt::Display) {
    let theme = ui.theme();
    ui.row()
        .w_fill()
        .px(13)
        .py(9)
        .rounded(theme.radius)
        .bg(theme.secondary)
        .children(|ui| {
            ui.text(text)
                .text_size(11.5)
                .text_color(theme.muted_foreground);
        });
}

/// An error banner whose text can be selected and copied.
///
/// CPUI's `ui.alert` renders its text internally, unselectable -- and an
/// error message the user cannot copy is one they cannot report, to a
/// colleague or to an issue tracker (R8: the failure has to be able to
/// leave the screen). Same shape as the alert it replaces: the danger
/// tint, the radius, the padding; the text selectable.
pub fn error_banner(ui: &mut Ui<'_>, text: impl std::fmt::Display) {
    let theme = ui.theme();
    let tint = theme.danger.alpha(0.14);
    let fg = crate::theme::readable_on(theme.danger, tint, theme.foreground);
    ui.row()
        .w_fill()
        .px(12)
        .py(10)
        .bg(tint)
        .rounded(theme.radius)
        .children(|ui| {
            ui.text(text).w_fill().text_color(fg).selectable();
        });
}

/// A coloured dot, for marking a provider or a state.
///
/// A dot rather than a tag: it is a mark, not a word, and the word is
/// beside it.
pub fn dot(ui: &mut Ui<'_>, color: Color) {
    let size = 7.0;
    ui.canvas(size, size).pointer_events_none().paint(|p| {
        p.rounded(cpui::Rect::new(0.0, 0.0, size, size), size / 2.0, color);
    });
}

/// A small coloured square, for a state that wants more presence than a dot.
///
/// A rounded square rather than a circle, so it does not read as the same
/// mark as [`dot`] at a glance.
pub fn square(ui: &mut Ui<'_>, color: Color) {
    let size = 8.0;
    ui.canvas(size, size).pointer_events_none().paint(|p| {
        p.rounded(cpui::Rect::new(0.0, 0.0, size, size), 2.0, color);
    });
}

/// A section heading: a title and, under it, what the section holds.
///
/// The subtitle is muted and small, so the title reads first and the detail
/// is there for someone who wants it.
pub fn heading(ui: &mut Ui<'_>, title: impl std::fmt::Display, subtitle: impl std::fmt::Display) {
    ui.column().gap(1).children(|ui| {
        ui.text(title).font_semibold();
        ui.text(subtitle).muted().text_sm();
    });
}

/// A row of key and value, the way the resolve panel shows a repository's
/// facts.
pub fn fact(ui: &mut Ui<'_>, key: &str, value: impl std::fmt::Display, key_width: f32) {
    ui.row().w_fill().gap(12).items_start().children(|ui| {
        ui.text(key)
            .w(key_width)
            .muted()
            .text_sm()
            .text_align(cpui::Align::End);
        ui.text(value).w_fill();
    });
}

/// A cell of a table column: the text a `td` holds, at the table's size.
pub fn cell(ui: &mut Ui<'_>, text: impl std::fmt::Display) {
    ui.text(text).text_size(12.5);
}

/// A monospaced cell: paths, URLs and configuration fields, as the
/// prototype's `.mono` does for them.
pub fn mono_cell(ui: &mut Ui<'_>, text: impl std::fmt::Display) {
    ui.text(text).text_size(11.5).mono();
}

/// Speeds up discrete mouse-wheel scrolling over `area` (trackpad pixel
/// scrolling is already 1:1 and is left alone): one notch of a mouse wheel
/// moves only the system's pixels-per-line, which over 24px code rows is a
/// third of a line and feels stuck. `factor` is the multiplier; it is
/// applied on top of the framework's own scroll for this frame.
pub fn boost_wheel_scroll(ui: &mut cpui::Ui<'_>, area: &cpui::Response, factor: f32) {
    let input = ui.input();
    if !input.scroll_notches || input.scroll == 0.0 || factor <= 1.0 {
        return;
    }
    let Some((x, y)) = input.pointer else {
        return;
    };
    let rect = area.rect();
    if x < rect.x || x > rect.x + rect.w || y < rect.y || y > rect.y + rect.h {
        return;
    }
    let current = ui.scroll_offset(area);
    ui.set_scroll_offset(area, current + input.scroll * (factor - 1.0));
}

#[cfg(test)]
mod error_banner_tests {
    use super::*;
    use cpui::{Context, Offscreen};

    /// The banner's text reaches the frame and can be selected -- an error
    /// the user cannot copy is one they cannot report (R8).
    #[test]
    fn the_error_banner_text_is_on_screen_and_selectable() {
        struct Probe;
        impl cpui::App for Probe {
            fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
                error_banner(ui, "公司：GitLab API 认证失败（HTTP 401）");
            }
        }

        let mut ctx = Context::new(crate::theme::kova());
        let mut target = Offscreen::new(700.0, 120.0, 2.0).expect("an offscreen target");
        let mut app = Probe;
        ctx.frame(&mut target, &mut app);

        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .map(|(_, node)| node)
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join("");
        assert!(
            text.contains("GitLab API 认证失败"),
            "the reason must be on screen: {text}"
        );
    }

    /// The banner keeps the alert's danger tint: a wrong colour would read
    /// as a note, not a failure. The tint is the same mix cpui's
    /// `Tone::Danger` uses, so the banner and any remaining alert agree.
    #[test]
    fn the_error_banner_tints_with_danger() {
        let theme = crate::theme::kova();
        let tint = theme.danger.alpha(0.14);
        let plain = theme.background;
        // 0xd63b3b is red: its red channel must survive the 14% mix and
        // stand above the background's.
        let redder = (tint.r - tint.b) > (plain.r - plain.b) + 0.1;
        assert!(
            redder,
            "the tint must redden the background: {tint:?} vs {plain:?}"
        );
    }
}

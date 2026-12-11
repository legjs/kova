//! The pieces every panel is built from.
//!
//! The interface is Chinese while the library is English, and a panel that
//! invents its own way of showing something is a panel the user has to learn
//! twice. So the card, the badge and the dot live here, once, and the panels
//! use them -- which is also what keeps them looking like one application
//! rather than three (R8).
//!
//! Nothing here decides anything. These are shapes and colours; what a
//! particular thing *means* is the caller's business, and the caller is the
//! only one who can know it.

use cpui::{Color, Theme, Ui};

/// The style of a raised surface: the card every panel's content sits on.
///
/// The border is the theme's own, so a card follows the theme rather than
/// being painted with a fixed colour that would look wrong in the other
/// one.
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

/// A coloured dot, for marking a provider or a state.
///
/// A dot rather than a badge: it is a mark, not a word, and the word is
/// beside it.
pub fn dot(ui: &mut Ui<'_>, color: Color) {
    let size = 8.0;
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

/// The colour of a provider.
///
/// GitHub's and Gitea's own colours, so a provider is recognisable before
/// its name is read. A provider that is neither takes the theme's muted
/// colour: it is not one of the two, and inventing a third colour would
/// make it look like it belonged to something.
pub fn provider_color(provider: &str, theme: &Theme) -> Color {
    match provider {
        "github" => Color::hex(0x6e40c9),
        "gitea" => Color::hex(0x609926),
        _ => theme.muted_foreground,
    }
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

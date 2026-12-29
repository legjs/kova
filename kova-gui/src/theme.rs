//! The app's visual identity: the macOS-light tokens of the prototype.
//!
//! `docs/kova原型.html` is the single source of truth for the interface's
//! look, and this module is its token table in Rust: the greys of its
//! surfaces, its three text strengths, and its four semantic colours. When
//! the prototype changes, this changes with it -- not a panel deciding its
//! own shade of blue (R8).
//!
//! One theme, light. The prototype has no dark mode, so the app has none:
//! a half-maintained second theme is a lie told by half the pixels.

use cpui::{Color, FontSet, FontSpec, Theme};

/// The lane colours of the history graph, in order.
///
/// The prototype's palette: its own blue leads, then its green, orange and
/// red, then quieter hues -- mid-value colours that stay separate at one
/// lane per 14px, with the first lane in the interface's accent so a
/// repository's first-parent line is the interface's own colour.
pub const LANE_PALETTE: [u32; 8] = [
    0x0a6cff, 0x1a9f4a, 0xd98300, 0xd63b3b, 0x5e9a92, 0x8f7ab8, 0xc07a8c, 0x7d94b8,
];

/// The colours an account can be: teal, violet, rose, sage, plum, slate.
///
/// None of them is the interface's blue -- blue is the selected state, and
/// an identity colour that mimicked it would read as a selection rather
/// than an identity (R8). Orange is left out too: it is the warning colour.
const ACCOUNT_PALETTE: [u32; 6] = [0x5e9a92, 0x8f7ab8, 0xc07a8c, 0x7da05f, 0xa05a78, 0x7d94b8];

/// The dark theme: winc's 「墨蓝」 palette (its DARK_TOKENS), mapped onto
/// CPUI's theme fields: near-black blue-grey frame and cards, light text,
/// its blue accent, and the git/semantic colours of the same set.
pub fn kova_dark() -> Theme {
    let mut theme = Theme::dark();
    theme.background = Color::hex(0x101114);
    theme.foreground = Color::hex(0xdfe1e5);
    theme.surface = Color::hex(0x181a1e);
    theme.muted = Color::hex(0x212328);
    theme.muted_foreground = Color::hex(0x8c9098);
    theme.border = Color::hex(0x2e3036);
    theme.border_strong = Color::hex(0x4b5059);
    theme.accent = Color::hex(0x548af7);
    theme.accent_hover = Color::hex(0x6ba0ff);
    theme.accent_active = Color::hex(0x3574f0);
    theme.accent_foreground = Color::hex(0xffffff);
    theme.secondary = Color::hex(0x2a2d32);
    theme.secondary_foreground = Color::hex(0x8c9098);
    theme.danger = Color::hex(0xf75464);
    theme.danger_hover = Color::hex(0xff6e7c);
    theme.danger_active = Color::hex(0xd84351);
    theme.danger_foreground = Color::hex(0xffffff);
    theme.success = Color::hex(0x73bd79);
    theme.success_foreground = Color::hex(0x0e1a0f);
    theme.warning = Color::hex(0xf2c55c);
    theme.warning_foreground = Color::hex(0x2a1e00);
    theme.ring = Color::hex(0x548af7).alpha(0.40);
    theme.shadow = Color::hex(0x000000).alpha(0.45);
    theme.scrim = Color::hex(0x000000).alpha(0.55);
    theme.tooltip = Color::hex(0x2a2d32);
    theme.tooltip_foreground = Color::hex(0xdfe1e5);
    theme.selection = Color::hex(0x214283);
    theme.radius_sm = 5.0;
    theme.radius = 7.0;
    theme.radius_lg = 10.0;
    theme
}

/// The gutter's ground: the strip behind the code's line numbers, told
/// apart from the code paper so the numbers read as furniture, not code.
pub fn gutter(dark: bool) -> Color {
    if dark {
        Color::hex(0x1b1d21)
    } else {
        Color::hex(0xf3f3f5)
    }
}

/// The gutter's ink: fainter than the body text, by at least 40/255 on
/// some channel in both themes.
pub fn gutter_ink(dark: bool) -> Color {
    if dark {
        Color::hex(0x8c9098)
    } else {
        Color::hex(0xa8a8ad)
    }
}

/// The row hover colour, by theme: darker than the sidebar's own ground
/// in the light theme, lighter than the row's own ground in the dark one
/// -- a white hover under white text is unreadable (R8). One function, so
/// every list hovers a row the same visible way.
pub fn hover_row(dark: bool) -> Color {
    if dark {
        Color::hex(0x2a2f38)
    } else {
        Color::hex(0xdfe2e7)
    }
}

/// The stable colour of the account called `name`.
///
/// The name is hashed rather than indexed, so a colour survives reordering
/// the accounts file: an account that changed colour when it moved a row
/// would be an identity that isn't (R8).
pub fn account_color(name: &str) -> Color {
    // FNV-1a: short, stable, and no dependency for the sake of it.
    let mut hash = 0x811c9dc5u32;
    for byte in name.as_bytes() {
        hash ^= *byte as u32;
        hash = hash.wrapping_mul(0x01000193);
    }
    Color::hex(ACCOUNT_PALETTE[(hash as usize) % ACCOUNT_PALETTE.len()])
}

/// The theme: the prototype's macOS-light tokens.
///
/// Background `#f6f6f7`, sidebar and tiles `#ececef`, cards white, lines
/// `#e3e3e6`; text in three strengths, `#1d1d1f` / `#6e6e73` / `#9a9aa0`;
/// blue `#0a6cff` for selection and primary action, green `#1a9f4a`,
/// orange `#d98300`, red `#d63b3b` for semantics. Radii: 5 / 7 / 10, the
/// prototype's tags / buttons / cards.
pub fn kova() -> Theme {
    let mut theme = Theme::light();
    theme.background = Color::hex(0xf6f6f7);
    theme.foreground = Color::hex(0x1d1d1f);
    theme.surface = Color::hex(0xffffff);
    theme.muted = Color::hex(0xececef);
    theme.muted_foreground = Color::hex(0x6e6e73);
    theme.border = Color::hex(0xe3e3e6);
    theme.border_strong = Color::hex(0xd0d0d5);
    theme.accent = Color::hex(0x0a6cff);
    theme.accent_hover = Color::hex(0x005be0);
    theme.accent_active = Color::hex(0x0049b8);
    theme.accent_foreground = Color::hex(0xffffff);
    theme.secondary = Color::hex(0xf0f0f2);
    theme.secondary_foreground = Color::hex(0x6e6e73);
    theme.danger = Color::hex(0xd63b3b);
    theme.danger_hover = Color::hex(0xe04f4f);
    theme.danger_active = Color::hex(0xb83232);
    theme.danger_foreground = Color::hex(0xffffff);
    theme.success = Color::hex(0x1a9f4a);
    theme.success_foreground = Color::hex(0xffffff);
    theme.warning = Color::hex(0xd98300);
    theme.warning_foreground = Color::hex(0xffffff);
    theme.ring = Color::hex(0x0a6cff).alpha(0.25);
    theme.shadow = Color::hex(0x000000).alpha(0.06);
    theme.scrim = Color::hex(0x000000).alpha(0.3);
    theme.tooltip = Color::hex(0x1d1d1f);
    theme.tooltip_foreground = Color::hex(0xf6f6f7);
    // winc's light selection (its 「晴空」 palette): a clearly blue ground.
    // The old 14%-alpha blue over white was so faint that a drag-selected
    // line looked unselected -- "I cannot select anything" (R8).
    theme.selection = Color::hex(0xa6d2ff);
    // The prototype's radii: 5 for tags, 7 for buttons, 10 for cards.
    theme.radius_sm = 5.0;
    theme.radius = 7.0;
    theme.radius_lg = 10.0;
    theme
}

/// The app's fonts: the system's own interface stack, Menlo for the
/// monospaced parts, and Han characters in their simplified-Chinese forms.
///
/// Nothing is bundled: the system fonts are the ones the platform renders
/// best, and a desktop tool that ships its own copies of them pays size for
/// a look it already has.
pub fn fonts() -> FontSet {
    let mut fonts = FontSet::default();
    fonts.mono = vec![FontSpec::Name("Menlo".into())];
    fonts.cjk_language = Some("zh-CN".into());
    fonts
}

/// `text`, moved toward `foreground` until it reads on `background` at the
/// 4.5:1 contrast WCAG asks of body text -- cpui's own `readable`, which is
/// `pub(crate)` there, restated here for the selectable error banner.
pub fn readable_on(text: Color, background: Color, foreground: Color) -> Color {
    (0..=10)
        .map(|step| text.mix(foreground, step as f32 / 10.0))
        .find(|&c| contrast_ratio(c, background) >= 4.5)
        .unwrap_or(foreground)
}

/// WCAG contrast ratio. Rec. 709 relative luminance, gamma-encoded.
fn contrast_ratio(a: Color, b: Color) -> f32 {
    fn relative(c: Color) -> f32 {
        let channel = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
    }
    let (a, b) = (relative(a), relative(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    /// The hover row is theme-aware: light grey in the light theme, a
    /// darker-than-text-surface grey in the dark one (never white under
    /// white text).
    #[test]
    fn the_hover_row_follows_the_theme() {
        assert_eq!(hover_row(false), Color::hex(0xdfe2e7));
        let dark = hover_row(true);
        assert_ne!(dark, hover_row(false));
        assert_ne!(dark, Color::hex(0xffffff));
    }

    use super::*;

    /// An account's colour is stable, and different accounts differ.
    #[test]
    fn account_colors_are_stable_and_distinct() {
        assert_eq!(account_color("Personal"), account_color("Personal"));
        assert_eq!(account_color("Work"), account_color("Work"));
        // Six colours and a spread of names: at least three distinct ones.
        let names = ["Personal", "Work", "Acme", "Side", "Old", "New", "A", "B"];
        let distinct: std::collections::HashSet<_> = names
            .iter()
            .map(|n| {
                let c = account_color(n);
                (c.r.to_bits(), c.g.to_bits(), c.b.to_bits())
            })
            .collect();
        assert!(distinct.len() >= 3, "the palette must spread across names");
    }

    /// The identity palette holds neither the interface's blue nor its
    /// warning orange: blue is selection, orange is warning, and an identity
    /// colour that mimicked either would read as what it is not.
    #[test]
    fn no_account_color_is_a_semantic_colour() {
        let theme = kova();
        for name in ["Personal", "Work", "Acme", "Side", "Old", "New"] {
            let color = account_color(name);
            for semantic in [theme.accent, theme.warning] {
                assert_ne!(
                    [color.r, color.g, color.b],
                    [semantic.r, semantic.g, semantic.b],
                    "{name} must not wear a semantic colour"
                );
            }
        }
    }

    /// The theme is the prototype's token table, exactly. These are the
    /// anchors every visual regression test samples against; if one of them
    /// moves, the prototype moved, and the snapshot tests move with it.
    #[test]
    fn the_theme_is_the_prototypes_tokens() {
        let theme = kova();
        assert_eq!(theme.background, Color::hex(0xf6f6f7));
        assert_eq!(theme.muted, Color::hex(0xececef));
        assert_eq!(theme.surface, Color::hex(0xffffff));
        assert_eq!(theme.border, Color::hex(0xe3e3e6));
        assert_eq!(theme.foreground, Color::hex(0x1d1d1f));
        assert_eq!(theme.muted_foreground, Color::hex(0x6e6e73));
        assert_eq!(theme.accent, Color::hex(0x0a6cff));
        assert_eq!(theme.success, Color::hex(0x1a9f4a));
        assert_eq!(theme.warning, Color::hex(0xd98300));
        assert_eq!(theme.danger, Color::hex(0xd63b3b));
        // The prototype's radii: 5 for tags, 7 for buttons, 10 for cards.
        assert_eq!(theme.radius_sm, 5.0);
        assert_eq!(theme.radius, 7.0);
        assert_eq!(theme.radius_lg, 10.0);
    }

    /// The dark theme is winc's 墨蓝 palette: near-black blue-grey cards,
    /// light text, its blue accent.
    #[test]
    fn the_dark_theme_is_winc_ink_blue() {
        let dark = kova_dark();
        assert_eq!(dark.background, Color::hex(0x101114));
        assert_eq!(dark.surface, Color::hex(0x181a1e));
        assert_eq!(dark.foreground, Color::hex(0xdfe1e5));
        assert_eq!(dark.accent, Color::hex(0x548af7));
        assert_eq!(dark.success, Color::hex(0x73bd79));
        assert_eq!(dark.warning, Color::hex(0xf2c55c));
        assert_eq!(dark.danger, Color::hex(0xf75464));
        assert!(dark.is_dark(), "the dark theme must be dark");
    }

    /// Body text stands well off the background -- the one contrast a light
    /// theme cannot get wrong and stay readable.
    #[test]
    fn text_contrasts_with_the_background() {
        let theme = kova();
        let contrast = luminance(theme.foreground) - luminance(theme.background);
        assert!(
            contrast.abs() > 0.6,
            "body text must stand off the background"
        );
    }

    /// Rec. 709 luminance, for the contrast test.
    fn luminance(color: Color) -> f32 {
        0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
    }
}

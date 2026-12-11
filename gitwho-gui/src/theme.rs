//! The app's own visual identity: phosphor amber and identity colours.
//!
//! The default CPUI theme is a fine theme, and it is also everybody else's:
//! white cards, a blue accent, the look of any web app. This module replaces
//! it with one that could only belong to this app, from two ideas:
//!
//! * **Phosphor amber.** git's home is the terminal, and the warm black and
//!   amber of a well-kept one is the accent of this interface. The dark
//!   theme is the home ground; the light one is the same identity by day,
//!   ink on warm paper rather than a cream template.
//! * **Identity colours.** gitwho exists because one machine holds several
//!   identities, so each account carries a stable colour of its own -- a
//!   colour that answers "whose repository is this?", which no other git
//!   tool can answer because none of them has the concept (R8).
//!
//! Amber is the one loud thing here; everything around it stays quiet.

use cpui::{Color, FontSet, FontSpec, Theme};

/// The lane colours of the history graph, in order.
///
/// Mid-value colours that read on both the warm black and the warm paper;
/// the first lane is always amber, so the first-parent line of a repository
/// is the interface's own colour.
pub const LANE_PALETTE: [u32; 8] = [
    0xe6a23c, 0x8fae74, 0xc96f4a, 0x5e9a92, 0xc07a8c, 0x8f7ab8, 0xc9a227, 0x7d94b8,
];

/// The colours an account can be: teal, violet, rose, sage, orange, plum.
///
/// Deliberately no amber -- amber is the whole interface's accent, and an
/// identity colour has to stand beside it without pretending to be it.
const ACCOUNT_PALETTE: [u32; 6] = [0x4f948b, 0x8f7ab8, 0xc07a8c, 0x7da05f, 0xd07f2e, 0xa05a78];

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

/// The dark theme: warm black, amber phosphor. The home ground.
pub fn phosphor_dark() -> Theme {
    let mut theme = Theme::dark();
    theme.background = Color::hex(0x161310);
    theme.foreground = Color::hex(0xece4d3);
    theme.surface = Color::hex(0x1e1a14);
    theme.muted = Color::hex(0x282217);
    theme.muted_foreground = Color::hex(0xa2957d);
    theme.border = Color::hex(0x362e1f);
    theme.border_strong = Color::hex(0x4d422c);
    theme.accent = Color::hex(0xe6a23c);
    theme.accent_hover = Color::hex(0xf2b455);
    theme.accent_active = Color::hex(0xc98d2e);
    theme.accent_foreground = Color::hex(0x201a10);
    theme.secondary = Color::hex(0x2e2820);
    theme.secondary_foreground = Color::hex(0xd6ccb8);
    theme.danger = Color::hex(0xcf5140);
    theme.danger_hover = Color::hex(0xe0654f);
    theme.danger_active = Color::hex(0xb84636);
    theme.danger_foreground = Color::hex(0xfff5f0);
    theme.success = Color::hex(0x8fae74);
    theme.success_foreground = Color::hex(0x16200f);
    theme.warning = Color::hex(0xd97e3a);
    theme.warning_foreground = Color::hex(0x201a10);
    theme.ring = Color::hex(0xe6a23c).alpha(0.45);
    theme.shadow = Color::hex(0x000000).alpha(0.4);
    theme.scrim = Color::hex(0x000000).alpha(0.5);
    theme.tooltip = Color::hex(0x2a2418);
    theme.tooltip_foreground = Color::hex(0xece4d3);
    theme.selection = Color::hex(0xe6a23c).alpha(0.16);
    theme.with_radius(4.0)
}

/// The light theme: ink on warm paper, the same identity by day.
///
/// Warmer than white but not the cream of a template, with an accent of
/// deep amber-brown -- one family with the dark theme's phosphor, a step
/// darker to hold its contrast on paper.
pub fn phosphor_light() -> Theme {
    let mut theme = Theme::light();
    theme.background = Color::hex(0xf6f2e8);
    theme.foreground = Color::hex(0x2b2416);
    theme.surface = Color::hex(0xfffdf7);
    theme.muted = Color::hex(0xece5d4);
    theme.muted_foreground = Color::hex(0x7a6f58);
    theme.border = Color::hex(0xddd2ba);
    theme.border_strong = Color::hex(0xc2b393);
    theme.accent = Color::hex(0xa06a14);
    theme.accent_hover = Color::hex(0x8a5a10);
    theme.accent_active = Color::hex(0xb5791f);
    theme.accent_foreground = Color::hex(0xfff8ec);
    theme.secondary = Color::hex(0xe7dfcc);
    theme.secondary_foreground = Color::hex(0x4a4030);
    theme.danger = Color::hex(0xb3402e);
    theme.danger_hover = Color::hex(0xc44c38);
    theme.danger_active = Color::hex(0x9c3626);
    theme.danger_foreground = Color::hex(0xfff5f0);
    theme.success = Color::hex(0x5c7a44);
    theme.success_foreground = Color::hex(0xf4f8ee);
    theme.warning = Color::hex(0xb06a28);
    theme.warning_foreground = Color::hex(0xfff8ec);
    theme.ring = Color::hex(0xa06a14).alpha(0.35);
    theme.shadow = Color::hex(0x000000).alpha(0.08);
    theme.scrim = Color::hex(0x000000).alpha(0.3);
    theme.tooltip = Color::hex(0x2b2416);
    theme.tooltip_foreground = Color::hex(0xf6f2e8);
    theme.selection = Color::hex(0xa06a14).alpha(0.14);
    theme.with_radius(4.0)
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

#[cfg(test)]
mod tests {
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

    /// The identity palette holds no amber: amber is the accent of the
    /// whole interface, and an identity colour that mimics it would read as
    /// a selection rather than an identity.
    #[test]
    fn no_account_color_is_the_accent() {
        for name in ["Personal", "Work", "Acme", "Side", "Old", "New"] {
            let color = account_color(name);
            let accent = phosphor_dark().accent;
            assert_ne!(
                [color.r, color.g, color.b],
                [accent.r, accent.g, accent.b],
                "{name} must not wear the interface's amber"
            );
        }
    }

    /// Both themes keep text readable: the body colour stands well off its
    /// background, in the dark theme's home and the light one's day.
    #[test]
    fn both_themes_contrast() {
        for theme in [phosphor_dark(), phosphor_light()] {
            let contrast = luminance(theme.foreground) - luminance(theme.background);
            assert!(
                contrast.abs() > 0.6,
                "body text must stand off the background"
            );
        }
    }

    /// Rec. 709 luminance, for the contrast test.
    fn luminance(color: Color) -> f32 {
        0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
    }
}

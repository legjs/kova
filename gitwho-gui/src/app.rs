//! The root view of the gitwho GUI.
//!
//! CPUI is an immediate-mode framework: every frame rebuilds the interface from
//! the app's state, and each widget returns its result where it is declared.
//! There is no retained tree to mutate and no callback to register -- a button
//! reports that it was clicked by the value it evaluates to.
//!
//! The whole app draws through one function, [`GitwhoApp::ui`], and its state
//! lives in the struct beside it.

use cpui::{App, Options, Ui};

/// The app's state.
///
/// Everything the interface shows is derived from this, so a frame can be
/// rebuilt from scratch at any time -- which is what the offscreen tests do.
#[derive(Default)]
pub struct GitwhoApp {
    /// How many times the spike's button has been clicked.
    clicks: u32,
}

impl App for GitwhoApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().h_fill().p(24).gap(12).children(|ui| {
            ui.heading("gitwho");
            ui.text("账号 / 解析 / 诊断").muted();
            if ui.button("测试按钮").clicked() {
                self.clicks += 1;
            }
            ui.text(format_args!("已点击 {} 次", self.clicks)).muted();
        });
    }
}

/// Opens the app's window and runs until it closes.
pub fn run() -> Result<(), cpui::Error> {
    let options = Options::new("gitwho").size(1040, 680).centered();
    cpui::run(options, GitwhoApp::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    use cpui::accesskit::{Node, Role};
    use cpui::{Context, Offscreen, Theme};

    /// The window draws without a display.
    ///
    /// This is the test that says the app actually renders: a view that fails
    /// to build its element tree, or a widget that panics while it is laid
    /// out, breaks here rather than in front of a user. `Context` and
    /// `Offscreen` need no window and no compositor, so the whole suite runs in
    /// CI without a display.
    #[test]
    fn the_window_renders_offscreen() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();

        let output = ctx.frame(&mut target, &mut app);

        assert!(output.drawn, "the frame drew something");
        assert!(!output.quit, "the app did not ask to quit");
    }

    /// The frame paints the interface, not just the window's background.
    ///
    /// `drawn` says a frame reached the renderer; it does not say the app's
    /// widgets were laid out and painted. The pixels do: the button's own
    /// background is there, where the accessibility tree says the button is.
    #[test]
    fn the_frame_paints_the_interface() {
        let theme = Theme::light();
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();

        ctx.frame(&mut target, &mut app);

        let snapshot = target.snapshot();
        assert_eq!((snapshot.width, snapshot.height), (800, 600));

        let button = find(&ctx, Role::Button, "测试按钮");
        let bounds = button.bounds().expect("the button has bounds");
        // Just inside the button's top left corner: its background, not a glyph.
        let (x, y) = (bounds.x0 as f32 + 2.0, bounds.y0 as f32 + 2.0);
        let pixel = pixel_at(snapshot, x, y);
        assert_ne!(
            pixel,
            argb(theme.background),
            "the button painted its background at {x},{y}"
        );
    }

    /// A click reaches the app and changes its state.
    ///
    /// CPUI asks the widgets for their result where they are declared, so
    /// "the button was clicked" is a value the frame returns, not a callback
    /// the app registered. This drives a press and a release offscreen, the
    /// way the pointer would, and checks that the app's state followed.
    #[test]
    fn a_click_reaches_the_app() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        let button = find(&ctx, Role::Button, "测试按钮");
        let bounds = button.bounds().expect("the button has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        assert_eq!(app.clicks, 0, "nothing was clicked yet");

        // Press and release take a frame each.
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);

        assert_eq!(app.clicks, 1, "the button was clicked once");
    }

    /// The interface is declared with the Chinese labels the design calls for.
    ///
    /// The accessibility tree is what the framework builds from the declared
    /// interface, so it says what the app really put on screen -- and it is
    /// how a test finds a widget to click.
    #[test]
    fn the_interface_is_declared_in_chinese() {
        let mut ctx = Context::new(Theme::light());
        let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("an offscreen target");
        let mut app = GitwhoApp::default();
        ctx.frame(&mut target, &mut app);

        assert_eq!(find(&ctx, Role::Heading, "gitwho").label(), Some("gitwho"));
        assert_eq!(
            find(&ctx, Role::Label, "账号 / 解析 / 诊断").value(),
            Some("账号 / 解析 / 诊断")
        );
        assert_eq!(
            find(&ctx, Role::Button, "测试按钮").label(),
            Some("测试按钮")
        );
    }

    /// The node in the accessibility tree with this role and text.
    ///
    /// A heading and a button carry their text in the label; a plain piece of
    /// text carries it in the value.
    fn find(ctx: &Context, role: Role, text: &str) -> Node {
        let tree = ctx.accessibility();
        tree.nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| {
                node.role() == role && (node.label() == Some(text) || node.value() == Some(text))
            })
            .unwrap_or_else(|| panic!("no {role:?} {text}"))
            .clone()
    }

    /// The pixel at a point in logical pixels, in the snapshot's `0xAARRGGBB`.
    fn pixel_at(snapshot: &cpui::Snapshot, x: f32, y: f32) -> u32 {
        let index = y as usize * snapshot.width as usize + x as usize;
        snapshot.pixels[index]
    }

    /// The color as the `0xAARRGGBB` the snapshot's pixels hold.
    fn argb(color: cpui::Color) -> u32 {
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        (channel(color.a) << 24)
            | (channel(color.r) << 16)
            | (channel(color.g) << 8)
            | channel(color.b)
    }
}

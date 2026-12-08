use gpui::{App, Application};

fn main() {
    Application::with_platform(gpui_platform::current_platform(false))
        .with_assets(gpuikit::assets())
        .run(|cx: &mut App| {
            gpuikit::init(cx);
            gitwho_gui::app::open(cx);
        });
}

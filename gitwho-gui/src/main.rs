use gpui::{App, Application};

fn main() {
    Application::with_platform(gpui_platform::current_platform(false))
        .with_assets(gpuikit::assets())
        .run(|_cx: &mut App| {
            gpuikit::init(_cx);
        });
}

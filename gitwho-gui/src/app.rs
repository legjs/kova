//! The root view: three navigation entries on the left, the selected panel on
//! the right. Each entry owns its own panel entity; switching pages only swaps
//! which one is drawn.

use std::path::PathBuf;

use gpui::{
    div, px, size, App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Render,
    Styled, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use gpuikit::elements::button::button;
use gpuikit::layout::{h_stack, v_stack};

use crate::accounts_panel::AccountsPanel;
use crate::doctor_panel::DoctorPanel;
use crate::resolve_panel::ResolvePanel;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Accounts,
    Resolve,
    Doctor,
}

pub struct GitwhoApp {
    page: Page,
    accounts: Entity<AccountsPanel>,
    resolve: Entity<ResolvePanel>,
    doctor: Entity<DoctorPanel>,
}

impl GitwhoApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let accounts = cx.new(|cx| AccountsPanel::new(accounts_path(), cx));
        let resolve = cx.new(|cx| ResolvePanel::new(accounts_path(), cx));
        let doctor = cx.new(DoctorPanel::new);
        Self {
            page: Page::Accounts,
            accounts,
            resolve,
            doctor,
        }
    }
}

/// The accounts path, honouring `GITWHO_CONFIG` exactly as the CLI does.
fn accounts_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("GITWHO_CONFIG") {
        return Ok(PathBuf::from(path));
    }
    let dir = gitwho::paths::config_dir(&gitwho::paths::from_process, gitwho::paths::Layout::HOST)
        .map_err(|error| error.to_string())?;
    Ok(dir.join("accounts.toml"))
}

/// Create the app window and mount the root view. Called from `main` after
/// `gpuikit::init`.
pub fn open(app: &mut App) {
    app.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("gitwho".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: size(px(1040.0), px(680.0)),
            })),
            ..Default::default()
        },
        |_window, cx| cx.new(GitwhoApp::new),
    )
    .expect("open gitwho window");
    app.activate(true);
}

impl Render for GitwhoApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_stack()
            .size_full()
            .child(
                v_stack()
                    .w(px(180.0))
                    .h_full()
                    .p_3()
                    .gap_2()
                    .child(div().text_size(px(16.0)).child("gitwho"))
                    .child(button("nav-accounts", "Accounts").on_click(cx.listener(
                        |this, _event, _window, cx| {
                            this.page = Page::Accounts;
                            cx.notify();
                        },
                    )))
                    .child(button("nav-resolve", "Resolve").on_click(cx.listener(
                        |this, _event, _window, cx| {
                            this.page = Page::Resolve;
                            cx.notify();
                        },
                    )))
                    .child(button("nav-doctor", "Doctor").on_click(cx.listener(
                        |this, _event, _window, cx| {
                            this.page = Page::Doctor;
                            cx.notify();
                        },
                    ))),
            )
            .child(div().flex_1().h_full().child(match self.page {
                Page::Accounts => self.accounts.clone().into_any_element(),
                Page::Resolve => self.resolve.clone().into_any_element(),
                Page::Doctor => self.doctor.clone().into_any_element(),
            }))
    }
}

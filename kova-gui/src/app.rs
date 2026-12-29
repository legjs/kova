//! The root view of the kova GUI.
//!
//! CPUI is an immediate-mode framework: every frame rebuilds the interface from
//! the app's state, and each widget returns its result where it is declared.
//! There is no retained tree to mutate and no callback to register -- a button
//! reports that it was clicked by the value it evaluates to.
//!
//! The layout is the reference design's: a sidebar that *is* the repository
//! list (not a menu that leads to one), the repository's own view on the
//! right, the fold and the doctor as toolbar icons at the top, and the
//! account -- the switchable identity this whole tool exists for -- at the
//! sidebar's foot.

use std::path::PathBuf;

use cpui::{App, Appearance, IconName, Options, Ui, Window};

use crate::accounts_view::AccountsView;
use crate::doctor_view::{self, DoctorView};
use crate::files_view;
use crate::model;
use crate::repos_view::{self, ReposView};
use crate::theme;
use crate::widgets;

/// One GitLab connection's outcome: (scheme, host, user-or-error).
type GitlabConnectOutcome = (
    String,
    String,
    Result<crate::credentials::GitlabUser, String>,
);
/// Servers found in the keychain metadata when adding a GitLab account.
type DiscoveredServers = Vec<crate::credentials::DiscoveredServer>;

/// The (provider, url, login) key a credential probe was asked for.
type CredentialKey = (String, Option<String>, String);
/// One background credential probe outcome: its key and result.
type CredentialProbe = (
    CredentialKey,
    Result<crate::credentials::CredentialStatus, String>,
);

/// The app's state.
///
/// Everything the interface shows is derived from this, so a frame can be
/// rebuilt from scratch at any time -- which is what the offscreen tests do.
pub struct KovaApp {
    /// Whether the sidebar is collapsed away.
    nav_collapsed: bool,
    /// The accounts, as data: the sidebar's account switcher reads them,
    /// and the form that edits them is reached from it.
    accounts: AccountsView,
    /// The doctor's state: run on demand from the toolbar's icon.
    doctor: DoctorView,
    /// The repositories, as data: the sidebar's list.
    repos: ReposView,
    /// The repository browser on the right.
    files: files_view::FilesView,
    /// The frame waker, kept from the last update: a background job that
    /// finishes between frames has to be able to ask for the next one.
    waker: Option<cpui::Waker>,
    /// The element picker (⌘I): the desktop's answer to a browser's
    /// element selector, so a UI report names one widget and its bounds.
    inspector: crate::inspector::Inspector,
    /// The account management dialog, opened from the account menu.
    accounts_dialog: crate::accounts_dialog::AccountsDialog,
    /// A background credential probe's outcome: its key and result.
    accounts_cred_rx: Option<std::sync::mpsc::Receiver<CredentialProbe>>,
    /// A background wiring sync's outcome: (config path, result message).
    wiring_sync_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    /// A clone waiting for the folder picker's answer: (repo full name, clone url).
    clone_pick: Option<(String, String)>,
    /// A saved account's background usability check.
    accounts_check_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    /// A GitLab connection's outcome: scheme, host and the user (or error).
    gitlab_connect_rx: Option<std::sync::mpsc::Receiver<GitlabConnectOutcome>>,
    /// The keychain server discovery for a new GitLab account.
    gitlab_discovery_rx: Option<std::sync::mpsc::Receiver<DiscoveredServers>>,
    /// The account selected in the repositories panel on the last frame:
    /// a change clears the previous preview and refreshes automatically.
    last_selected_account: Option<String>,
    /// Where the accounts file is, if there is one.
    path: Option<PathBuf>,
    /// Whether the avatar fetch has been asked for (once per run).
    avatars_asked: bool,
    /// Whether the fetched avatars have landed in the view.
    avatars_taken: bool,
    /// The appearance the menu bar asked for; applied in `ui` through
    /// `Ui::set_appearance` -- the trait's `update` has no way to set it.
    appearance: Appearance,
    /// The appearance last handed to the UI; `None` until a frame ran.
    applied_appearance: Option<Appearance>,
    /// Whether the menu bar item was set up (once per run).
    status_booted: bool,
    /// The menu bar's actions; `None` when no menu bar exists (non-macOS).
    status_rx: Option<std::sync::mpsc::Receiver<crate::macos_status::StatusAction>>,
    /// Keeps the menu bar item alive for as long as the app runs.
    status: Option<crate::macos_status::StatusItem>,
    /// Whether the changelog popup was requested (menu bar or About page).
    changelog_requested: bool,
    /// Whether Sparkle's embedding was attempted (once per run).
    sparkle_booted: bool,
    /// Whether an update check is running on its fallback thread.
    update_checking: bool,
    /// The running check's result arrives here; the waker wakes `update`.
    update_rx: Option<std::sync::mpsc::Receiver<crate::update_check::CheckResult>>,
    /// A "check for updates" was asked from the menu bar; `update` picks
    /// it up. It is a flag rather than a direct call so the menu bar's
    /// action handling stays synchronous and testable.
    update_check_requested: bool,
    /// The GUI's own settings: appearance and the editor's display.
    settings: crate::settings::Settings,
    /// The settings dialog, opened from the toolbar's gear or the menu bar.
    settings_dialog: crate::settings_dialog::SettingsDialog,
}

/// A window-level request an action made, for `update` to apply to the
/// app -- `AppControl` cannot be built in a test, so the gap is where the
/// offscreen tests meet the action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppRequest {
    OpenMain,
    Quit,
    OpenSettings,
}

impl Default for KovaApp {
    fn default() -> Self {
        KovaApp {
            nav_collapsed: false,
            accounts: AccountsView::new(None),
            doctor: DoctorView::new(),
            repos: ReposView::restored(None, None),
            files: files_view::FilesView::new(),
            waker: None,
            path: None,
            avatars_asked: false,
            avatars_taken: false,
            appearance: Appearance::System,
            applied_appearance: None,
            status_booted: false,
            status_rx: None,
            status: None,
            changelog_requested: false,
            sparkle_booted: false,
            update_checking: false,
            update_rx: None,
            update_check_requested: false,
            settings: crate::settings::Settings::default(),
            settings_dialog: crate::settings_dialog::SettingsDialog::default(),
            inspector: crate::inspector::Inspector::new(),
            accounts_dialog: crate::accounts_dialog::AccountsDialog::new(None),
            accounts_cred_rx: None,
            wiring_sync_rx: None,
            clone_pick: None,
            accounts_check_rx: None,
            gitlab_connect_rx: None,
            gitlab_discovery_rx: None,
            last_selected_account: None,
        }
    }
}

impl KovaApp {
    /// The app, reading the accounts file at `path`.
    pub fn with_accounts_path(path: Option<PathBuf>) -> KovaApp {
        let settings = crate::settings::Settings::path_for(path.as_deref())
            .map(|settings_path| crate::settings::Settings::load(&settings_path))
            .unwrap_or_default();
        let appearance = settings.appearance.unwrap_or(Appearance::System);
        KovaApp {
            nav_collapsed: false,
            accounts: AccountsView::new(path.as_deref()),
            doctor: DoctorView::new(),
            repos: ReposView::restored(
                repos_cache_path(path.as_deref()).as_deref(),
                path.as_deref(),
            ),
            files: files_view::FilesView::new(),
            waker: None,
            inspector: crate::inspector::Inspector::new(),
            accounts_dialog: crate::accounts_dialog::AccountsDialog::new(path.as_deref()),
            accounts_cred_rx: None,
            wiring_sync_rx: None,
            clone_pick: None,
            accounts_check_rx: None,
            gitlab_connect_rx: None,
            gitlab_discovery_rx: None,
            last_selected_account: None,
            path,
            avatars_asked: false,
            avatars_taken: false,
            appearance,
            applied_appearance: None,
            status_booted: false,
            status_rx: None,
            status: None,
            changelog_requested: false,
            sparkle_booted: false,
            update_checking: false,
            update_rx: None,
            update_check_requested: false,
            settings,
            settings_dialog: crate::settings_dialog::SettingsDialog::default(),
        }
    }

    /// Applies one menu bar action: themes and the update request change
    /// state here; window-level requests are returned for `update` to
    /// hand to `AppControl`.
    pub(crate) fn handle_status_action(
        &mut self,
        action: crate::macos_status::StatusAction,
    ) -> Option<AppRequest> {
        use crate::macos_status::StatusAction;
        match action {
            StatusAction::ShowWindow => Some(AppRequest::OpenMain),
            StatusAction::CheckUpdate => {
                self.update_check_requested = true;
                None
            }
            StatusAction::Settings => Some(AppRequest::OpenSettings),
            StatusAction::Quit => Some(AppRequest::Quit),
        }
    }

    /// Records a finished update check: the settings page's status line
    /// gets the summary, and the returned description is shown by the
    /// caller as a standalone native dialog (never drawn inside the app).
    pub(crate) fn apply_update_result(
        &mut self,
        result: crate::update_check::CheckResult,
    ) -> crate::update_check::UpdateAlert {
        if self.settings_dialog.open {
            self.settings_dialog.status = Some(crate::update_check::summary(&result));
        }
        self.update_checking = false;
        crate::update_check::alert_for(&result)
    }

    /// Applies the generated git wiring after an accounts change, on a
    /// background thread; the outcome lands in the dialog's status line.
    /// Nothing hand-written is touched: the plan writes only kova's own
    /// `git/` directory (the same thing `kova sync --write` does, R12's
    /// boundary kept -- this is the CLI's own engine, invoked, not
    /// reimplemented).
    pub(crate) fn begin_wiring_sync(&mut self, waker: Option<&cpui::Waker>) {
        let Some(path) = self.path.clone() else {
            self.accounts_dialog
                .note_wiring_sync(Err(crate::i18n::t("没有可用的账号配置文件").to_string()));
            return;
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        self.wiring_sync_rx = Some(receiver);
        if let Some(waker) = waker {
            waker.wake();
        }
        std::thread::spawn(move || {
            let result = apply_wiring_sync(&path);
            let _ = sender.send(result);
        });
    }

    /// The background sync's outcome, applied when it lands.
    fn poll_wiring_sync(&mut self) -> bool {
        let Some(receiver) = &self.wiring_sync_rx else {
            return false;
        };
        let Ok(result) = receiver.try_recv() else {
            return false;
        };
        self.wiring_sync_rx = None;
        self.accounts_dialog.note_wiring_sync(result);
        true
    }

    /// The test entry: the same sync, applied synchronously.
    #[cfg(test)]
    pub(crate) fn apply_wiring_sync_for_tests(&mut self, path: &std::path::Path) {
        let _ = self;
        let result = apply_wiring_sync_at(path, None);
        assert!(
            result.is_ok(),
            "the wiring sync should succeed in tests: {result:?}"
        );
    }

    /// The account dialog saved or deleted an account: reload the app's
    /// own account list (the sidebar switcher) from disk so the new account
    /// appears immediately.
    pub(crate) fn reload_accounts_after_dialog(&mut self) {
        if let Some(path) = self.path.clone() {
            if self.accounts.reload(Some(&path)).is_err() {
                self.accounts = AccountsView::new(Some(&path));
            }
        }
    }

    /// Opens the settings dialog over the current settings.
    pub(crate) fn open_settings_dialog(&mut self) {
        let path = crate::settings::Settings::path_for(self.path.as_deref());
        let settings = self.settings.clone();
        self.settings_dialog.open_with(settings, path);
    }

    /// Takes saved settings from the dialog: appearance goes to the UI now,
    /// the editor settings are read by the preview every frame.
    fn apply_settings(&mut self, new: crate::settings::Settings, ui: Option<&mut Ui<'_>>) {
        // Only a changed preference touches the process-wide language: an
        // unrelated settings save must not reset the interface language
        // (or, in tests, switch it to the host's system locale).
        let preference_changed = self.settings.language != new.language;
        let resolved = if preference_changed {
            Some(crate::i18n::effective_language(new.language))
        } else {
            None
        };
        let language_changed = resolved.is_some_and(|lang| lang != crate::i18n::current());
        self.settings = new;
        if language_changed {
            crate::i18n::set_language(resolved.expect("checked above"));
            // The menu bar's titles are built when the item is created:
            // drop it so the next update builds it in the new language.
            self.status = None;
            self.status_rx = None;
            self.status_booted = false;
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        }
        let appearance = self.settings.appearance.unwrap_or(Appearance::System);
        if self.appearance != appearance {
            self.appearance = appearance;
            if let Some(ui) = ui {
                ui.set_appearance(appearance);
                self.applied_appearance = Some(appearance);
            }
        }
    }

    /// The GUI's current settings (appearance + editor display).
    pub fn settings(&self) -> &crate::settings::Settings {
        &self.settings
    }

    /// The appearance the app is switching to / showing.
    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    /// The account the sidebar's foot shows: the one whose repositories are
    /// listed, or the config's default when none is picked yet.
    fn current_account(&self) -> Option<String> {
        self.repos.selected.clone().or_else(|| {
            self.accounts
                .state
                .accounts
                .first()
                .map(|row| row.name.clone())
        })
    }
}

impl App for KovaApp {
    /// Runs before frames: keeps the waker for background jobs, and takes
    /// the clone's news -- progress into the card that shows it, a finished
    /// clone into the browser.
    fn update(&mut self, app: &mut cpui::AppControl<'_>) {
        self.waker = Some(app.waker());
        // The menu bar item is created once, after the event loop is up
        // so its actions have a waker to call. Without one (non-macOS)
        // the app keeps plain window behaviour and quits with its last
        // window.
        if !self.status_booted {
            self.status_booted = true;
            let (sender, receiver) = std::sync::mpsc::channel();
            self.status_rx = Some(receiver);
            self.status = crate::macos_status::spawn(sender, app.waker());
        }
        // Sparkle owns automatic updates when the app bundle carries its
        // framework. A plain `cargo run` has no framework; the old
        // release-page check remains as the fallback.
        if !self.sparkle_booted {
            self.sparkle_booted = true;
            let _ = crate::macos_updates::start();
        }
        // A Dock click on macOS asks for a window back.
        if app.reopened() && app.windows().is_empty() {
            app.open_window(Window::MAIN, main_options());
        }
        let actions: Vec<_> = self
            .status_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for action in actions {
            match self.handle_status_action(action) {
                Some(AppRequest::OpenMain) => app.open_window(Window::MAIN, main_options()),
                Some(AppRequest::Quit) => app.quit(),
                Some(AppRequest::OpenSettings) => self.open_settings_dialog(),
                None => {}
            }
        }
        // The account dialog's authorization and keychain work: spawn a
        // pending CLI login behind a pty, apply queued keychain actions,
        // and run the (fast, read-only) credential probe when asked.
        if self.accounts_dialog.open {
            if let Some((program, args, auto)) = self.accounts_dialog.take_pending_auth() {
                let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
                match crate::auth_session::spawn_with(&program, &arg_refs, app.waker(), auto) {
                    Ok(session) => {
                        self.accounts_dialog.session = Some(session);
                        self.accounts_dialog.session_settled = false;
                    }
                    Err(error) => {
                        self.accounts_dialog.cred_notice = Some(error);
                        self.accounts_dialog.cred_notice_ok = false;
                    }
                }
            }
            if let Some(action) = self.accounts_dialog.take_pending_credential() {
                self.accounts_dialog
                    .apply_credential(action, &crate::credentials::ProcessRun);
            }
            let authorized = self.accounts_dialog.poll_auth_finished();
            if authorized && self.accounts_dialog.auth_auto {
                // GitHub: ask who was just authorized and fill the form from
                // the answer (login, email, git name, default match).
                match crate::credentials::github_identity(&crate::credentials::ProcessRun) {
                    Ok(identity) => self.accounts_dialog.apply_github_identity(identity),
                    Err(error) => {
                        self.accounts_dialog.cred_notice = Some(crate::i18n::fill(
                            crate::i18n::t("获取 GitHub 账号信息失败：{}"),
                            &[crate::i18n::arg(&error)],
                        ));
                        self.accounts_dialog.cred_notice_ok = false;
                    }
                }
            }
            if let Some(receiver) = &self.accounts_cred_rx {
                if let Ok((key, result)) = receiver.try_recv() {
                    self.accounts_cred_rx = None;
                    self.accounts_dialog.apply_credential_result(key, result);
                }
            }
            if self.accounts_dialog.needs_cred_check {
                self.accounts_dialog.needs_cred_check = false;
                if let Some(key) = self.accounts_dialog.begin_credential_check() {
                    let (sender, receiver) = std::sync::mpsc::channel();
                    self.accounts_cred_rx = Some(receiver);
                    let waker = app.waker();
                    std::thread::spawn(move || {
                        let result = crate::credentials::check(
                            &key.0,
                            key.1.as_deref(),
                            &key.2,
                            &crate::credentials::ProcessRun,
                        );
                        let _ = sender.send((key, result));
                        waker.wake();
                    });
                }
            }
            if let Some(receiver) = &self.accounts_check_rx {
                if let Ok(result) = receiver.try_recv() {
                    self.accounts_check_rx = None;
                    self.accounts_dialog.set_account_check(result);
                }
            }
            if let Some((name, provider, url, login)) = self.accounts_dialog.take_account_check() {
                let path = self.path.clone();
                let (sender, receiver) = std::sync::mpsc::channel();
                self.accounts_check_rx = Some(receiver);
                let waker = app.waker();
                std::thread::spawn(move || {
                    let result = check_added_account(
                        path.as_deref(),
                        &name,
                        &provider,
                        url.as_deref(),
                        &login,
                    );
                    let _ = sender.send(result);
                    waker.wake();
                });
            }
            if let Some(receiver) = &self.gitlab_connect_rx {
                if let Ok((scheme, host, result)) = receiver.try_recv() {
                    self.gitlab_connect_rx = None;
                    self.accounts_dialog
                        .apply_gitlab_connect(&scheme, &host, result);
                }
            }
            if let Some((scheme, host, login, token)) = self.accounts_dialog.take_gitlab_connect() {
                let (sender, receiver) = std::sync::mpsc::channel();
                self.gitlab_connect_rx = Some(receiver);
                let waker = app.waker();
                std::thread::spawn(move || {
                    let result = crate::credentials::gitlab_user(&scheme, &host, &login, &token)
                        .and_then(|user| {
                            crate::credentials::apply_keychain(
                                &crate::credentials::CredentialAction::Store {
                                    scheme: scheme.clone(),
                                    host: host.clone(),
                                    username: user.username.clone(),
                                    secret: token.clone(),
                                },
                                &crate::credentials::ProcessRun,
                            )?;
                            Ok(user)
                        });
                    let _ = sender.send((scheme, host, result));
                    waker.wake();
                });
            }
            if let Some(receiver) = &self.gitlab_discovery_rx {
                if let Ok(servers) = receiver.try_recv() {
                    self.gitlab_discovery_rx = None;
                    self.accounts_dialog.apply_discovered_servers(servers);
                }
            }
            if self.accounts_dialog.wants_gitlab_discovery() {
                self.accounts_dialog.start_gitlab_discovery();
                let (sender, receiver) = std::sync::mpsc::channel();
                self.gitlab_discovery_rx = Some(receiver);
                let waker = app.waker();
                std::thread::spawn(move || {
                    let servers =
                        crate::credentials::discover_servers(&crate::credentials::ProcessRun);
                    let _ = sender.send(servers);
                    waker.wake();
                });
            }
        } else {
            self.accounts_cred_rx = None;
        }
        if self.accounts_dialog.take_accounts_changed() {
            self.reload_accounts_after_dialog();
        }
        if self.accounts_dialog.take_wiring_sync_requested() {
            let waker = app.waker();
            self.begin_wiring_sync(Some(&waker));
        }
        self.poll_wiring_sync();
        // Update check: a result that landed shows as a popup; a
        // request starts the check on a thread of its own (the request
        // is network I/O, never on the frame loop).
        if let Some(receiver) = &self.update_rx {
            if let Ok(result) = receiver.try_recv() {
                self.update_rx = None;
                let alert = self.apply_update_result(result);
                crate::macos_dialog::show_update_alert(&alert);
            }
        }
        // The changelog is a standalone system dialog too, not an in-app
        // modal: show it after the frame that requested it has finished.
        if self.changelog_requested {
            self.changelog_requested = false;
            crate::macos_dialog::show_scrollable_text(
                crate::i18n::t("更新日志"),
                &crate::changelog::full_text(crate::i18n::current()),
                crate::i18n::t("确定"),
            );
        }
        if self.update_check_requested {
            self.update_check_requested = false;
            if !self.update_checking {
                if crate::macos_updates::check_for_updates().is_ok() {
                    // Sparkle owns the update window; the About page's
                    // "checking" line is no longer the feedback.
                    self.settings_dialog.status = None;
                } else {
                    self.update_checking = true;
                    if self.settings_dialog.open {
                        self.settings_dialog.status = Some(crate::i18n::t("检查中…").to_string());
                    }
                    let (sender, receiver) = std::sync::mpsc::channel();
                    self.update_rx = Some(receiver);
                    let waker = app.waker();
                    std::thread::spawn(move || {
                        let result = crate::update_check::check(
                            crate::update_check::current_version(),
                            crate::update_check::DEFAULT_FEED,
                        );
                        let _ = sender.send(result);
                        waker.wake();
                    });
                }
            }
        }
        // A different account selected: the previous account's preview is
        // not this account's repository, so clear it rather than showing a
        // file tree that belongs to someone else (R8); the listing refreshes
        // automatically (the button and account switches use begin_refresh).
        if self.last_selected_account != self.repos.selected {
            self.last_selected_account = self.repos.selected.clone();
            self.files = files_view::FilesView::new();
        }
        let cache = repos_cache_path(self.path.as_deref());
        if let Some(repo) = self.repos.poll(cache.as_deref()) {
            self.files.open(&repo);
            self.repos.remember(&repo_full_name(&repo));
        }
        // A remote repository's worker answers asynchronously; its events
        // are applied here, off the frame loop, and the worker's waker
        // asks for the frame that shows them (R15).
        self.files.poll_remote();
        if repos_view::poll_refresh(&mut self.repos) {
            // No repositories under the selected account: there is nothing
            // to preview, so the old file tree and history go too.
            let selected_empty = match &self.repos.selected {
                Some(name) => self
                    .repos
                    .state
                    .groups
                    .iter()
                    .find(|group| &group.account == name)
                    .is_none_or(|group| group.repos.is_empty()),
                None => self
                    .repos
                    .state
                    .groups
                    .iter()
                    .all(|group| group.repos.is_empty()),
            };
            if selected_empty {
                self.files = files_view::FilesView::new();
            }
        }
        // The avatars, once per run: the account at the foot is the first
        // thing the eye finds, and a faceless first minute is a first
        // minute the tool did not try (R8). Asked for on a thread of its
        // own -- gh and the CDN each cost real time -- and landed by a
        // waker request once fetched, so the frames never block.
        if !self.avatars_asked {
            self.avatars_asked = true;
            let path = self.path.clone();
            let waker = app.waker();
            std::thread::spawn(move || {
                let Some(path) = path else { return };
                let Ok(config) = kova::config::Config::load(&path) else {
                    return;
                };
                // A GUI app's PATH is the system's bare one -- /usr/bin and
                // friends -- and gh lives in /opt/homebrew/bin or
                // /usr/local/bin, so `gh` is simply not found and the
                // avatar never arrives (the bug this replaces). The usual
                // locations are added for this thread only: the shell's
                // own PATH, then Homebrew's, then Cargo's.
                let mut path_env = std::env::var_os("PATH").unwrap_or_default();
                let additions = std::env::var_os("HOME")
                    .map(|home| {
                        let home = std::path::PathBuf::from(home);
                        [
                            home.join(".cargo/bin"),
                            std::path::PathBuf::from("/opt/homebrew/bin"),
                            std::path::PathBuf::from("/usr/local/bin"),
                        ]
                    })
                    .unwrap_or_default();
                for addition in additions.iter().rev() {
                    path_env =
                        format!("{}:{}", addition.display(), path_env.to_string_lossy()).into();
                }
                std::env::set_var("PATH", path_env);
                let runner = kova::sources::ProcessRunner::unshimmed();
                let mut fetched: Vec<(String, cpui::Bitmap)> = Vec::new();
                for account in &config.accounts {
                    if let Some(avatar) = model::fetch_avatar(&account.login, &runner) {
                        fetched.push((account.name.clone(), avatar));
                    }
                }
                // The results land in the shared store, and the waker asks
                // for the frame that shows them.
                if !fetched.is_empty() {
                    let mut store = avatars().lock().expect("the avatar store");
                    for (name, bitmap) in fetched {
                        store.insert(name, bitmap);
                    }
                    drop(store);
                    waker.wake();
                }
            });
        }
        // Take what the thread fetched, if anything has landed.
        if !self.avatars_taken {
            let mut store = avatars().lock().expect("the avatar store");
            if !store.is_empty() {
                self.avatars_taken = true;
                self.repos.avatars = std::mem::take(&mut *store);
            }
        }
        // With a menu bar item the app outlives its windows -- that is
        // what the Quit item is for. Without one, closing the window
        // still ends the app, as before.
        if self.status_booted && self.status.is_none() && app.windows().is_empty() {
            app.quit();
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        if self.applied_appearance != Some(self.appearance) {
            ui.set_appearance(self.appearance);
            self.applied_appearance = Some(self.appearance);
        }
        self.inspector.begin();
        ui.column().w_fill().h_fill().children(|ui| {
            render_title_bar(ui, self);
            ui.row().w_fill().h_fill().children(|ui| {
                render_sidebar(ui, self);
                render_main(ui, self);
            });
        });
        // Clone confirmation and folder pick: the alert dialog needs an
        // explicit open; the picked folder starts the background clone
        // through the same worker the cards use.
        if let Some((name, url)) = self.repos.confirm_clone.clone() {
            if !ui.is_dialog_open("confirm-clone") {
                ui.open_dialog("confirm-clone");
            }
            let dialog = ui
                .alert_dialog(
                    "confirm-clone",
                    crate::i18n::fill(crate::i18n::t("克隆 {}？"), &[crate::i18n::arg(&name)]),
                )
                .description(crate::i18n::t(
                    "选择存放位置后开始克隆；token 按需读取，不写入配置。",
                ))
                .confirm(crate::i18n::t("选择位置并克隆"))
                .cancel(crate::i18n::t("取消"));
            if dialog.confirmed() {
                self.repos.confirm_clone = None;
                self.clone_pick = Some((name.clone(), url));
                ui.show_file_dialog(("clone", name), cpui::FileDialog::open_folder());
            } else if !ui.is_dialog_open("confirm-clone") {
                // Cancelled or dismissed with Escape.
                self.repos.confirm_clone = None;
            }
        }
        if let Some((name, _url)) = self.clone_pick.clone() {
            let key = ("clone", name.clone());
            if let Some(outcome) = ui.file_dialog_outcome(key) {
                let chosen = match outcome {
                    cpui::FileDialogOutcome::Chosen(paths) => paths.first().cloned(),
                    _ => None,
                };
                self.clone_pick = None;
                if let Some(dir) = chosen {
                    let found = self.repos.state.groups.iter().find_map(|group| {
                        group
                            .repos
                            .iter()
                            .find(|repo| repo.full_name == name)
                            .map(|repo| (group.account.clone(), repo.clone()))
                    });
                    if let Some((account, repo)) = found {
                        repos_view::start_clone(
                            &mut self.repos,
                            self.path.as_deref(),
                            self.waker.as_ref(),
                            &account,
                            &repo,
                            dir,
                        );
                    } else {
                        self.repos.error = Some(crate::i18n::fill(
                            crate::i18n::t("仓库 {} 不在当前列表里"),
                            &[crate::i18n::arg(&name)],
                        ));
                    }
                }
            }
        }
        crate::accounts_dialog::show(ui, &mut self.accounts_dialog, self.path.as_deref());
        crate::settings_dialog::show(ui, &mut self.settings_dialog);
        if let Some(new) = self.settings_dialog.take_changed() {
            self.apply_settings(new, Some(ui));
        }
        if self.settings_dialog.take_check_update_requested() && !self.update_checking {
            self.update_check_requested = true;
            self.settings_dialog.status = Some(crate::i18n::t("检查中…").to_string());
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        }
        if self.settings_dialog.take_changelog_requested() {
            self.changelog_requested = true;
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        }
        // Last, so it is the topmost hit: the picker's click copies the
        // element under it instead of pressing it.
        self.inspector.overlay(ui);
    }
}

/// The avatars the background thread fetched, waiting for a frame to take
/// them. A global rather than a channel: the app's `update` runs before
/// every frame and reads it without ceremony.
static AVATARS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, cpui::Bitmap>>,
> = std::sync::OnceLock::new();

/// The avatar store, built on first use.
fn avatars() -> &'static std::sync::Mutex<std::collections::HashMap<String, cpui::Bitmap>> {
    AVATARS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// The repository's full name, as the listing spells it, from its path:
/// the directory's name is the repository's name, and the parent's name
/// is its owner's -- the shape GitHub itself clones into.
/// Checks a just-saved account: GitLab by listing its repositories through
/// the API (proves the token works), the CLI providers by their login
/// probe. The reason is shown in the dialog's foot.
/// Runs the same engine `kova sync --write` runs: plan the generated files
/// from the saved accounts.toml and apply them under its own `git/`
/// directory. The binary path baked into the credential helper is this
/// executable, the way the CLI's own sync would resolve it.
fn apply_wiring_sync(config_path: &std::path::Path) -> Result<String, String> {
    apply_wiring_sync_at(config_path, user_gitconfig().as_deref())
}

/// [`apply_wiring_sync`] with the user's gitconfig named explicitly. `None`
/// skips the include line, which is what a test wants: writing it would
/// edit the developer's own `~/.gitconfig`.
fn apply_wiring_sync_at(
    config_path: &std::path::Path,
    gitconfig: Option<&std::path::Path>,
) -> Result<String, String> {
    let config = kova::config::Config::load(config_path).map_err(|error| error.to_string())?;
    // The journal lives beside the accounts file, which is the directory
    // `uninstall` reads it from -- `KOVA_CONFIG` moves both together.
    let journal_dir = config_path
        .parent()
        .ok_or_else(|| "no directory for the accounts file".to_string())?
        .to_path_buf();
    let dir = journal_dir.join("git");
    // The generated rules are only reached if the user's gitconfig includes
    // them. `kova init` writes that line; so does saving an account here, so
    // the app is self-sufficient: add an account and the identity switching
    // works, without a terminal.
    if let Some(gitconfig) = gitconfig {
        ensure_gitconfig_include(&journal_dir, &dir.join("includes.gitconfig"), gitconfig)?;
    }
    let binary = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .display()
        .to_string();
    let plan = kova::sync::plan(&config, &dir, &binary);
    let changed = kova::sync::apply(&plan).map_err(|error| error.to_string())?;
    let names = changed
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if names.is_empty() {
        Ok(crate::i18n::t("已应用接线：无改动").to_string())
    } else {
        Ok(crate::i18n::fill(
            crate::i18n::t("已应用接线：{}"),
            &[crate::i18n::arg(&names)],
        ))
    }
}

/// The gitconfig git actually reads: `GIT_CONFIG_GLOBAL` when it is set
/// (git honours it over the home file), else `~/.config/git/config` when
/// that exists, else `~/.gitconfig` -- the same order `kova init` uses.
fn user_gitconfig() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("GIT_CONFIG_GLOBAL") {
        let path = std::path::PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    let home = std::path::PathBuf::from(home);
    let xdg = home.join(".config/git/config");
    Some(if xdg.exists() {
        xdg
    } else {
        home.join(".gitconfig")
    })
}

/// Appends the `[include] path = ...` line for `includes` to `gitconfig`
/// when it is not there yet. Returns whether the file was written.
///
/// The markers are `kova init`'s own, so a file that already includes the
/// generated rules through the tilde form is not given a second copy, and
/// re-saving an account never grows the file (R8: no duplicate rules that
/// quietly change the order git applies them in).
///
/// The write goes through [`kova::init::write_with_journal`], with the journal
/// in `journal_dir` -- the directory the accounts file lives in, which is the
/// one `uninstall` reads. This used to be a hand-rolled temporary-file-plus-
/// rename here: it kept the file from being truncated, and left `uninstall` no
/// record of the edit at all, so uninstalling after using the app left the
/// include line behind (R8).
fn ensure_gitconfig_include(
    journal_dir: &std::path::Path,
    includes: &std::path::Path,
    gitconfig: &std::path::Path,
) -> Result<bool, String> {
    let snippet = match std::env::var_os("HOME").map(std::path::PathBuf::from) {
        Some(home) => kova::init::Snippet::gitconfig_include(includes, &home),
        None => kova::init::Snippet::gitconfig_include(includes, includes),
    };
    // `write_with_journal` writes the file it is handed, not the directory above
    // it. `GIT_CONFIG_GLOBAL` can name a gitconfig in a tree that is not there
    // yet; when the file itself exists its directory does too, so this only
    // runs for a first write.
    if let Some(parent) = gitconfig.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let wrote = kova::init::write_with_journal(
        journal_dir,
        gitconfig,
        kova::installed::Kind::GitconfigInclude,
        &snippet.contents,
        &snippet.markers,
        &kova::installed::now_rfc3339(),
    )?;
    Ok(wrote.changed)
}

fn check_added_account(
    config: Option<&std::path::Path>,
    name: &str,
    provider: &str,
    url: Option<&str>,
    login: &str,
) -> Result<String, String> {
    if provider == "gitlab" {
        let Some(config) = config else {
            return Err(crate::i18n::t("没有可用的账号配置文件").to_string());
        };
        let config = kova::config::Config::load(config)
            .map_err(|error| crate::messages::config_error(&error.to_string()))?;
        let account = config
            .accounts
            .iter()
            .find(|account| account.name == name)
            .ok_or_else(|| {
                crate::i18n::fill(
                    crate::i18n::t("没有名为 {} 的账号"),
                    &[crate::i18n::arg(&name)],
                )
            })?;
        let runner = kova::sources::ProcessRunner::unshimmed();
        let group = crate::model::list_gitlab_group(account, &runner)?;
        return Ok(crate::i18n::fill(
            crate::i18n::t("检查通过：{} 个仓库"),
            &[crate::i18n::arg(&group.repos.len())],
        ));
    }
    match crate::credentials::check(provider, url, login, &crate::credentials::ProcessRun)? {
        status if status.authorized => Ok(status.detail),
        status => Err(status.detail),
    }
}

fn repo_full_name(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let owner = path
        .parent()
        .and_then(|parent| parent.file_name())
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    if owner.is_empty() {
        name
    } else {
        format!("{owner}/{name}")
    }
}

/// The toolbar at the top, in the system's title bar: the fold and the
/// doctor as icons beside the traffic lights, the app's name, and the
/// refresh at the far end.
///
/// The window's traffic lights are the system's -- the app draws none of
/// its own. The bar keeps clear of them via the title bar insets and
/// drags the window as a title bar should.
fn render_title_bar(ui: &mut Ui<'_>, app: &mut KovaApp) {
    let theme = ui.theme();

    let bar = ui.title_bar_insets();
    ui.column().w_fill().children(|ui| {
        // The toolbar, on the system lights' own line: the lights sit in
        // the title bar's strip (insets.height, ~28px), vertically
        // centred on it, at the very top of the window. The row that
        // holds the icons starts at y=0 and is exactly that tall, so its
        // centre is the lights' centre; the small buttons (24px) fit the
        // strip, where the default 32px ones overflowed it and sat low
        // (the misalignment this replaces, caught by the test below).
        // The bar's visual height is the background below the row.
        // The toolbar buttons are the default 32px (readable icons); the
        // row is as tall as they are and shifted up by 2px, so their
        // centre lands on the lights' centre (insets.height / 2, 14px)
        // -- the same line, readable size (R8).
        let strip = bar.height.max(28.0);
        ui.column().w_fill().h(45.0).bg(theme.muted).children(|ui| {
            ui.row()
                .w_fill()
                .h(32.0)
                .offset(0.0, (strip - 32.0) / 2.0)
                .pl(bar.left + 8.0)
                .pr(6)
                .gap(4)
                .items_center()
                .drag_window()
                .children(|ui| {
                    // The fold: a toolbar icon, as the reference design has it
                    // -- the sidebar's own toggle, not a handle on a seam and
                    // not a chevron that reads as "back".
                    let fold = ui
                        .button(crate::i18n::t("切换侧栏"))
                        .icon(if app.nav_collapsed {
                            IconName::SidebarCollapsed
                        } else {
                            IconName::Sidebar
                        })
                        .icon_only()
                        .ghost()
                        .tooltip(if app.nav_collapsed {
                            crate::i18n::t("展开侧栏")
                        } else {
                            crate::i18n::t("折叠侧栏")
                        })
                        .response();
                    app.inspector.add(
                        crate::i18n::t("工具栏按钮"),
                        if app.nav_collapsed {
                            crate::i18n::t("展开侧栏")
                        } else {
                            crate::i18n::t("折叠侧栏")
                        },
                        fold.rect(),
                    );
                    if fold.clicked() {
                        app.nav_collapsed = !app.nav_collapsed;
                    }

                    // The doctor: an icon beside the fold, its findings in a
                    // popover under it. The panel is gone; the check is not --
                    // it runs on demand and says what it found, there (R12).
                    let doctor = ui
                        .button(crate::i18n::t("诊断"))
                        .icon(IconName::ShieldCheck)
                        .icon_only()
                        .ghost()
                        .tooltip(crate::i18n::t("诊断接线"))
                        .response();
                    app.inspector.add(
                        crate::i18n::t("工具栏按钮"),
                        crate::i18n::t("诊断"),
                        doctor.rect(),
                    );
                    if doctor.clicked() && app.doctor.state.is_none() {
                        // The places are resolved exactly as the CLI's
                        // `uninstall` resolves them, so the GUI and the CLI
                        // list the same undo set on the same machine: the
                        // library's own `from_env`, never a guess of the
                        // app's (R8).
                        app.doctor
                            .run(app.path.as_deref(), &kova::uninstall::Places::from_env());
                    }
                    ui.popover(&doctor).children(|ui| {
                        let theme = ui.theme();
                        // The wiring preview, at the top: the same card the
                        // doctor panel shows, from the same `DoctorView` and
                        // the same write path, so the two surfaces can never
                        // disagree. Only once there is something to show it
                        // against -- before the first run the popover says
                        // the check is running, and an empty card under that
                        // would read as a finding (R8).
                        if app.doctor.state.is_some() {
                            doctor_view::render_undo_card(ui, &mut app.doctor, app.path.as_deref());
                        }
                        match &app.doctor.state {
                            None => {
                                ui.text(crate::i18n::t("检查中…")).muted().text_sm();
                            }
                            Some(state) => {
                                let problems = state
                                    .findings
                                    .iter()
                                    .filter(|f| f.level == kova::doctor::Level::Problem)
                                    .count();
                                let warnings = state
                                    .findings
                                    .iter()
                                    .filter(|f| f.level == kova::doctor::Level::Warn)
                                    .count();
                                let oks = state
                                    .findings
                                    .iter()
                                    .filter(|f| f.level == kova::doctor::Level::Ok)
                                    .count();
                                let infos = state
                                    .findings
                                    .iter()
                                    .filter(|f| f.level == kova::doctor::Level::Info)
                                    .count();
                                ui.row().gap(16).children(|ui| {
                                    for (label, count, colour) in [
                                        (crate::i18n::t("通过"), oks, theme.success),
                                        (crate::i18n::t("警告"), warnings, theme.warning),
                                        (crate::i18n::t("错误"), problems, theme.danger),
                                        (crate::i18n::t("提示"), infos, theme.muted),
                                    ] {
                                        ui.column().gap(1).children(|ui| {
                                            ui.text(label).muted().text_size(11.0);
                                            ui.text(count.to_string())
                                                .text_size(17.0)
                                                .font_semibold()
                                                .text_color(colour);
                                        });
                                    }
                                });
                                for finding in &state.findings {
                                    if finding.level == kova::doctor::Level::Problem
                                        || finding.level == kova::doctor::Level::Warn
                                        || finding.level == kova::doctor::Level::Info
                                    {
                                        ui.row().gap(6).items_start().children(|ui| {
                                            let colour =
                                                doctor_view::level_color(finding.level, &theme);
                                            ui.column().w(3.0).rounded(2.0).bg(colour);
                                            ui.column().gap(2).children(|ui| {
                                                ui.text(finding.check.clone())
                                                    .font_semibold()
                                                    .text_sm();
                                                ui.text(crate::messages::config_error(
                                                    &finding.message,
                                                ))
                                                .muted()
                                                .text_sm();
                                            });
                                        });
                                    }
                                }
                                if problems == 0 && warnings == 0 {
                                    ui.text(crate::i18n::t("接线全部正常")).muted().text_sm();
                                }
                            }
                        }
                        if let Some(error) = &app.doctor.error {
                            ui.text(error.clone()).text_color(theme.danger).text_sm();
                        }
                    });

                    ui.spacer();

                    // The refresh: the listing is the sidebar's content, so its
                    // refresh lives where the toolbar's actions live.
                    let refresh = ui
                        .button(crate::i18n::t("刷新仓库列表"))
                        .icon(IconName::Refresh)
                        .icon_only()
                        .ghost()
                        .tooltip(crate::i18n::t("刷新仓库列表"))
                        .response();
                    app.inspector.add(
                        crate::i18n::t("工具栏按钮"),
                        crate::i18n::t("刷新仓库列表"),
                        refresh.rect(),
                    );
                    if refresh.clicked() {
                        if let Some(waker) = app.waker.clone() {
                            repos_view::begin_refresh(&mut app.repos, app.path.as_deref(), waker);
                        } else {
                            repos_view::refresh(&mut app.repos, app.path.as_deref());
                        }
                    }
                    // The theme switch: one icon cycling 跟随系统 → 浅色 →
                    // 深色, the same three choices as the menu bar and the
                    // settings page; the glyph shows the current mode.
                    let (theme_icon, theme_name) = match app.appearance {
                        Appearance::System => (IconName::Contrast, crate::i18n::t("跟随系统")),
                        Appearance::Light => (IconName::Sun, crate::i18n::t("浅色")),
                        Appearance::Dark => (IconName::Moon, crate::i18n::t("深色")),
                    };
                    let theme_button = ui
                        .button(crate::i18n::t("切换主题"))
                        .icon(theme_icon)
                        .icon_only()
                        .ghost()
                        .tooltip(crate::i18n::fill(
                            crate::i18n::t("切换主题（当前：{}）"),
                            &[crate::i18n::arg(&theme_name)],
                        ))
                        .response();
                    app.inspector.add(
                        crate::i18n::t("工具栏按钮"),
                        crate::i18n::t("切换主题"),
                        theme_button.rect(),
                    );
                    if theme_button.clicked() {
                        let next = match app.appearance {
                            Appearance::System => Appearance::Light,
                            Appearance::Light => Appearance::Dark,
                            Appearance::Dark => Appearance::System,
                        };
                        app.appearance = next;
                        app.applied_appearance = Some(next);
                        ui.set_appearance(next);
                        app.settings.appearance = Some(next);
                        if let Some(path) = crate::settings::Settings::path_for(app.path.as_deref())
                        {
                            let _ = app.settings.save(&path);
                        }
                    }
                    // The settings: the gear at the toolbar's right end, as
                    // the reference puts it in the window's corner.
                    let gear = ui
                        .button(crate::i18n::t("设置"))
                        .icon(IconName::Gear)
                        .icon_only()
                        .ghost()
                        .tooltip(crate::i18n::t("设置"))
                        .response();
                    app.inspector.add(
                        crate::i18n::t("工具栏按钮"),
                        crate::i18n::t("设置"),
                        gear.rect(),
                    );
                    if gear.clicked() {
                        app.open_settings_dialog();
                    }
                });
        });
        ui.row().w_fill().h(1.0).bg(theme.border);
    });
}

/// The sidebar: the repository list itself, searchable, grouped by
/// account, with the account at its foot -- the reference design's shape.
///
/// Collapsed, it eases away to nothing: the toolbar's icon is the way
/// back, and nothing of the list is left peeking (a half-width sidebar of
/// truncated names is neither collapsed nor usable, R8).
fn render_sidebar(ui: &mut Ui<'_>, app: &mut KovaApp) {
    let theme = ui.theme();

    let slide = cpui::Motion::new(0.22).cubic_bezier(0.2, 0.0, 0.0, 1.0);
    let t = ui.animate_with("sidebar", if app.nav_collapsed { 1.0 } else { 0.0 }, slide);
    let width = 240.0 * (1.0 - t);
    if width < 1.0 {
        return;
    }

    ui.column()
        .w(width)
        .h_fill()
        .pt(10.0)
        .bg(theme.muted)
        .children(|ui| {
            // The search and the visibility filter, at the top: the list
            // is the sidebar, so the ways of narrowing it are the first
            // things in it. The filter choices are all spelled out --
            // three visible options, not an icon whose meaning the user
            // has to guess (the mystery icon the user marked wrong).
            ui.row().w_fill().px(8).children(|ui| {
                let search = ui
                    .text_input(&mut app.repos.search)
                    .icon(IconName::Search)
                    .placeholder(crate::i18n::t("搜索仓库"))
                    .w_fill()
                    .response();
                app.inspector.add(
                    crate::i18n::t("侧栏搜索框"),
                    crate::i18n::t("搜索仓库"),
                    search.rect(),
                );
            });
            let (_, filter) = ui.row().w_fill().px(8).children_with_response(|ui| {
                ui.segmented(&mut app.repos.filter)
                    .small()
                    .children(|group| {
                        group.item(repos_view::RepoFilter::All, crate::i18n::t("全部"));
                        group.item(repos_view::RepoFilter::Private, crate::i18n::t("仅私有"));
                        group.item(repos_view::RepoFilter::Public, crate::i18n::t("仅公开"));
                        group.item(repos_view::RepoFilter::Cloned, crate::i18n::t("已克隆"));
                    });
            });
            app.inspector.add(
                crate::i18n::t("筛选"),
                crate::i18n::t("全部 / 仅私有 / 仅公开"),
                filter.rect(),
            );

            // A refresh is running: say so here, where the list is --
            // the repositories panel's own loading row is not on screen in
            // this layout, so a switch would otherwise look frozen.
            if app.repos.refreshing {
                ui.row()
                    .w_fill()
                    .px(8)
                    .py(6)
                    .gap(8)
                    .items_center()
                    .children(|ui| {
                        ui.button(crate::i18n::t("正在刷新仓库列表…"))
                            .loading(true)
                            .small()
                            .ghost();
                        ui.text(crate::i18n::t("正在刷新仓库列表…"))
                            .muted()
                            .text_sm();
                    });
            }
            // A listing failure is a fact about the account: shown here,
            // not swallowed (a GitLab token/scope error used to vanish and
            // leave an empty list).
            for (account, message) in &app.repos.state.failures {
                crate::widgets::error_banner(
                    ui,
                    format!(
                        "{account}：{}",
                        crate::messages::repos_error(account, message)
                    ),
                );
            }
            if let Some(error) = &app.repos.error {
                crate::widgets::error_banner(ui, error.clone());
            }

            // The list, scrolling: the repositories in the shared order
            // (own first by recency, then the rest), the shared filter
            // and search applied -- one function decides what both this
            // list and the cards show, so they cannot disagree (R8).
            let repos = repos_view::ordered_filtered_with_accounts(&app.repos, app.path.as_deref());
            let listed = app.repos.state.listed;
            let list_pane = ui
                .scroll()
                .w_fill()
                .h_fill()
                .px(8)
                .gap(2)
                .children_with_response(|ui| {
                    if !listed {
                        ui.text(crate::i18n::t("点右上「刷新仓库列表」列出仓库"))
                            .muted()
                            .text_sm();
                    } else if repos.is_empty() && !app.repos.refreshing {
                        ui.text(crate::i18n::t("这些账号下没有仓库"))
                            .muted()
                            .text_sm();
                    }
                    {
                        for (account_name, provider, repo) in &repos {
                            let local = repo.local_path.is_some();
                            let selected = app.files.repo().is_some_and(|open| {
                                repo.local_path.as_ref().is_some_and(|path| open == path)
                            }) || (app.files.is_remote()
                                && app.files.is_repo(account_name, &repo.full_name));
                            // The row is a column so the description sits
                            // under the name, and the whole of it -- both
                            // lines -- is the hover's and the selection's
                            // ground, not one line of it: a hover that lit
                            // two half-rows is two rows pretending to be one
                            // (R8, the bug this replaces).
                            let ground = if selected {
                                theme.selection
                            } else {
                                theme.muted
                            };
                            // The hover: a grey clearly darker than the
                            // sidebar's own ground. The framework's default
                            // (secondary, 6% off white) was invisible beside
                            // the rows' white cards, and its cross-fade made
                            // every row the pointer crossed glow together --
                            // a hover that cannot be seen, or that covers its
                            // neighbours, is not a hover (R8).
                            let row = ui
                                .column()
                                .w_fill()
                                .gap(2)
                                .px(8)
                                .py(8)
                                .rounded(theme.radius)
                                .bg(ground)
                                .hover(|s| s.bg(theme::hover_row(theme.is_dark())))
                                .children_with_response(|ui| {
                                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                                        ui.icon(IconName::FileGit)
                                            .text_color(theme.muted_foreground);
                                        ui.text(repo.full_name.clone())
                                            .text_size(14.0)
                                            .font_medium()
                                            .truncate();
                                        ui.spacer();
                                        // The local mark: a check in the
                                        // green, the same mark the cards used.
                                        if local {
                                            ui.icon(IconName::Check).text_color(theme.success);
                                        } else if let Some(job) = app.repos.clone.as_ref() {
                                            // A clone is running: show its
                                            // progress on its row (or that this
                                            // row waits for the current one).
                                            let text = if job.repo == repo.full_name {
                                                crate::i18n::fill(
                                                    crate::i18n::t("克隆中 · {}"),
                                                    &[crate::i18n::arg(&job.progress)],
                                                )
                                            } else {
                                                crate::i18n::t("等待克隆").to_string()
                                            };
                                            ui.text(text).muted().text_size(11.0).truncate();
                                        } else {
                                            // The clone button, always there --
                                            // not on hover only, because a
                                            // hover-only affordance is one a
                                            // user has to hunt for, and the
                                            // whole row already answers
                                            // "open" with a click: this answers
                                            // "bring it here" (R8).
                                            if ui
                                                .button(crate::i18n::t("克隆"))
                                                .icon(IconName::Download)
                                                .icon_only()
                                                .ghost()
                                                .small()
                                                .tooltip(crate::i18n::t("克隆"))
                                                .clicked()
                                                && app.repos.clone.is_none()
                                            {
                                                app.repos.confirm_clone = Some((
                                                    repo.full_name.clone(),
                                                    repo.clone_url.clone(),
                                                ));
                                            }
                                        }
                                    });
                                    // The description, weakened: small, muted,
                                    // one line -- the second question a
                                    // browsing list answers, after "which
                                    // one?".
                                    if !repo.description.is_empty() {
                                        ui.text(repo.description.clone())
                                            .muted()
                                            .text_size(12.0)
                                            .truncate();
                                    }
                                });
                            app.inspector.add(
                                crate::i18n::t("仓库行"),
                                format!("{}（{}）", repo.full_name, repo.description),
                                row.1.rect(),
                            );
                            // The row's context menu, the same items as a
                            // card's: a right-click asks about the folder
                            // that is here, and the sidebar's list is where
                            // the user is looking when it asks. Cloned rows
                            // only -- an uncloned row has no folder to open
                            // or reveal, and items that do nothing are
                            // worse than no menu (R8).
                            if repo.local_path.is_some() {
                                ui.context_menu(&row.1)
                                    .children(|ui| repos_view::open_with_menu(ui, repo));
                            }
                            if row.1.clicked() {
                                if let Some(path) = repo.local_path.clone() {
                                    app.files.open(&path);
                                    app.repos.remember(&repo.full_name);
                                } else {
                                    // The repository's own account decides
                                    // whose token browses it: the row carries
                                    // the account it was listed under (R9).
                                    if provider == "github" || provider == "gitlab" {
                                        match app.path.clone() {
                                            Some(config) => app.files.open_remote(
                                                config,
                                                account_name.clone(),
                                                repo.full_name.clone(),
                                                app.waker.clone(),
                                            ),
                                            None => app.files.open_remote_without_config(
                                                account_name.clone(),
                                                repo.full_name.clone(),
                                            ),
                                        }
                                        app.repos.remember_remote(account_name, &repo.full_name);
                                    } else if app.repos.clone.is_none() {
                                        app.repos.confirm_clone =
                                            Some((repo.full_name.clone(), repo.clone_url.clone()));
                                    }
                                }
                            }
                        }
                    }
                });
            crate::widgets::boost_wheel_scroll(ui, &list_pane.1, 3.0);

            // The status bar: the running states in one place, at the
            // sidebar's foot. A clone's progress line is longer than a row
            // is wide, and a switch that looked frozen was the refresh's
            // other half -- both live here now, where neither is truncated
            // and neither is missed (R8).
            if let Some(status) = sidebar_status(app) {
                ui.row()
                    .w_fill()
                    .px(8)
                    .py(6)
                    .gap(8)
                    .items_center()
                    .children(|ui| {
                        ui.spinner().size(11.0);
                        ui.text(status).muted().text_size(11.0).truncate();
                    });
            }

            // The account, at the foot: the switchable identity this tool
            // exists for, where the reference design puts the user. The
            // avatar is the provider's mark; the menu switches accounts,
            // and the form that edits them is in it.
            render_account(ui, app);
        });
    let _ = theme;
}

/// The account at the sidebar's foot: the avatar, the name, and the menu
/// that switches -- one identity at a time, because one listing is one
/// account's view of the world (R9).
/// What the sidebar's status bar says, or `None` when nothing runs.
///
/// One line for the running states, in the order a user waits in them:
/// the clone first (it ends in a repository opening), the refresh
/// second (it ends in a list). Nothing running hides the bar -- a bar
/// that always said "空闲" would be noise the eye learns to skip (R8).
fn sidebar_status(app: &KovaApp) -> Option<String> {
    if let Some(job) = &app.repos.clone {
        return Some(crate::i18n::fill(
            crate::i18n::t("克隆中 · {} · {}"),
            &[crate::i18n::arg(&job.repo), crate::i18n::arg(&job.progress)],
        ));
    }
    if app.repos.refreshing {
        return Some(crate::i18n::t("正在刷新仓库列表…").to_string());
    }
    None
}

fn render_account(ui: &mut Ui<'_>, app: &mut KovaApp) {
    let theme = ui.theme();

    let current = app.current_account();
    let row = current
        .as_ref()
        .and_then(|name| {
            app.accounts
                .state
                .accounts
                .iter()
                .find(|account| &account.name == name)
        })
        .cloned();

    ui.column().w_fill().children(|ui| {
        ui.row().w_fill().h(1.0).bg(theme.border);
        let trigger = ui
            .row()
            .w_fill()
            .p(10)
            .gap(10)
            .items_center()
            .hover(|s| s.bg(theme.secondary))
            .children_with_response(|ui| {
                // The avatar: the account's own picture, fetched at listing
                // time; the login's initials until it arrives or if it
                // never does. A face, not a provider's mark (R8).
                let name = row.as_ref().map(|row| row.name.clone()).unwrap_or_default();
                // The avatar, placed first because the Element holds a
                // borrow of `ui` until it is dropped.
                {
                    let mut avatar = ui.avatar(name).small();
                    if let Some(picture) =
                        app.repos.avatars.get(&current.clone().unwrap_or_default())
                    {
                        avatar = avatar.image(picture);
                    }
                    let _ = &avatar;
                }
                match &row {
                    Some(row) => {
                        ui.column().gap(1).children(|ui| {
                            ui.text(row.name.clone()).font_semibold().text_sm();
                            ui.text(format!("{} · {}", row.provider, row.login))
                                .muted()
                                .text_size(11.0)
                                .truncate();
                        });
                    }
                    None => {
                        ui.text(crate::i18n::t("没有账号")).muted().text_sm();
                    }
                }
                ui.spacer();
                ui.icon(IconName::ChevronUpDown)
                    .text_color(theme.muted_foreground);
            });
        let trigger = trigger.1;

        // The switch menu: every account, plus the form that edits them.
        ui.dropdown_menu(&trigger).children(|ui| {
            for account in app.accounts.state.accounts.clone() {
                let is_current = current.as_deref() == Some(account.name.as_str());
                let mut item = ui
                    .menu_item(format!("{} · {}", account.name, account.login))
                    .icon(IconName::User);
                if is_current {
                    item = item.icon(IconName::Check);
                }
                if item.clicked() {
                    app.repos.selected = Some(account.name.clone());
                    if !app.repos.is_fresh(&account.name) {
                        if let Some(waker) = app.waker.clone() {
                            repos_view::begin_refresh(&mut app.repos, app.path.as_deref(), waker);
                        } else {
                            repos_view::refresh(&mut app.repos, app.path.as_deref());
                        }
                    }
                }
            }
            ui.menu_separator();
            if ui.menu_item(crate::i18n::t("管理账号…")).clicked() {
                app.accounts_dialog.open(app.path.as_deref());
            }
            if ui
                .menu_item(crate::i18n::t("打开 accounts.toml…"))
                .clicked()
            {
                if let Some(path) = app.path.clone() {
                    std::process::Command::new("open").arg(path).spawn().ok();
                }
            }
        });
    });
}

/// The main area: the repository's own view -- its files, its history --
/// or the invitation to pick one when nothing is open.
fn render_main(ui: &mut Ui<'_>, app: &mut KovaApp) {
    let theme = ui.theme();
    ui.column()
        .w_fill()
        .h_fill()
        .bg(theme.background)
        .children(|ui| {
            if !app.files.is_open() {
                // Nothing is open: the recent repositories, clickable, so
                // the right side is an answer -- "here is where you were"
                // -- rather than an invitation to go somewhere else first
                // (R8).
                render_recent(ui, app);
                return;
            }
            files_view::render(ui, &mut app.files, &mut app.inspector, &app.settings.editor);
        });
}

/// The recent repositories, newest first, as clickable cards: what the
/// right side shows when nothing is open.
///
/// A recent repository whose local path is gone is a name, not a card --
/// shown greyed rather than hidden, because "it was here yesterday" is
/// information too, and clicking it says what happened instead of doing
/// nothing (R8).
fn render_recent(ui: &mut Ui<'_>, app: &mut KovaApp) {
    let theme = ui.theme();
    let recent = app.repos.recent.clone();
    ui.column().w_fill().h_fill().p(24).gap(12).children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.text(crate::i18n::t("最近打开"))
                .font_semibold()
                .text_size(17.0);
            ui.text(crate::i18n::t(
                "按仓库选择身份与凭据 · 提交前由 guard 拦下用错的账号",
            ))
            .muted()
            .text_sm();
        });
        if recent.is_empty() {
            ui.text(crate::i18n::t("还没有打开过仓库：从左侧列表点一个开始。"))
                .muted()
                .text_sm();
            return;
        }
        for name in &recent {
            // The repository's row in the listing: its description, and
            // its local path if it is still there. A remote repository has
            // no path, but it has the account that browsed it.
            let remote = app.repos.recent_account(name).and_then(|account| {
                app.repos.state.groups.iter().find_map(|group| {
                    (group.account == account)
                        .then(|| {
                            group
                                .repos
                                .iter()
                                .find(|repo| &repo.full_name == name)
                                .map(|repo| (group.provider.clone(), repo.clone()))
                        })
                        .flatten()
                })
            });
            let row = app
                .repos
                .state
                .groups
                .iter()
                .flat_map(|group| &group.repos)
                .find(|repo| &repo.full_name == name)
                .cloned();
            let path = app.repos.recent_path(name);
            let browsable = remote
                .as_ref()
                .is_some_and(|(provider, _)| provider == "github" || provider == "gitlab");
            let ground = if path.is_some() || browsable {
                theme.surface
            } else {
                theme.muted
            };
            let card = ui
                .column()
                .w_fill()
                .gap(4)
                .px(12)
                .py(10)
                .bg(ground)
                .border(1.0, theme.border)
                .rounded(theme.radius)
                .hover(|s| s.bg(theme.secondary))
                .children_with_response(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.icon(IconName::FileGit)
                            .text_color(theme.muted_foreground);
                        ui.text(name.clone()).font_semibold().text_sm();
                        if path.is_none() && !browsable {
                            widgets::tag(
                                ui,
                                crate::i18n::t("本地已不存在"),
                                widgets::TagTone::Warn,
                            );
                        }
                    });
                    if let Some(description) = row.as_ref().map(|row| row.description.clone()) {
                        if !description.is_empty() {
                            ui.text(description).muted().text_size(11.0).truncate();
                        }
                    }
                });
            if card.1.clicked() {
                if let Some(path) = path {
                    app.files.open(&path);
                    app.repos.remember(name);
                } else if let Some(account) = app.repos.recent_account(name) {
                    match app.path.clone() {
                        Some(config) => app.files.open_remote(
                            config,
                            account.clone(),
                            name.clone(),
                            app.waker.clone(),
                        ),
                        None => {
                            app.files
                                .open_remote_without_config(account.clone(), name.clone());
                        }
                    }
                    app.repos.remember_remote(&account, name);
                }
            }
        }
    });
}

/// The main window's options, shared by the first launch and the menu
/// bar's "show window" when the window was closed.
fn main_options() -> Options {
    // The prototype's macOS-light tokens (and their dark counterparts,
    // Task 7), Menlo for the monospaced parts, Han characters in their
    // simplified forms. The system's own title bar, integrated: the
    // system's traffic lights -- the real ones, with the system's glyphs,
    // hover and window corner radius -- over content that draws up beside
    // them. The app's toolbar aligns to them through the title bar insets,
    // which the alignment test pins.
    let mut options = Options::new("kova")
        .size(1120, 740)
        .centered()
        .integrated_title_bar(true)
        .themes(theme::kova(), theme::kova_dark())
        .mono_font(cpui::FontSpec::Name("Menlo".into()));
    options.fonts = theme::fonts();
    options
}

/// Opens the app and runs it in the background: the menu bar item keeps
/// the app alive after its window closes, and its "show window" item asks
/// for the window back.
/// A GUI app's PATH is the bare system one: Homebrew's gh/tea (and the
/// cargo bin) are not on it. Add them once at startup so repository
/// listing, avatars and `kova doctor` see the same tools a shell does.
fn ensure_tool_path() {
    let mut path = std::env::var("PATH").unwrap_or_default();
    let mut additions = vec![
        std::path::PathBuf::from("/usr/local/bin"),
        std::path::PathBuf::from("/opt/homebrew/bin"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        additions.push(std::path::PathBuf::from(home).join(".cargo/bin"));
    }
    for addition in additions {
        let entry = addition.display().to_string();
        if !path.split(':').any(|part| part == entry) {
            path = format!("{entry}:{path}");
        }
    }
    std::env::set_var("PATH", path);
}

pub fn run() -> Result<(), cpui::Error> {
    ensure_tool_path();
    let app = KovaApp::with_accounts_path(accounts_path());
    // The saved language, or the system locale when none is saved: the
    // interface follows the OS language at startup (Chinese locales get
    // Chinese, everything else English).
    crate::i18n::set_language(crate::i18n::effective_language(app.settings.language));
    cpui::run_in_background(main_options(), app)
}

/// The listing cache's path: beside the accounts file, where this app
/// already keeps its own state.
pub fn repos_cache_path(config: Option<&std::path::Path>) -> Option<PathBuf> {
    let dir = config?.parent()?;
    Some(dir.join("repos.cache"))
}

/// The accounts path, honouring `KOVA_CONFIG` exactly as the CLI does.
fn accounts_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KOVA_CONFIG") {
        return Some(PathBuf::from(path));
    }
    let dir =
        kova::paths::config_dir(&kova::paths::from_process, kova::paths::Layout::HOST).ok()?;
    Some(dir.join("accounts.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{Context, Offscreen};

    /// A config with two accounts, in a temp file.
    fn two_accounts() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(
            &path,
            "[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"zulezhe\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/zulezhe/**\"]\n\n[[accounts]]\nname = \"Work\"\nprovider = \"github\"\nlogin = \"acme-work\"\nemail = \"acme@example.net\"\nmatch = [\"github.com/acme-corp/**\"]\n",
        )
        .expect("write config");
        (dir, path)
    }

    /// The app with a listing of two local repositories under Personal.
    fn listed_app(path: PathBuf) -> KovaApp {
        let mut app = KovaApp::with_accounts_path(Some(path));
        app.repos.state.listed = true;
        app.repos.state.groups.push(crate::model::RepoGroup {
            account: "Personal".to_string(),
            provider: "github".to_string(),
            repos: vec![
                crate::model::RepoRow {
                    full_name: "zulezhe/one".to_string(),
                    private: false,
                    clone_url: String::new(),
                    ssh_url: String::new(),
                    html_url: String::new(),
                    updated_at: "2026-12-01T00:00:00Z".to_string(),
                    description: String::new(),
                    fork: false,
                    archived: false,
                    local_path: Some(std::path::PathBuf::from("/tmp/one")),
                },
                crate::model::RepoRow {
                    full_name: "zulezhe/two".to_string(),
                    private: false,
                    clone_url: String::new(),
                    ssh_url: String::new(),
                    html_url: String::new(),
                    updated_at: "2026-12-02T00:00:00Z".to_string(),
                    description: String::new(),
                    fork: false,
                    archived: false,
                    local_path: None,
                },
            ],
        });
        app
    }

    /// The window draws without a display.
    #[test]
    fn the_window_renders_offscreen() {
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::default();
        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "the frame drew something");
        assert!(!output.quit, "the app did not ask to quit");
    }

    /// The menu bar's actions land where the app reads them: a theme
    /// changes the stored appearance, window actions become requests,
    /// and the update check raises its flag.
    #[test]
    fn the_menu_bar_actions_reach_the_app_state() {
        use crate::macos_status::StatusAction;
        let (_dir, path) = two_accounts();
        let mut app = KovaApp::with_accounts_path(Some(path));
        assert_eq!(app.appearance(), Appearance::System);

        assert_eq!(
            app.handle_status_action(StatusAction::ShowWindow),
            Some(AppRequest::OpenMain)
        );
        assert_eq!(
            app.handle_status_action(StatusAction::Settings),
            Some(AppRequest::OpenSettings)
        );
        assert_eq!(
            app.handle_status_action(StatusAction::Quit),
            Some(AppRequest::Quit)
        );

        assert!(!app.update_check_requested);
        assert_eq!(app.handle_status_action(StatusAction::CheckUpdate), None);
        assert!(app.update_check_requested);
        assert!(!app.changelog_requested);
    }

    /// Update results and progress are not drawn inside the app window:
    /// the alert is a standalone system dialog, so nothing update-related
    /// is painted over the CPUI UI.
    #[test]
    fn update_alerts_are_not_drawn_inside_the_app_window() {
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp {
            update_checking: true,
            ..KovaApp::default()
        };
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            !text.contains("检查中…"),
            "there is no in-app update popup: {text}"
        );
        assert!(
            !text.contains("前往下载"),
            "there is no in-app update button: {text}"
        );
    }

    /// The settings About page's check button records its click through
    /// the dialog flag the app drains.
    #[test]
    fn the_about_page_check_button_raises_the_request() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        app.open_settings_dialog();
        app.settings_dialog.category = crate::settings_dialog::Category::About;
        ctx.frame(&mut target, &mut app);
        let bounds = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("检查更新"))
            .and_then(|(_, node)| node.bounds())
            .expect("the check button is on the About page");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(
            app.update_check_requested,
            "the check button must raise the update request"
        );
    }

    /// A finished update check is turned into a standalone alert
    /// description (with the changelog for newer versions) and the
    /// settings page's status line; no in-app modal button is drawn.
    #[test]
    fn a_finished_update_check_builds_a_standalone_alert() {
        use crate::update_check::CheckResult;
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::default();
        app.open_settings_dialog();
        app.update_checking = true;
        let alert = app.apply_update_result(CheckResult::Newer("v0.5.0-beta.4".to_string()));
        assert!(!app.update_checking);
        assert_eq!(alert.title, "发现新版本 v0.5.0-beta.4");
        assert!(alert.message.contains("新增更新日志"));
        assert_eq!(
            alert.primary_url.as_deref(),
            Some("https://github.com/legjs/kova/releases/tag/v0.5.0-beta.4")
        );
        assert!(app
            .settings_dialog
            .status
            .as_deref()
            .is_some_and(|status| status.contains("发现新版本 v0.5.0-beta.4")));
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            !text.contains("前往下载"),
            "the update alert must not be painted in the app: {text}"
        );
        // Up-to-date and failure outcomes produce single-button alerts.
        let up = app.apply_update_result(CheckResult::UpToDate);
        assert_eq!(up.title, "检查更新");
        assert!(up.primary_url.is_none());
        let failed = app.apply_update_result(CheckResult::Failed("未配置更新源".to_string()));
        assert_eq!(failed.message, "未配置更新源");
    }

    /// The About page's "view changelog" button raises the request that
    /// the app turns into a standalone native dialog.
    #[test]
    fn the_about_page_changelog_button_raises_the_request() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        app.open_settings_dialog();
        app.settings_dialog.category = crate::settings_dialog::Category::About;
        ctx.frame(&mut target, &mut app);
        let bounds = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("查看更新日志"))
            .and_then(|(_, node)| node.bounds())
            .expect("the changelog button is on the About page");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(
            app.changelog_requested,
            "the changelog button must raise the request"
        );
    }

    /// A gui.toml beside the accounts file is read at startup: its
    /// appearance and editor values reach the app.
    #[test]
    fn settings_are_loaded_from_the_file_beside_the_accounts() {
        let (dir, path) = two_accounts();
        let settings = crate::settings::Settings {
            appearance: Some(Appearance::Dark),
            language: Some(crate::i18n::Lang::En),
            cli_language: None,
            editor: crate::settings::EditorSettings {
                font_size: 14.0,
                line_numbers: false,
                ..Default::default()
            },
        };
        settings
            .save(&dir.path().join("gui.toml"))
            .expect("save settings");
        let app = KovaApp::with_accounts_path(Some(path));
        assert_eq!(app.appearance(), Appearance::Dark);
        assert_eq!(app.settings().editor.font_size, 14.0);
        assert!(!app.settings().editor.line_numbers);
    }

    /// Applying changed settings updates the appearance and the editor
    /// settings the preview reads.
    #[test]
    fn applying_settings_updates_appearance_and_editor() {
        let mut app = KovaApp::default();
        assert_eq!(app.appearance(), Appearance::System);
        let mut new = app.settings().clone();
        new.appearance = Some(Appearance::Light);
        new.editor.font_size = 16.0;
        new.editor.font_weight = 500;
        app.apply_settings(new, None);
        assert_eq!(app.appearance(), Appearance::Light);
        assert_eq!(app.settings().editor.font_size, 16.0);
        assert_eq!(app.settings().editor.font_weight, 500);
    }

    /// The toolbar's theme icon cycles 跟随系统 → 浅色 → 深色 → 跟随系统,
    /// applies the appearance to the UI and writes it to gui.toml.
    #[test]
    fn the_toolbar_theme_icon_cycles_and_persists() {
        let (dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path.clone()));
        assert_eq!(app.appearance(), Appearance::System);
        for expected in [Appearance::Light, Appearance::Dark, Appearance::System] {
            ctx.frame(&mut target, &mut app);
            let bounds = ctx
                .accessibility()
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some("切换主题"))
                .and_then(|(_, node)| node.bounds())
                .expect("the theme button is on the toolbar");
            let at = (
                (bounds.x0 + bounds.x1) as f32 / 2.0,
                (bounds.y0 + bounds.y1) as f32 / 2.0,
            );
            ctx.input.pointer = Some(at);
            (ctx.input.pressed, ctx.input.down) = (true, true);
            ctx.frame(&mut target, &mut app);
            (ctx.input.released, ctx.input.down) = (true, false);
            ctx.frame(&mut target, &mut app);
            assert_eq!(app.appearance(), expected, "the icon cycles the appearance");
            assert_eq!(
                crate::settings::Settings::load(&dir.path().join("gui.toml")).appearance,
                Some(expected),
                "the chosen appearance is saved beside accounts.toml"
            );
        }
    }

    /// Saving a new account in the dialog reloads the app's own account
    /// list, so the sidebar switcher shows it immediately.
    /// A save in the accounts dialog applies the generated wiring: the
    /// identity files for the new account land under the accounts
    /// directory's `git/` folder without anyone opening a terminal.
    /// The include line is written once, whatever the file looked like
    /// before, and never twice -- and the one write is in the journal, so
    /// `uninstall` can take it back out.
    #[test]
    fn the_gitconfig_include_is_added_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gitconfig = dir.path().join(".gitconfig");
        let includes = dir.path().join("git/includes.gitconfig");
        std::fs::write(&gitconfig, "[user]\n\tname = me").expect("write");

        assert!(
            ensure_gitconfig_include(dir.path(), &includes, &gitconfig).expect("first write"),
            "the first save adds the include"
        );
        let text = std::fs::read_to_string(&gitconfig).expect("read");
        assert!(
            text.starts_with("[user]\n\tname = me\n"),
            "the user's own lines stay, and a newline is added first: {text:?}"
        );
        assert!(
            text.contains("[include]") && text.contains("includes.gitconfig"),
            "the include is there: {text}"
        );
        // The row `uninstall` undoes this with: without it, uninstalling after
        // using the app leaves the include line in the user's gitconfig (R8).
        let journal = kova::installed::Journal::load(dir.path());
        assert!(!journal.damaged(), "the journal must be readable");
        assert_eq!(
            journal.entries().len(),
            1,
            "the app's write must be journaled: {:?}",
            journal.entries()
        );
        assert_eq!(
            journal.entries()[0].kind,
            kova::installed::Kind::GitconfigInclude
        );
        assert_eq!(journal.entries()[0].path, gitconfig);
        let backup = journal.entries()[0]
            .backup
            .clone()
            .expect("the gitconfig existed, so it was copied");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&backup)).expect("read"),
            "[user]\n\tname = me",
            "the copy is the file as it was before the app edited it"
        );

        assert!(
            !ensure_gitconfig_include(dir.path(), &includes, &gitconfig).expect("second write"),
            "a second save writes nothing"
        );
        assert_eq!(
            std::fs::read_to_string(&gitconfig).expect("read"),
            text,
            "and the file is unchanged"
        );
        assert_eq!(
            kova::installed::Journal::load(dir.path()).entries().len(),
            1,
            "a no-op has nothing to undo, so it adds no row"
        );

        // Somebody else's include is not ours: a file that includes a
        // different directory still gets kova's line.
        let other = dir.path().join("other.gitconfig");
        std::fs::write(&other, "[include]\n\tpath = /somewhere/else.gitconfig\n").expect("write");
        assert!(
            ensure_gitconfig_include(dir.path(), &includes, &other).expect("write"),
            "another include does not count as kova's"
        );
        let text = std::fs::read_to_string(&other).expect("read");
        assert!(
            text.contains("/somewhere/else.gitconfig") && text.contains("includes.gitconfig"),
            "both includes are present: {text}"
        );
        assert_eq!(
            kova::installed::Journal::load(dir.path()).entries().len(),
            2,
            "a second file is a second row"
        );
    }

    #[test]
    fn saving_an_account_applies_the_generated_wiring() {
        let (dir, path) = two_accounts();
        let mut app = KovaApp::with_accounts_path(Some(path.clone()));
        app.accounts_dialog.open(Some(&path));

        // Add an account through the dialog's own save path.
        app.accounts_dialog.begin_new();
        app.accounts_dialog.draft.name = "Third".to_string();
        app.accounts_dialog.draft.login = "third-user".to_string();
        app.accounts_dialog.draft.email = "third@example.com".to_string();
        app.accounts_dialog.draft.matches = "github.com/third/**".to_string();
        app.accounts_dialog
            .save(Some(&path))
            .expect("the dialog saves");

        // The app takes the sync request and applies it synchronously in
        // tests (no waker): the generated identity file exists afterwards.
        app.apply_wiring_sync_for_tests(&path);
        let generated = dir.path().join("git/Third.gitconfig");
        assert!(
            generated.exists(),
            "the new account's identity file should be generated"
        );
        let text = std::fs::read_to_string(&generated).expect("read");
        assert!(
            text.contains("third@example.com"),
            "the identity file carries the account's email: {text}"
        );
    }

    #[test]
    fn reloading_accounts_after_the_dialog_shows_the_new_account() {
        let (_dir, path) = two_accounts();
        let mut app = KovaApp::with_accounts_path(Some(path.clone()));
        app.accounts_dialog.open(Some(&path));
        app.accounts_dialog.begin_new();
        app.accounts_dialog.draft.name = "LocalGitLab".to_string();
        app.accounts_dialog.draft.provider = "gitlab".to_string();
        app.accounts_dialog.draft.url = "http://192.168.13.168".to_string();
        app.accounts_dialog.draft.login = "acme-gl".to_string();
        app.accounts_dialog.draft.email = "acme@example.net".to_string();
        app.accounts_dialog.draft.matches = "192.168.13.168/**".to_string();
        app.accounts_dialog
            .save(Some(&path))
            .expect("save the gitlab account");
        assert!(app.accounts_dialog.take_accounts_changed());
        app.reload_accounts_after_dialog();
        assert!(
            app.accounts
                .state
                .accounts
                .iter()
                .any(|row| row.name == "LocalGitLab"),
            "the sidebar's account list must show the new account"
        );
    }

    /// Clicking clone/asking to clone opens the confirmation alert (the
    /// dialog needs an explicit open, otherwise clicks looked dead).
    #[test]
    fn the_clone_confirm_dialog_is_shown_when_requested() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        app.repos.confirm_clone = Some((
            "acme/one".to_string(),
            "https://github.com/acme/one.git".to_string(),
        ));
        // A dialog opened this pass is drawn from the next one.
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["克隆 acme/one？", "选择位置并克隆", "取消"] {
            assert!(
                text.contains(expected),
                "the clone confirmation must be on screen ({expected}): {text}"
            );
        }
    }

    /// A refresh shows a visible loading line in the repositories sidebar
    /// (the layout that is actually on screen), not a frozen list.
    #[test]
    fn the_sidebar_shows_the_refreshing_state() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        app.repos.refreshing = true;
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("正在刷新仓库列表…"),
            "the sidebar must show the loading state: {text}"
        );
    }

    /// The toolbar's gear opens the settings dialog, and its rail offers
    /// the four categories with the editor's controls.
    #[test]
    fn the_toolbar_gear_opens_the_settings_dialog() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        ctx.frame(&mut target, &mut app);
        let gear_bounds = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("设置"))
            .and_then(|(_, node)| node.bounds())
            .expect("the gear is on the toolbar");
        let at = (
            (gear_bounds.x0 + gear_bounds.x1) as f32 / 2.0,
            (gear_bounds.y0 + gear_bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(app.settings_dialog.open, "the gear must open the dialog");

        let text: String = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in [
            "通用",
            "外观",
            "编辑器",
            "关于",
            "字体",
            "字号",
            "行高",
            "字重",
            "制表符长度",
            "行号",
            "小地图",
        ] {
            assert!(
                text.contains(expected),
                "the editor settings page must show {expected}: {text}"
            );
        }
    }

    /// The toolbar offers the fold, the doctor and the refresh, as icons.
    #[test]
    fn the_toolbar_offers_fold_doctor_and_refresh() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        ctx.frame(&mut target, &mut app);

        for label in ["切换侧栏", "诊断", "刷新仓库列表"] {
            assert!(
                ctx.accessibility()
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(label)),
                "the toolbar must offer {label}"
            );
        }
    }

    /// Clicks the widget named `label`, wherever it is on screen.
    ///
    /// The press and the release are separate frames, the way a real click
    /// reaches an immediate-mode frame: `clicked()` is true on the release.
    fn click_labelled(ctx: &mut Context, target: &mut Offscreen, app: &mut KovaApp, label: &str) {
        let bounds = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| panic!("{label} must be on screen"));
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(target, app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(target, app);
    }

    /// The doctor popover carries the wiring preview, and its undo button
    /// writes nothing on the first click.
    ///
    /// The popover is the doctor surface the app actually shows, so the
    /// two-step undo must be reachable there: the same card the panel
    /// renders, from the same `DoctorView` the app holds -- one state object,
    /// one write path.
    #[test]
    fn the_doctor_popover_offers_the_two_step_undo() {
        // A home with kova's `[include]` block in its gitconfig, and the
        // config file under it: the shape the doctor panel's fixtures use.
        let root = tempfile::tempdir().expect("tempdir");
        let home = root.path().to_path_buf();
        let config_dir = home.join(".config").join("kova");
        std::fs::create_dir_all(&config_dir).expect("config dir");
        let config_file = config_dir.join("accounts.toml");
        std::fs::write(
            &config_file,
            "[defaults]\naccount = \"me\"\ngitName = \"Me\"\n\n[[accounts]]\nname = \"me\"\n\
             provider = \"github\"\nlogin = \"me\"\nemail = \"me@example.com\"\n",
        )
        .expect("write the config");
        let snippet =
            kova::init::Snippet::gitconfig_include(&config_dir.join("includes.gitconfig"), &home);
        let gitconfig = home.join(".gitconfig");
        std::fs::write(
            &gitconfig,
            format!("[user]\n\tname = Me\n{}", snippet.contents),
        )
        .expect("write the gitconfig");

        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(config_file.clone()));
        ctx.frame(&mut target, &mut app);

        // Open the popover: the click runs the doctor the way the app does,
        // resolving the places from the environment as the CLI's uninstall
        // does. The preview is then re-planned against the fixture's home, so
        // what follows is the fixture's wiring, not this machine's.
        click_labelled(&mut ctx, &mut target, &mut app, "诊断");
        app.doctor.run(
            Some(&config_file),
            &kova::uninstall::Places {
                home: Some(home.clone()),
                xdg_git_config: None,
            },
        );
        for _ in 0..30 {
            ctx.frame(&mut target, &mut app);
        }

        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("接线预览"),
            "the popover must carry the wiring preview: {text}"
        );
        assert!(
            text.contains("撤销…") && text.contains("gitconfig"),
            "the preview must list the fixture's gitconfig block: {text}"
        );

        // The first click only arms the confirm: nothing is written until the
        // second one.
        click_labelled(&mut ctx, &mut target, &mut app, "撤销…");
        assert!(
            app.doctor.confirm_undo,
            "the first click must arm the confirm"
        );
        assert!(
            std::fs::read_to_string(&gitconfig)
                .unwrap()
                .contains("kova"),
            "the first click must not have written anything"
        );
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("确认撤销"),
            "the armed confirm must be on screen: {text}"
        );

        // The second click writes, and then re-runs the check: the outcome
        // report stays on the card while the findings below it describe the
        // machine as it now is (R8) -- never the wiring just removed.
        click_labelled(&mut ctx, &mut target, &mut app, "确认撤销");
        for _ in 0..30 {
            ctx.frame(&mut target, &mut app);
        }
        assert!(
            !std::fs::read_to_string(&gitconfig)
                .unwrap()
                .contains("kova"),
            "the second click must have undone the wiring"
        );
        assert!(
            app.doctor
                .applied
                .iter()
                .any(|item| item.outcome == kova::uninstall::Outcome::Removed),
            "the outcome report must stay on the card: {:?}",
            app.doctor.applied
        );
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("已撤销"),
            "the card must report what happened: {text}"
        );
    }

    /// The fold hides the sidebar: the repository list is gone from the
    /// screen, and the account at the foot with it.
    #[test]
    fn the_fold_hides_the_sidebar() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = listed_app(path);
        ctx.frame(&mut target, &mut app);

        // The list is on screen.
        let has = |ctx: &Context, text: &str| {
            ctx.accessibility()
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some(text) || node.value() == Some(text))
        };
        assert!(has(&ctx, "zulezhe/one"), "the repository is listed");

        // Click the fold.
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("切换侧栏"))
            .map(|(_, node)| node.clone())
            .expect("the fold is on screen");
        let bounds = node.bounds().expect("the fold has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(app.nav_collapsed, "the fold must collapse the sidebar");

        // Let the animation finish, then the list is gone.
        for _ in 0..300 {
            ctx.frame(&mut target, &mut app);
        }
        assert!(
            !has(&ctx, "zulezhe/one"),
            "the folded sidebar must not list repositories"
        );
    }

    /// The sidebar lists the repositories, and clicking a local one opens
    /// it in the main area; clicking an un-cloned one asks about cloning.
    #[test]
    fn clicking_a_repository_opens_or_asks() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = listed_app(path);
        // Gitea keeps the clone flow, so this offscreen test asks about
        // cloning rather than spawning a real remote-browsing worker.
        app.repos.state.groups[0].provider = "gitea".to_string();
        ctx.frame(&mut target, &mut app);

        let click_row =
            |ctx: &mut Context, target: &mut Offscreen, app: &mut KovaApp, text: &str| {
                let node = ctx
                    .accessibility()
                    .nodes
                    .iter()
                    .find(|(_, node)| {
                        node.label().is_some_and(|label| label.contains(text))
                            || node.value().is_some_and(|value| value.contains(text))
                    })
                    .map(|(_, node)| node.clone())
                    .unwrap_or_else(|| panic!("{text} is on screen"));
                let bounds = node.bounds().expect("the row has bounds");
                let at = (
                    (bounds.x0 + bounds.x1) as f32 / 2.0,
                    (bounds.y0 + bounds.y1) as f32 / 2.0,
                );
                ctx.input.pointer = Some(at);
                (ctx.input.pressed, ctx.input.down) = (true, true);
                ctx.frame(target, app);
                (ctx.input.released, ctx.input.down) = (true, false);
                ctx.frame(target, app);
            };

        click_row(&mut ctx, &mut target, &mut app, "zulezhe/one");
        assert_eq!(
            app.files.repo().map(|path| path.to_path_buf()),
            Some(std::path::PathBuf::from("/tmp/one")),
            "a local repository must open in the main area"
        );

        click_row(&mut ctx, &mut target, &mut app, "zulezhe/two");
        assert_eq!(
            app.repos
                .confirm_clone
                .as_ref()
                .map(|(name, _)| name.as_str()),
            Some("zulezhe/two"),
            "an un-cloned repository must ask about cloning"
        );
    }

    /// The account at the foot shows the current one and offers the switch.
    #[test]
    fn the_account_at_the_foot_switches() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = listed_app(path);
        ctx.frame(&mut target, &mut app);

        // The current account is named at the foot: its name, and its
        // provider and login under it.
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("Personal") && text.contains("zulezhe"),
            "the foot must name the current account: {text}"
        );

        // The switch menu: clicking the account opens it, and the other
        // account is offered in it.
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.value() == Some("github · zulezhe"))
            .map(|(_, node)| node.clone())
            .expect("the account row is on screen");
        let bounds = node.bounds().expect("the account row has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);

        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("Work"),
            "the open menu must offer the other account: {text}"
        );
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use cpui::{Context, Offscreen};

    /// Renders the app to /tmp/kova-snap-*.bmp, for design review.
    /// Ignored: run with `cargo test -p kova-gui -- --ignored snapshots`.
    #[test]
    #[ignore = "writes BMPs to /tmp for eyeballing"]
    fn snapshots() {
        let config = std::path::PathBuf::from(
            std::env::var("HOME").expect("HOME").to_string() + "/.config/kova/accounts.toml",
        );
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 2.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(config));

        // The sidebar with the real listing, if the cache holds one.
        ctx.frame(&mut target, &mut app);
        write_bmp("/tmp/kova-snap-main.bmp", &target);

        // A repository open on the right, and a code file previewed.
        if let Some(group) = app.repos.state.groups.first() {
            if let Some(repo) = group.repos.iter().find_map(|repo| repo.local_path.clone()) {
                app.files.open(&repo);
                ctx.frame(&mut target, &mut app);
                write_bmp("/tmp/kova-snap-repo.bmp", &target);
                // A python file in the repository, if there is one.
                let py = std::fs::read_dir(&repo).ok().and_then(|entries| {
                    entries
                        .flatten()
                        .find(|e| {
                            e.path()
                                .extension()
                                .is_some_and(|e| e.to_string_lossy() == "py")
                        })
                        .and_then(|e| {
                            e.path()
                                .strip_prefix(&repo)
                                .ok()
                                .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                        })
                });
                if let Some(py) = py {
                    app.files.open_file_for_test(&py);
                    ctx.frame(&mut target, &mut app);
                    let snapshot = target.snapshot();
                    let sat = snapshot
                        .pixels
                        .iter()
                        .filter(|p| {
                            let (r, g, b) = (
                                ((**p >> 16) & 0xff) as i32,
                                ((**p >> 8) & 0xff) as i32,
                                (**p & 0xff) as i32,
                            );
                            (r - g).abs() > 40 || (g - b).abs() > 40 || (r - b).abs() > 40
                        })
                        .count();
                    println!("app-wide preview saturated pixels: {sat}");
                    assert!(sat > 0, "the whole app must show a highlighted preview");
                    write_bmp("/tmp/kova-snap-code.bmp", &target);
                }
            }
        }
    }

    /// A 24-bit BMP, rows bottom-up, pixels as 0xAARRGGBB.
    fn write_bmp(file: &str, target: &cpui::Offscreen) {
        let snapshot = target.snapshot();
        let (width, height) = (snapshot.width, snapshot.height);
        let row_bytes = width * 3;
        let padding = (4 - row_bytes % 4) % 4;
        let image_size = (row_bytes + padding) * height;
        let mut out = Vec::with_capacity(54 + image_size as usize);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(54 + image_size).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&image_size.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        for y in (0..height).rev() {
            for x in 0..width {
                let p = snapshot.pixels[(y * width + x) as usize];
                out.extend_from_slice(&[p as u8, (p >> 8) as u8, (p >> 16) as u8]);
            }
            out.extend(std::iter::repeat_n(0, padding as usize));
        }
        std::fs::write(file, out).expect("write the bitmap");
    }
}

#[cfg(test)]
mod recent_tests {
    use super::*;
    use cpui::{Context, Offscreen};

    /// The recent list: remembered repositories show as clickable cards,
    /// and clicking one opens it.
    /// A recently opened remote repository is a clickable card too, not a
    /// "no longer local" grey-out: it was never local, and it can be
    /// browsed again (R8).
    #[test]
    fn a_recent_remote_repository_opens_remotely() {
        let mut app = KovaApp::default();
        app.repos.state.listed = true;
        app.repos.state.groups.push(crate::model::RepoGroup {
            account: "Acct".to_string(),
            provider: "github".to_string(),
            repos: vec![crate::model::RepoRow {
                full_name: "acme/app".to_string(),
                private: false,
                clone_url: String::new(),
                ssh_url: String::new(),
                html_url: String::new(),
                updated_at: "2026-12-01T00:00:00Z".to_string(),
                description: "the app".to_string(),
                fork: false,
                archived: false,
                local_path: None,
            }],
        });
        // The sidebar must not offer the same row: this test clicks the
        // recent card, not the repository list.
        app.nav_collapsed = true;
        app.repos.remember_remote("Acct", "acme/app");

        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or_else(|| node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("acme/app"),
            "the recent card is shown: {text}"
        );
        assert!(
            !text.contains(crate::i18n::t("本地已不存在")),
            "a remote repository was never local: {text}"
        );

        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label().is_some_and(|label| label.contains("acme/app"))
                    || node.value().is_some_and(|value| value.contains("acme/app"))
            })
            .map(|(_, node)| node.clone())
            .expect("the recent card is on screen");
        let bounds = node.bounds().expect("the card has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert!(
            app.files.is_remote() && app.files.is_repo("Acct", "acme/app"),
            "clicking a recent remote card browses it again"
        );
    }

    #[test]
    fn the_recent_list_shows_and_opens() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(
            &path,
            "[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"zulezhe\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/zulezhe/**\"]\n",
        )
        .expect("write config");

        // A local repository to open and to remember.
        let repo_dir = dir.path().join("one");
        std::fs::create_dir(&repo_dir).expect("mkdir");
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()
            .expect("git init");

        let mut app = KovaApp::with_accounts_path(Some(path));
        app.repos.state.listed = true;
        app.repos.state.groups.push(crate::model::RepoGroup {
            account: "Personal".to_string(),
            provider: "github".to_string(),
            repos: vec![crate::model::RepoRow {
                full_name: "zulezhe/one".to_string(),
                private: false,
                clone_url: String::new(),
                ssh_url: String::new(),
                html_url: String::new(),
                updated_at: "2026-12-01T00:00:00Z".to_string(),
                description: "the one".to_string(),
                fork: false,
                archived: false,
                local_path: Some(repo_dir.clone()),
            }],
        });
        app.repos.remember("zulezhe/one");

        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut app);

        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("最近打开") && text.contains("zulezhe/one"),
            "the recent list must be shown: {text}"
        );
        assert!(
            text.contains("the one"),
            "the recent card must show the description: {text}"
        );

        // Clicking the card opens the repository.
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.contains("zulezhe/one"))
                    || node
                        .value()
                        .is_some_and(|value| value.contains("zulezhe/one"))
            })
            .map(|(_, node)| node.clone())
            .expect("the recent card is on screen");
        let bounds = node.bounds().expect("the card has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert_eq!(
            app.files.repo().map(|path| path.to_path_buf()),
            Some(repo_dir),
            "clicking a recent card must open the repository"
        );
    }
}

#[cfg(test)]
mod hover_and_marks {
    use super::*;

    /// The row's hover paints a colour a human can see: the probe that
    /// found the bug, as a test -- the framework's default hover was 6%
    /// off white, invisible beside white cards, and its cross-fade lit
    /// the neighbours.
    #[test]
    fn the_row_hover_is_visible() {
        let theme = theme::kova();
        // The hover colour must differ from both grounds it can sit on.
        let ground_row = theme.muted;
        let hover = theme::hover_row(false);
        let (r1, g1, b1) = (hover.r, hover.g, hover.b);
        let (r2, g2, b2) = (ground_row.r, ground_row.g, ground_row.b);
        let distance = ((r1 - r2) + (g1 - g2) + (b1 - b2)).abs();
        assert!(
            distance > 0.05,
            "the hover must be visible against the row's ground: {distance}"
        );
    }

    /// A restored listing is re-marked against the disk: a repository
    /// that is cloned shows its check without anyone pressing anything.
    #[test]
    fn a_restored_listing_is_remarked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("accounts.toml");
        std::fs::write(
            &config,
            "[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"zulezhe\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/zulezhe/**\"]\npaths = [\"~/.cargo\"]\n",
        )
        .expect("write config");
        // A cache whose rows carry no local paths (as the network's own
        // answer would).
        let cache = dir.path().join("repos.cache");
        std::fs::write(
            &cache,
            "kova repos cache 1\nPersonal\tgithub\tzulezhe/probe\t1\thttps://github.com/zulezhe/probe.git\t\t\t2026-12-01T00:00:00Z\t\t0\t0\t\n",
        )
        .expect("write cache");

        // A repository on disk, claimed by the account's paths: the scan
        // finds it, and the mark arrives with the restore.
        let repo = dir.path().join("probe");
        std::fs::create_dir(&repo).expect("mkdir");
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .expect("git init");
        std::process::Command::new("git")
            .args([
                "remote",
                "add",
                "origin",
                "https://github.com/zulezhe/probe.git",
            ])
            .current_dir(&repo)
            .status()
            .expect("git remote");

        // The paths must point at the temp dir: rewrite the config with
        // the real root.
        let root = dir.path().display().to_string();
        std::fs::write(
            &config,
            format!(
                "[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"zulezhe\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/zulezhe/**\"]\npaths = [\"{root}\"]\n"
            ),
        )
        .expect("rewrite config");

        let view = crate::repos_view::ReposView::restored(Some(&cache), Some(&config));
        let marked = view
            .state
            .groups
            .iter()
            .flat_map(|group| &group.repos)
            .find(|repo| repo.full_name == "zulezhe/probe")
            .expect("the row is in the cache");
        assert_eq!(
            marked.local_path.as_deref(),
            Some(repo.as_path()),
            "the restored listing must carry the local mark"
        );
    }
}

#[cfg(test)]
mod toolbar_alignment {
    use super::*;
    use cpui::{Context, Offscreen};

    /// The toolbar's icons sit on the system lights' own horizontal line:
    /// the fold button's centre must be the title bar strip's centre
    /// (insets.height/2, 14px offscreen where the insets are 0 and the
    /// strip falls back to 28). The system's lights are vertically
    /// centred in that strip by AppKit, so the button is on their line.
    /// This is the visual regression the earlier rounds shipped without:
    /// 32px buttons overflowed the 28px strip and sat 2px low.
    #[test]
    fn the_toolbar_icons_are_on_the_lights_line() {
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::default();
        ctx.frame(&mut target, &mut app);

        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("切换侧栏"))
            .map(|(_, node)| node.clone())
            .expect("the fold is on screen");
        let bounds = node.bounds().expect("the fold has bounds");
        let centre = (bounds.y0 + bounds.y1) / 2.0;
        let lights_centre = 28.0 / 2.0;
        assert!(
            (centre - lights_centre).abs() <= 1.0,
            "the fold's centre ({centre}) must be the lights' centre ({lights_centre})"
        );

        // And the whole bar is the 45px the design gives it: the border
        // under it sits at y=45.
        let snapshot = target.snapshot();
        let border = argb(theme::kova().border);
        let at_border = (0..1120).any(|x| {
            let pixel = snapshot.pixels[(45 * 1120 + x) as usize];
            pixel == border
        });
        assert!(
            at_border,
            "the bar's border must sit at its full 45px height"
        );
    }

    /// The colour as the snapshot's pixels hold it.
    fn argb(color: cpui::Color) -> u32 {
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        (channel(color.a) << 24)
            | (channel(color.r) << 16)
            | (channel(color.g) << 8)
            | channel(color.b)
    }
}

#[cfg(test)]
mod sidebar_order {
    use super::*;
    use cpui::{Context, Offscreen};

    /// The sidebar's list is ordered and filtered: own first by recency,
    /// the organisation's after, and the visibility filter applies.
    #[test]
    fn the_sidebar_lists_ordered_and_filtered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(
            &path,
            "[defaults]\naccount = \"Personal\"\n\n[[accounts]]\nname = \"Personal\"\nprovider = \"github\"\nlogin = \"zulezhe\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/zulezhe/**\"]\n",
        )
        .expect("write config");

        let mut app = KovaApp::with_accounts_path(Some(path));
        app.repos.state.listed = true;
        app.repos.state.groups.push(crate::model::RepoGroup {
            account: "Personal".to_string(),
            provider: "github".to_string(),
            repos: vec![
                row("chuangzhiwei/old", "2020-01-01T00:00:00Z", false),
                row("zulezhe/old", "2021-01-01T00:00:00Z", true),
                row("zulezhe/new", "2026-12-01T00:00:00Z", false),
                row("chuangzhiwei/new", "2026-12-02T00:00:00Z", false),
            ],
        });

        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        ctx.frame(&mut target, &mut app);

        let top = |ctx: &Context, name: &str| {
            ctx.accessibility()
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label().is_some_and(|label| label.contains(name))
                        || node.value().is_some_and(|value| value.contains(name))
                })
                .and_then(|(_, node)| node.bounds())
                .expect("{name} is on screen")
                .y0
        };
        // Own first (newest left/top), then the organisation's.
        assert!(
            top(&ctx, "zulezhe/new") < top(&ctx, "zulezhe/old"),
            "the newer own repository sits first"
        );
        assert!(
            top(&ctx, "zulezhe/old") < top(&ctx, "chuangzhiwei/new"),
            "the own repositories sit above the organisation's"
        );

        // The filter: private only hides the public ones.
        app.repos.filter = repos_view::RepoFilter::Private;
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("zulezhe/old"),
            "the private one stays: {text}"
        );
        assert!(
            !text.contains("chuangzhiwei/new"),
            "the public one goes: {text}"
        );

        // The search narrows it further.
        app.repos.filter = repos_view::RepoFilter::All;
        app.repos.search = "zulezhe/new".to_string();
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(text.contains("zulezhe/new"), "the match stays: {text}");
        assert!(!text.contains("zulezhe/old"), "the others go: {text}");
    }

    /// A repository row for the ordering test.
    fn row(full_name: &str, updated: &str, private: bool) -> crate::model::RepoRow {
        crate::model::RepoRow {
            full_name: full_name.to_string(),
            private,
            clone_url: String::new(),
            ssh_url: String::new(),
            html_url: String::new(),
            updated_at: updated.to_string(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: None,
        }
    }
}

#[cfg(test)]
mod toolbar_sidebar_tests {
    use super::*;
    use cpui::{Context, Offscreen};

    fn two_accounts() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(
            &path,
            "[defaults]\naccount = \"Acme\"\n\n[[accounts]]\nname = \"Acme\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/acme/**\"]\n",
        )
        .expect("write");
        (dir, path)
    }

    /// The repository browser has no header row of 返回/文件/历史: the tree
    /// and the preview are the whole view (the user asked for the history
    /// feature gone).
    #[test]
    fn the_browser_offers_the_three_panel_tabs() {
        let (_dir, path) = two_accounts();
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.txt"), "x\n").expect("write");
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        app.files.open(dir.path());
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        for present in ["文件", "搜索", "历史"] {
            assert!(
                text.contains(present),
                "the browser must offer the {present} panel: {text}"
            );
        }
        assert!(
            !text.contains("返回"),
            "the old back button stays gone: {text}"
        );
    }

    /// The sidebar content starts with breathing room: the search field
    /// sits at least 8px below the title bar's bottom edge (the user
    /// marked it as hugging the top).
    #[test]
    fn the_sidebar_content_keeps_top_spacing() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        ctx.frame(&mut target, &mut app);
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == cpui::accesskit::Role::TextInput
                    && node.bounds().is_some_and(|b| b.x0 < 300.0)
            })
            .map(|(_, node)| node.clone())
            .expect("the sidebar search is on screen");
        let b = node.bounds().expect("bounds");
        assert!(
            b.y0 >= 46.0 + 8.0,
            "the search field must sit below the title bar with padding, got y0={}",
            b.y0
        );
    }

    /// The toolbar icons are the readable default size (32px, not the
    /// 24px small ones the user marked as too small), and the app's name
    /// is not on the bar any more.
    #[test]
    fn the_toolbar_icons_are_big_and_unnamed() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        ctx.frame(&mut target, &mut app);

        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("切换侧栏"))
            .map(|(_, node)| node.clone())
            .expect("the fold is on screen");
        let h = node
            .bounds()
            .map(|b| b.y1 - b.y0)
            .expect("the fold has bounds");
        assert!(
            h >= 30.0,
            "the toolbar icons must be the readable size, got {h}px"
        );

        assert!(
            !ctx.accessibility()
                .nodes
                .iter()
                .any(|(_, node)| node.value() == Some("kova") || node.label() == Some("kova")),
            "the app name must not be shown on the bar"
        );
    }

    /// The visibility filter is spelled out: all three choices visible,
    /// no mystery icon; clicking one applies it.
    #[test]
    fn the_sidebar_filter_shows_all_choices() {
        let (_dir, path) = two_accounts();
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = KovaApp::with_accounts_path(Some(path));
        ctx.frame(&mut target, &mut app);

        let text = |ctx: &Context| {
            ctx.accessibility()
                .nodes
                .iter()
                .filter_map(|(_, node)| node.value().or(node.label()))
                .collect::<Vec<_>>()
                .join(" | ")
        };
        let t = text(&ctx);
        for choice in ["全部", "仅私有", "仅公开"] {
            assert!(t.contains(choice), "the filter must show {choice}: {t}");
        }
        assert!(
            !ctx.accessibility()
                .nodes
                .iter()
                .any(|(_, node)| node.tooltip() == Some("筛选可见性")),
            "no filter icon menu any more"
        );

        // Click 仅私有: the filter takes it.
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("仅私有") || node.value() == Some("仅私有"))
            .map(|(_, node)| node.clone())
            .expect("the 仅私有 option is on screen");
        let b = node.bounds().expect("bounds");
        let at = ((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
        ctx.input.pointer = Some(at);
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.released, ctx.input.down) = (true, false);
        ctx.frame(&mut target, &mut app);
        assert_eq!(
            app.repos.filter,
            repos_view::RepoFilter::Private,
            "clicking 仅私有 must apply it"
        );
    }
}

#[cfg(test)]
mod inspector_tests {
    use super::*;
    use cpui::{Context, Offscreen, Shortcut};

    fn app() -> KovaApp {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.toml");
        std::fs::write(
            &path,
            "[defaults]\naccount = \"Acme\"\n\n[[accounts]]\nname = \"Acme\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/acme/**\"]\n",
        )
        .expect("write");
        // The dir has to live as long as the app's reads; leak it for the test.
        std::mem::forget(dir);
        KovaApp::with_accounts_path(Some(path))
    }

    /// ⌘I opens the picker; hovering an element names it and gives its
    /// bounds; a click copies the description; ⌘I closes it again.
    #[test]
    fn the_picker_names_and_copies_an_element() {
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("an offscreen target");
        let mut app = app();
        ctx.frame(&mut target, &mut app);

        // ⌘I: the picker opens.
        ctx.input.shortcuts.push(Shortcut::command('i'));
        ctx.frame(&mut target, &mut app);
        assert!(app.inspector.open, "⌘I must open the picker");

        // Hover the fold button: the card names it.
        let fold = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("切换侧栏"))
            .map(|(_, node)| node.clone())
            .expect("the fold is on screen")
            .bounds()
            .expect("bounds");
        ctx.input.pointer = Some((
            ((fold.x0 + fold.x1) / 2.0) as f32,
            ((fold.y0 + fold.y1) / 2.0) as f32,
        ));
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);

        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("工具栏按钮") && text.contains("折叠侧栏"),
            "the card must name the element: {text}"
        );
        assert!(
            text.contains("点击复制"),
            "the card must say the click copies: {text}"
        );

        // Click: the description lands in the clipboard.
        (ctx.input.pressed, ctx.input.down) = (true, true);
        ctx.frame(&mut target, &mut app);
        (ctx.input.pressed, ctx.input.down) = (false, false);
        (ctx.input.released, ctx.input.down) = (true, false);
        let output = ctx.frame(&mut target, &mut app);
        let copied = output.clipboard.expect("the click must copy a description");
        assert!(
            copied.contains("\"kind\":\"工具栏按钮\"") && copied.contains("\"label\":\"折叠侧栏\""),
            "the copied description must name the element: {copied}"
        );
        assert!(
            copied.contains("\"x\":"),
            "the description must carry the bounds: {copied}"
        );

        // ⌘I again: closed, and the card is gone.
        ctx.input.shortcuts.push(Shortcut::command('i'));
        ctx.frame(&mut target, &mut app);
        assert!(!app.inspector.open, "⌘I must close the picker");
    }
}

#[cfg(test)]
mod inspector_snap {
    use super::*;
    use cpui::{Context, Offscreen, Shortcut};

    #[test]
    #[ignore = "writes a BMP to /tmp for eyeballing"]
    fn snap_picker() {
        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("o");
        let mut app = KovaApp::default();
        ctx.frame(&mut target, &mut app);
        ctx.input.shortcuts.push(Shortcut::command('i'));
        ctx.frame(&mut target, &mut app);
        // Hover the fold button.
        if let Some(b) = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("切换侧栏"))
            .and_then(|(_, node)| node.bounds())
        {
            ctx.input.pointer = Some((((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
        }
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        let snapshot = target.snapshot();
        let (w, h) = (snapshot.width, snapshot.height);
        let row_bytes = w * 3;
        let padding = (4 - row_bytes % 4) % 4;
        let image_size = (row_bytes + padding) * h;
        let mut out = Vec::new();
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(54 + image_size).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&image_size.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        for y in (0..h).rev() {
            for x in 0..w {
                let p = snapshot.pixels[(y * w + x) as usize];
                out.extend_from_slice(&[p as u8, (p >> 8) as u8, (p >> 16) as u8]);
            }
            out.extend(std::iter::repeat_n(0, padding as usize));
        }
        std::fs::write("/tmp/kova-picker.bmp", out).expect("w");
    }
}

#[cfg(test)]
mod picker_tree_app_probe {
    use super::*;
    use cpui::{Context, Offscreen, Shortcut};

    /// The file tree's rows are pickable: hovering one names it in the
    /// picker (the user reported the content area not selectable).
    #[test]
    fn the_picker_names_file_tree_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).expect("mkdir");
        std::fs::write(repo.join("README.md"), "# hi\n").expect("write");
        let config = dir.path().join("accounts.toml");
        std::fs::write(
            &config,
            "[defaults]\naccount = \"Acme\"\n\n[[accounts]]\nname = \"Acme\"\nprovider = \"github\"\nlogin = \"acme-user\"\nemail = \"acme@example.com\"\nmatch = [\"github.com/acme/**\"]\n",
        )
        .expect("write");

        let mut app = KovaApp::with_accounts_path(Some(config));
        app.files.open(&repo);

        let mut ctx = Context::new(theme::kova());
        let mut target = Offscreen::new(1120.0, 740.0, 1.0).expect("o");
        ctx.frame(&mut target, &mut app);

        ctx.input.shortcuts.push(Shortcut::command('i'));
        ctx.frame(&mut target, &mut app);
        assert!(app.inspector.open);

        // Hover the README row of the tree.
        let b = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, n)| {
                n.bounds().is_some_and(|b| b.x0 < 300.0 && b.y0 > 30.0)
                    && n.value().is_some_and(|v| v.contains("README.md"))
            })
            .and_then(|(_, n)| n.bounds())
            .expect("README tree row");
        ctx.input.pointer = Some((((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        let text = ctx
            .accessibility()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()))
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            text.contains("文件树文件 · README.md"),
            "the tree row must be named in the picker: {text}"
        );
    }
}

#[cfg(test)]
mod sidebar_context_menu_tests {
    use super::*;
    use crate::model::{RepoGroup, RepoRow};
    use cpui::{Context, Offscreen};

    fn row(local: Option<std::path::PathBuf>) -> RepoRow {
        RepoRow {
            full_name: "acme/app".to_string(),
            private: false,
            clone_url: "https://example.com/acme/app.git".to_string(),
            ssh_url: String::new(),
            html_url: "https://example.com/acme/app".to_string(),
            updated_at: String::new(),
            description: String::new(),
            fork: false,
            archived: false,
            local_path: local,
        }
    }

    fn app_with(local: Option<std::path::PathBuf>) -> KovaApp {
        let mut app = KovaApp::with_accounts_path(None);
        app.repos.state.groups = vec![RepoGroup {
            account: "Acct".to_string(),
            provider: "github".to_string(),
            repos: vec![row(local)],
        }];
        app.repos.state.listed = true;
        app
    }

    fn text_of(ctx: &Context) -> String {
        ctx.accessibility()
            .nodes
            .iter()
            .map(|(_, node)| node)
            .filter_map(|node| node.value().or(node.label()))
            .collect::<Vec<_>>()
            .join("")
    }

    /// A secondary press on the sidebar row, then the frame that follows.
    fn right_click_row(ctx: &mut Context, target: &mut Offscreen, app: &mut KovaApp) {
        let node = ctx
            .accessibility()
            .nodes
            .iter()
            .find(|(_, node)| node.value() == Some("acme/app"))
            .map(|(_, node)| node.clone())
            .expect("the acme/app row is on screen");
        let bounds = node.bounds().expect("the row has bounds");
        let at = (
            (bounds.x0 + bounds.x1) as f32 / 2.0,
            (bounds.y0 + bounds.y1) as f32 / 2.0,
        );
        ctx.input.pointer = Some(at);
        ctx.input.secondary = true;
        ctx.frame(target, app);
        ctx.input.secondary = false;
        ctx.frame(target, app);
    }

    /// A cloned sidebar row right-click offers the open-with actions; an
    /// uncloned one offers nothing rather than items that do nothing (R8).
    #[test]
    fn the_sidebar_row_context_menu_follows_the_folder() {
        for (local, expect_menu) in [
            (Some(std::path::PathBuf::from("/tmp/acme-app")), true),
            (None, false),
        ] {
            let mut app = app_with(local);
            let mut ctx = Context::new(crate::theme::kova());
            let mut target = Offscreen::new(1000.0, 700.0, 1.0).expect("an offscreen target");
            ctx.frame(&mut target, &mut app);
            right_click_row(&mut ctx, &mut target, &mut app);

            let text = text_of(&ctx);
            assert_eq!(
                text.contains("在访达中显示"),
                expect_menu,
                "the menu must follow the folder: {text}"
            );
        }
    }
}

#[cfg(test)]
mod sidebar_status_tests {
    use super::*;

    /// The bar says what runs, in the order a user waits in it: the clone
    /// first, the refresh second, nothing when idle.
    #[test]
    fn the_status_bar_follows_what_runs() {
        let mut app = KovaApp::with_accounts_path(None);
        assert_eq!(sidebar_status(&app), None, "idle hides the bar");

        app.repos.refreshing = true;
        assert_eq!(
            sidebar_status(&app).as_deref(),
            Some("正在刷新仓库列表…"),
            "the refresh is the second thing waited for"
        );

        app.repos.clone = Some(repos_view::CloneJob::for_tests(
            "acme/app",
            "remote: Compressing objects",
        ));
        let status = sidebar_status(&app).expect("the clone is the first thing waited for");
        assert!(status.contains("acme/app"), "{status}");
        assert!(status.contains("Compressing"), "{status}");
    }
}

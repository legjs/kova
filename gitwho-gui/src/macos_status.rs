//! 菜单栏常驻图标：NSStatusItem + 中文菜单。
//!
//! CPUI 0.2 没有状态栏封装，这里直接通过 Objective-C 运行时（objc2）建立
//! NSStatusBar 的 item。菜单项把 [`StatusAction`] 发进通道并唤醒应用；
//! 动作如何落到窗口与主题上由 `app.rs` 决定。
//!
//! 非 macOS 平台不创建任何东西：[`spawn`] 返回 `None`，应用保持普通窗口
//! 行为（没有菜单栏就没有退出的菜单项，关窗即退出，等同旧行为）。

use std::sync::mpsc::Sender;

use cpui::{Appearance, Waker};

/// kova's mark (the two overlapping circles of the app icon) as a white
/// glyph on transparent, for the menu bar's template image.
const MENU_MARK: &[u8] = include_bytes!("../assets/menu-mark.png");

/// 菜单项发出的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusAction {
    /// 显示窗口（没有就打开，已隐藏就展示，已打开就置前）。
    ShowWindow,
    /// 切换外观。
    Theme(Appearance),
    /// 打开设置。
    Settings,
    /// 检查更新。
    CheckUpdate,
    /// 退出应用。
    Quit,
}

impl StatusAction {
    /// 菜单项的 tag ↔ 动作。纯数据，菜单构建与离线测试共用。
    pub fn tag(self) -> isize {
        match self {
            StatusAction::ShowWindow => 1,
            StatusAction::Theme(Appearance::Light) => 2,
            StatusAction::Theme(Appearance::Dark) => 3,
            StatusAction::Theme(Appearance::System) => 4,
            StatusAction::CheckUpdate => 5,
            StatusAction::Quit => 6,
            StatusAction::Settings => 7,
        }
    }

    /// 从菜单项的 tag 还原动作；不认识的 tag 返回 `None`。
    pub fn from_tag(tag: isize) -> Option<StatusAction> {
        Some(match tag {
            1 => StatusAction::ShowWindow,
            2 => StatusAction::Theme(Appearance::Light),
            3 => StatusAction::Theme(Appearance::Dark),
            4 => StatusAction::Theme(Appearance::System),
            5 => StatusAction::CheckUpdate,
            6 => StatusAction::Quit,
            7 => StatusAction::Settings,
            _ => return None,
        })
    }
}

/// 菜单的静态描述：`None` 是分隔线，`Some((tag, 标题))` 是动作项。
///
/// 界面的语言是中文，菜单也是中文（与 CLI 的英文输出不同，这是刻意的）。
pub fn menu_entries() -> Vec<Option<(isize, &'static str)>> {
    vec![
        Some((StatusAction::ShowWindow.tag(), crate::i18n::t("显示窗口"))),
        None,
        Some((
            StatusAction::Theme(Appearance::Light).tag(),
            crate::i18n::t("浅色"),
        )),
        Some((
            StatusAction::Theme(Appearance::Dark).tag(),
            crate::i18n::t("深色"),
        )),
        Some((
            StatusAction::Theme(Appearance::System).tag(),
            crate::i18n::t("跟随系统"),
        )),
        None,
        Some((StatusAction::Settings.tag(), crate::i18n::t("设置…"))),
        Some((StatusAction::CheckUpdate.tag(), crate::i18n::t("检查更新…"))),
        None,
        Some((StatusAction::Quit.tag(), crate::i18n::t("退出 kova"))),
    ]
}

/// 由 [`spawn`] 创建的菜单栏项；持有它才能让图标留在菜单栏上。
///
/// 放下（drop）本身不撤下图标；应用运行期间持有它即可。
#[cfg(target_os = "macos")]
pub struct StatusItem {
    // The objects are owned here so the status item, its menu and the
    // action target live as long as the app does. Dropping the struct
    // releases them, which also removes the item from the menu bar.
    _item: objc2::rc::Retained<objc2::runtime::AnyObject>,
    _menu: objc2::rc::Retained<objc2::runtime::AnyObject>,
    _target: objc2::rc::Retained<objc2::runtime::AnyObject>,
}

/// 在非 macOS 平台上 `spawn` 不创建任何东西，这个类型没有内容。
#[cfg(not(target_os = "macos"))]
pub struct StatusItem;

/// 创建菜单栏项。菜单动作进入 `sender`，随后的 `waker.wake()` 让应用在
/// 下一次 `update` 里处理它们。
///
/// 返回 `None` 表示此环境不支持或创建失败（例如没有 Foundation 类）：
/// 应用应保持普通窗口行为。
#[cfg(target_os = "macos")]
pub fn spawn(sender: Sender<StatusAction>, waker: Waker) -> Option<StatusItem> {
    imp::spawn(sender, waker)
}

/// 非 macOS 平台没有菜单栏，返回 `None`。
#[cfg(not(target_os = "macos"))]
pub fn spawn(_sender: Sender<StatusAction>, _waker: Waker) -> Option<StatusItem> {
    None
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::CString;
    use std::sync::mpsc::Sender;
    use std::sync::{Mutex, OnceLock};

    use cpui::Waker;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_core_foundation::CGSize;

    use super::{menu_entries, StatusAction, StatusItem, MENU_MARK};

    /// 菜单动作的接收端：一次安装，进程生命周期内不变。
    static SINK: OnceLock<Mutex<Option<Sender<StatusAction>>>> = OnceLock::new();
    /// 应用帧循环的唤醒器。
    static WAKE: OnceLock<Mutex<Option<Waker>>> = OnceLock::new();

    /// 菜单项被选中时，AppKit 在这个对象上调用 `kovaAction:`。
    ///
    /// `sender` 是 NSMenuItem；它的 tag 是 [`StatusAction::tag`] 给的编号。
    extern "C-unwind" fn on_action(_this: *mut AnyObject, _cmd: Sel, sender: *mut AnyObject) {
        // SAFETY: AppKit 传进来的 item 是活的 NSMenuItem；`tag` 返回 NSInteger。
        let tag: isize = unsafe { msg_send![sender, tag] };
        let Some(action) = StatusAction::from_tag(tag) else {
            return;
        };
        if let Some(sink) = SINK.get() {
            if let Ok(guard) = sink.lock() {
                if let Some(sender) = guard.as_ref() {
                    let _ = sender.send(action);
                }
            }
        }
        if let Some(wake) = WAKE.get() {
            if let Ok(guard) = wake.lock() {
                if let Some(waker) = guard.as_ref() {
                    waker.wake();
                }
            }
        }
    }

    /// 一次创建、进程内复用的动作目标类。
    fn target_class() -> Option<&'static AnyClass> {
        if let Some(cls) = AnyClass::get(c"KovaStatusTarget") {
            return Some(cls);
        }
        let mut builder = ClassBuilder::new(c"KovaStatusTarget", class!(NSObject))?;
        // SAFETY: `on_action` 的签名 (self, _cmd, NSMenuItem*) 与
        // `- (void)kovaAction:(id)sender` 一致。
        unsafe {
            builder.add_method(sel!(kovaAction:), on_action as ActionImpl);
        }
        Some(builder.register())
    }

    type ActionImpl = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject);

    /// `NSString` from a Rust string (autoreleased; used immediately).
    fn ns_string(text: &str) -> *mut AnyObject {
        let c = CString::new(text).expect("no NUL in a menu title");
        // SAFETY: the C string is valid for the call; the class is the
        // live NSString in the system's Foundation.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    pub fn spawn(sender: Sender<StatusAction>, waker: Waker) -> Option<StatusItem> {
        let _ = SINK.set(Mutex::new(Some(sender)));
        let _ = WAKE.set(Mutex::new(Some(waker)));

        let class = target_class()?;
        unsafe {
            // Target: +1 from `new`, owned by the returned StatusItem.
            let raw_target: *mut AnyObject = msg_send![class, new];
            let target = Retained::from_raw(raw_target)?;

            // NSStatusBar.systemStatusBar.statusItem(withLength: NSVariableStatusItemLength)
            let bar: *mut AnyObject = msg_send![class!(NSStatusBar), systemStatusBar];
            let raw_item: *mut AnyObject = msg_send![bar, statusItemWithLength: -1.0f64];
            // `statusItemWithLength:` returns +0; take our own +1.
            let _: *mut AnyObject = msg_send![raw_item, retain];
            let item = Retained::from_raw(raw_item)?;

            // The menu bar mark is kova's own glyph -- the two overlapping
            // circles of the app icon -- as a monochrome template image,
            // the way menu bar items are drawn (the Dock keeps the
            // multi-colour icon). The PNG is the white mark extracted from
            // the icon, embedded so the binary carries no resource lookup;
            // 20x20 so it reads at the system items' weight.
            let button: *mut AnyObject = msg_send![&*item, button];
            let data: *mut AnyObject = msg_send![
                class!(NSData),
                dataWithBytes: MENU_MARK.as_ptr().cast::<std::ffi::c_void>(),
                length: MENU_MARK.len()
            ];
            let alloc: *mut AnyObject = msg_send![class!(NSImage), alloc];
            let image: *mut AnyObject = msg_send![alloc, initWithData: data];
            if !image.is_null() {
                let () = msg_send![image, setTemplate: Bool::YES];
                let () = msg_send![image, setSize: CGSize::new(20.0, 20.0)];
                let () = msg_send![button, setImage: image];
                let _: *mut AnyObject = msg_send![image, autorelease];
            }
            let tooltip = ns_string("kova");
            let () = msg_send![button, setToolTip: tooltip];

            // The menu: a fresh NSMenu, one NSMenuItem per entry.
            let raw_menu: *mut AnyObject = msg_send![class!(NSMenu), alloc];
            let raw_menu: *mut AnyObject = msg_send![raw_menu, init];
            let menu = Retained::from_raw(raw_menu)?;
            let action = sel!(kovaAction:);
            let empty = ns_string("");
            for entry in menu_entries() {
                match entry {
                    None => {
                        let separator: *mut AnyObject =
                            msg_send![class!(NSMenuItem), separatorItem];
                        let () = msg_send![&*menu, addItem: separator];
                    }
                    Some((tag, title)) => {
                        let title = ns_string(title);
                        let raw_item: *mut AnyObject = msg_send![class!(NSMenuItem), alloc];
                        let raw_item: *mut AnyObject = msg_send![
                            raw_item,
                            initWithTitle: title,
                            action: action,
                            keyEquivalent: empty
                        ];
                        let Some(menu_item) = Retained::from_raw(raw_item) else {
                            continue;
                        };
                        let () = msg_send![&*menu_item, setTarget: &*target];
                        let () = msg_send![&*menu_item, setTag: tag];
                        let () = msg_send![&*menu, addItem: &*menu_item];
                    }
                }
            }
            let () = msg_send![&*item, setMenu: &*menu];

            Some(StatusItem {
                _item: item,
                _menu: menu,
                _target: target,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_entry_round_trips_its_action() {
        let mut actions = Vec::new();
        for (tag, title) in menu_entries().into_iter().flatten() {
            assert!(!title.is_empty(), "a menu item needs a title");
            let action = StatusAction::from_tag(tag).expect("its tag names an action");
            assert_eq!(action.tag(), tag);
            actions.push(action);
        }
        assert_eq!(
            actions,
            vec![
                StatusAction::ShowWindow,
                StatusAction::Theme(Appearance::Light),
                StatusAction::Theme(Appearance::Dark),
                StatusAction::Theme(Appearance::System),
                StatusAction::Settings,
                StatusAction::CheckUpdate,
                StatusAction::Quit,
            ]
        );
        assert_eq!(StatusAction::from_tag(999), None);
    }

    #[test]
    fn the_menu_is_in_chinese_with_the_app_name() {
        let titles: Vec<&str> = menu_entries()
            .into_iter()
            .flatten()
            .map(|(_, title)| title)
            .collect();
        assert!(titles.contains(&"显示窗口"));
        assert!(titles.contains(&"浅色"));
        assert!(titles.contains(&"深色"));
        assert!(titles.contains(&"跟随系统"));
        assert!(titles.contains(&"设置…"));
        assert!(titles.contains(&"检查更新…"));
        assert!(titles.contains(&"退出 kova"));
    }

    #[test]
    fn the_tags_are_distinct() {
        let mut tags: Vec<isize> = menu_entries()
            .into_iter()
            .flatten()
            .map(|(tag, _)| tag)
            .collect();
        let count = tags.len();
        tags.sort_unstable();
        tags.dedup();
        assert_eq!(tags.len(), count, "two menu items share a tag");
    }
}

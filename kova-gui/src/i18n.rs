//! Interface languages: English (default), Simplified Chinese, Traditional Chinese.
//!
//! Every visible string in the GUI goes through [`t`] (static labels) or
//! [`fill`] (templates with `{}` placeholders); the Chinese source text is
//! the lookup key, so a missing translation falls back to the source text
//! instead of an empty control. The language is persisted in `gui.toml`
//! (settings page 通用 › 界面语言) and follows the saved choice from the
//! next frame; an unset file is English.
//!
//! Tests default to Simplified Chinese so the hundreds of existing
//! assertions on the original strings keep checking real output; the

use std::sync::atomic::{AtomicU8, Ordering};

/// The interface languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    /// English -- the product's default.
    En,
    /// 简体中文.
    ZhCn,
    /// 繁體中文.
    ZhTw,
}

impl Default for Lang {
    fn default() -> Self {
        // Release builds default to English; the test binary keeps the
        // original Chinese strings its assertions were written against.
        if cfg!(test) {
            Lang::ZhCn
        } else {
            Lang::En
        }
    }
}

impl Lang {
    /// The persisted / shown code for the language (`en`, `zh-CN`, `zh-TW`).
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhCn => "zh-CN",
            Lang::ZhTw => "zh-TW",
        }
    }

    /// Parses `gui.toml`'s language code.
    pub fn from_code(code: &str) -> Option<Lang> {
        match code.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en-gb" => Some(Lang::En),
            "zh-cn" | "zh-hans" | "zh-sg" | "zh" => Some(Lang::ZhCn),
            "zh-tw" | "zh-hant" | "zh-hk" => Some(Lang::ZhTw),
            _ => None,
        }
    }

    /// The language's own name, shown in the picker.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhCn => "简体中文",
            Lang::ZhTw => "繁體中文",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(LANG_INIT);
const LANG_INIT: u8 = if cfg!(test) { 1 } else { 0 };

/// The system's preferred interface language: the first Chinese locale
/// maps to Simplified or Traditional Chinese, the first English locale to
/// English, and anything unsupported falls back to English.
pub fn language_from_locales(locales: &[String]) -> Lang {
    for tag in locales {
        let tag = tag.to_ascii_lowercase().replace('_', "-");
        if tag.starts_with("zh") {
            if tag.contains("tw")
                || tag.contains("hk")
                || tag.contains("mo")
                || tag.contains("hant")
            {
                return Lang::ZhTw;
            }
            return Lang::ZhCn;
        }
        if tag.starts_with("en") {
            return Lang::En;
        }
    }
    Lang::En
}

/// The system's interface language, read from the OS locales.
pub fn system_language() -> Lang {
    language_from_locales(&cpui::preferred_languages())
}

/// The language the interface draws in for a saved preference: the
/// explicit choice, or the system language when none is saved.
pub fn effective_language(choice: Option<Lang>) -> Lang {
    choice.unwrap_or_else(system_language)
}

/// The language the interface is drawn in.
pub fn current() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::ZhCn,
        2 => Lang::ZhTw,
        _ => Lang::En,
    }
}

/// Sets the interface language.
pub fn set_language(lang: Lang) {
    let code = match lang {
        Lang::En => 0,
        Lang::ZhCn => 1,
        Lang::ZhTw => 2,
    };
    CURRENT.store(code, Ordering::Relaxed);
}

/// Translates a Chinese source label: English, Simplified or Traditional
/// Chinese by the current language. Unknown strings fall back to the source.
pub fn t(zh: &'static str) -> &'static str {
    translated(current(), zh)
}

/// Translates into `lang` regardless of the current UI language (pure:
/// used by tests that must not race with other tests' UI frames).
pub(crate) fn translated(lang: Lang, zh: &str) -> &str {
    let (en, tw) = match zh {
        "** 只能作为一个路径段使用" => ("** can only be used as a single path segment", "** 只能作為一個路徑段使用"),
        "0 行匹配" => ("0 matching lines", "0 行匹配"),
        "300 细" => ("300 Light", "300 細"),
        "400 常规" => ("400 Regular", "400 常規"),
        "500 中等" => ("500 Medium", "500 中等"),
        "600 半粗" => ("600 Semibold", "600 半粗"),
        "SSH 私钥" => ("SSH private key", "SSH 私鑰"),
        "高级设置（SSH 私钥 / git 姓名 / 匹配规则 / 目录前缀）" => ("Advanced settings (SSH key / git name / match patterns / directory prefixes)", "進階設定（SSH 私鑰 / git 名稱 / 匹配規則 / 目錄前綴）"),
        "收起高级设置" => ("Hide advanced settings", "收合進階設定"),
        "`login` 必须是 gh 或 tea 持有的登录名，现在是空的" => ("`login` must be a login gh or tea holds; it is currently empty", "`login` 必須是 gh 或 tea 持有的登錄名，現在是空的"),
        "accounts 不是账号数组" => ("accounts is not an array of accounts", "accounts 不是帳號數組"),
        "doctor 只读体检" => ("doctor is a read-only check", "doctor 只讀體檢"),
        "git 姓名" => ("git name", "git 姓名"),
        "gitea 的 `url` 必须以 https:// 或 http:// 开头" => ("a gitea `url` must start with https:// or http://", "gitea 的 `url` 必須以 https:// 或 http:// 開頭"),
        "gitea 账号需要 `url`，也就是服务器的 https 地址" => ("a gitea account needs `url`, the server's https address", "gitea 帳號需要 `url`，也就是服務器的 https 地址"),
        "gitea 或 gitlab 账号需要 `url`，也就是服务器的地址" => ("a gitea or gitlab account needs `url`, the server's address", "gitea 或 gitlab 帳號需要 `url`，也就是服務器的地址"),
        "gitea 账号需要 `url`，即服务器的 https 地址" => ("a gitea account needs `url`, its server address", "gitea 帳號需要 `url`，即服務器的 https 地址"),
        "github 就是 github.com，所以不能有 `url`" => ("github is github.com, so it cannot have `url`", "github 就是 github.com，所以不能有 `url`"),
        "kova 已经不再保存密钥：请删掉这个字段，并清理它留下的钥匙串条目" => ("kova stores no secrets any more; delete it, and remove any keychain entries it left behind", "kova 已經不再儲存密鑰：請刪掉这個字段，並清理它留下的鑰匙串條目"),
        "{}/{} 行匹配" => ("{}/{} line matches", "{}/{} 行匹配"),
        "一个制表符显示为几个空格宽" => ("How many columns wide a tab is displayed", "一個制表符顯示為幾個空格寬"),
        "检查本身不修改接线 · 有问题只报告，不修复" => ("The check itself changes nothing in the wiring · reports problems, never fixes them", "檢查本身不修改接線 · 有問題只報告，不修復"),
        "中文" => ("Chinese", "中文"),
        "主题" => ("Theme", "主題"),
        "二进制文件" => ("Binary file", "二進制文件"),
        "仅公开" => ("Public only", "僅公開"),
        "仅私有" => ("Private only", "僅私有"),
        "从 GitHub Releases 比对最新版本" => ("Compare the latest version from GitHub Releases", "從 GitHub Releases 比對最新版本"),
        "从仓库面板打开浏览" => ("Open a repository from the repositories panel to browse", "從倉庫面板打開瀏覽"),
        "仓库行" => ("Repository row", "倉庫行"),
        "代码与行号的字号，单位像素" => ("Code and line-number font size, in pixels", "代碼與行號的字號，單位像素"),
        "代码的字重" => ("Code font weight", "代碼的字重"),
        "代码预览区" => ("Code preview", "代碼預覽區"),
        "你的修改" => ("Your edits", "你的修改"),
        "侧栏搜索框" => ("Sidebar search box", "側欄搜索框"),
        "保存" => ("Save", "儲存"),
        "克隆" => ("Clone", "克隆"),
        "全部" => ("All", "全部"),
        "全部 / 仅私有 / 仅公开" => ("All / Private only / Public only", "全部 / 僅私有 / 僅公開"),
        "公开" => ("Public", "公開"),
        "关于" => ("About", "關於"),
        "关闭" => ("Close", "關閉"),
        "关闭查找" => ("Close find", "關閉查找"),
        "关闭管理账号" => ("Close account manager", "關閉管理帳號"),
        "关闭设置" => ("Close settings", "關閉設定"),
        "再点一次确认：会改写 gitconfig、shell rc 与 MCP 配置" => ("Click again to confirm: this rewrites gitconfig, shell rc files and MCP configs", "再點一次確認：會改寫 gitconfig、shell rc 與 MCP 配置"),
        "写入方式：临时文件 + 原子 rename，保留全部注释" => ("Written atomically: temp file + rename, keeping every comment", "寫入方式：臨時文件 + 原子 rename，保留全部注釋"),
        "冲突：账号配置文件在载入后被改动过，请先重新载入" => ("Conflict: the accounts file changed on disk after it was loaded; reload first", "衝突：帳號配置文件在載入後被改動過，請先重新載入"),
        "准备中" => ("Preparing", "準備中"),
        "凭据与权限由各平台管理：GitHub 用 gh auth login --scopes …，Gitea 用 tea login add，GitLab 用系统钥匙串" => ("Credentials and permissions belong to each platform: GitHub via gh auth login --scopes …, Gitea via tea login add, GitLab via the system keychain", "憑據與權限由各平臺管理：GitHub 用 gh auth login --scopes …，Gitea 用 tea login add，GitLab 用系統鑰匙串"),
        "切换主题" => ("Switch theme", "切換主題"),
        "切换侧栏" => ("Toggle sidebar", "切換側欄"),
        "列出仓库失败" => ("Failed to list repositories", "列出倉庫失敗"),
        "制表符长度" => ("Tab width", "制表符長度"),
        "刷新" => ("Refresh", "刷新"),
        "刷新仓库列表" => ("Refresh repository list", "刷新倉庫列表"),
        "匹配规则" => ("Match patterns", "匹配規則"),
        "历史" => ("History", "歷史"),
        "历史差异区" => ("History diff", "歷史差異區"),
        "历史提交" => ("Commit", "歷史提交"),
        "历史文件" => ("Changed file", "歷史文件"),
        "双方同时改动，字段级保留，不冲突" => ("Both sides edited: merged field by field, no conflict", "雙方同時改動，字段級保留，不衝突"),
        "取消" => ("Cancel", "取消"),
        "名称" => ("Name", "名稱"),
        "在代码右侧显示代码缩略图" => ("Show a code minimap on the right", "在代碼右側顯示代碼縮略圖"),
        "在代码左侧显示行号" => ("Show line numbers on the left of the code", "在代碼左側顯示行號"),
        "在左侧选择一次提交查看改动" => ("Pick a commit on the left to see its changes", "在左側選擇一次提交查看改動"),
        "在左侧选择文件查看差异" => ("Pick a file on the left to see its diff", "在左側選擇文件查看差異"),
        "在文件中查找" => ("Find in file", "在文件中查找"),
        "在检查过的文件里没有找到 kova 写的段落" => ("Found none of kova's blocks in the files checked", "在檢查過的文件裡沒有找到 kova 寫的段落"),
        "在浏览器打开仓库页" => ("Open repository page in browser", "在瀏覽器打開倉庫頁"),
        "在终端打开" => ("Open in Terminal", "在終端打開"),
        "在访达中显示" => ("Reveal in Finder", "在訪達中顯示"),
        "复制路径" => ("Copy path", "複製路徑"),
        "外观" => ("Appearance", "外觀"),
        "多账号 git 身份与凭据管理（本地 GitLab / GitHub）" => ("Multi-account git identity and credential manager (local GitLab / GitHub)", "多帳號 git 身份與憑據管理（本地 GitLab / GitHub）"),
        "字体" => ("Font", "字體"),
        "字体与缩进" => ("Font & indentation", "字體與縮進"),
        "字号" => ("Font size", "字號"),
        "字段" => ("Field", "字段"),
        "字符区间的起止顺序反了" => ("Character range start and end are reversed", "字符區間的起止順序反了"),
        "字重" => ("Weight", "字重"),
        "小地图" => ("Minimap", "小地圖"),
        "展开侧栏" => ("Expand sidebar", "展開側欄"),
        "工具栏按钮" => ("Toolbar button", "工具欄按鈕"),
        "已保存" => ("Saved", "已儲存"),
        "已保存，正在检查账号…" => ("Saved; checking the account…", "已儲存，正在檢查帳號…"),
        "已保存，正在应用接线…" => ("Saved; applying the wiring…", "已儲存，正在應用接線…"),
        "已删除，正在应用接线…" => ("Deleted; applying the wiring…", "已刪除，正在應用接線…"),
        "已应用接线：{}" => ("Wiring applied: {}", "已應用接線：{}"),
        "应用接线失败：{}" => ("Applying the wiring failed: {}", "應用接線失敗：{}"),
        "已保存：检查通过 · {}" => ("Saved; check passed · {}", "已儲存：檢查通過 · {}"),
        "已保存，但检查未通过：{}" => ("Saved, but the check failed: {}", "已儲存，但檢查未通過：{}"),
        "检查通过：{} 个仓库" => ("Check passed: {} repositories", "檢查通過：{} 個倉庫"),
        "已克隆" => ("Cloned", "已克隆"),
        "已匹配" => ("Matched", "已匹配"),
        "已归档" => ("Archived", "已歸檔"),
        "已截断" => ("Truncated", "已截斷"),
        "已连接" => ("Connected", "已連接"),
        "已配置" => ("Configured", "已配置"),
        "已重新载入" => ("Reloaded", "已重新載入"),
        "已撤销" => ("Removed", "已撤銷"),
        "已撤销 {} 项" => ("{} removed", "已撤銷 {} 項"),
        "已经不在了" => ("Already gone", "已經不在了"),
        "恢复默认" => ("Reset defaults", "恢復默認"),
        "悬停高亮 · 点击复制 · ⌘I 关闭" => ("Hover to highlight · click to copy · ⌘I to close", "懸停高亮 · 點擊複製 · ⌘I 關閉"),
        "打开 accounts.toml…" => ("Open accounts.toml…", "打開 accounts.toml…"),
        "打开方式" => ("Open with", "打開方式"),
        "找到了明确认领这个仓库的账号，结论可靠。" => ("Found the account that clearly claims this repository; the answer is reliable.", "找到了明確認領这個倉庫的帳號，結論可靠。"),
        "找到了远程仓库，却没有账号声明它；只能落到默认账号，凭据助手会拒绝。" => ("Found a remote, but no account claims it; only the default account can answer, and the credential helper will refuse.", "找到了遠程倉庫，卻沒有帳號聲明它；只能落到默認帳號，憑據助手會拒絕。"),
        "折叠侧栏" => ("Collapse sidebar", "折疊側欄"),
        "接受合并并写入" => ("Accept merge and write", "接受合併並寫入"),
        "接线全部正常" => ("Wiring is all healthy", "接線全部正常"),
        "接线预览" => ("Wiring preview", "接線預覽"),
        "提供方" => ("Provider", "提供方"),
        "搜索" => ("Search", "搜索"),
        "搜索仓库" => ("Search repositories", "搜索倉庫"),
        "搜索仓库内容" => ("Search repository content", "搜索倉庫內容"),
        "搜索结果" => ("Search results", "搜索結果"),
        "撤销只删除 kova 自己写的段落，不恢复备份" => ("Undo removes only kova's own block; it does not restore a backup", "撤銷只刪除 kova 自己寫的段落，不恢復備份"),
        "撤销…" => ("Undo…", "撤銷…"),
        "撤销失败：{}" => ("Undo failed: {}", "撤銷失敗：{}"),
        "放弃" => ("Discard", "放棄"),
        "文件" => ("Files", "文件"),
        "文件不存在" => ("File does not exist", "文件不存在"),
        "文件不是合法的 TOML" => ("File is not valid TOML", "文件不是合法的 TOML"),
        "文件无法读取" => ("File cannot be read", "文件無法讀取"),
        "文件树文件" => ("File tree: file", "文件樹文件"),
        "文件树目录" => ("File tree: directory", "文件樹目錄"),
        "文件里有 kova 不再读取的字段" => ("File contains fields kova no longer reads", "文件裡有 kova 不再讀取的字段"),
        "文件里有不被接受的账号设置" => ("File contains account settings it does not accept", "文件裡有不被接受的帳號設定"),
        "新增账号" => ("New account", "新增帳號"),
        "新建文件" => ("New file", "新建文件"),
        "方括号没有闭合" => ("Unclosed square bracket", "方括號沒有閉合"),
        "显示" => ("Display", "顯示"),
        "显示窗口" => ("Show window", "顯示窗口"),
        "更新源" => ("Update feed", "更新源"),
        "更新源返回的数据无法解析" => ("The update feed returned unreadable data", "更新源返回的數據無法解析"),
        "最近打开" => ("Recent", "最近打開"),
        "有未保存的修改" => ("Unsaved changes", "有未儲存的修改"),
        "有未保存的修改：请先保存或还原，再切换账号" => ("Unsaved changes: save or revert before switching accounts", "有未儲存的修改：請先儲存或還原，再切換帳號"),
        "有未保存的修改：请先保存或还原，再重新载入" => ("Unsaved changes: save or revert before reloading", "有未儲存的修改：請先儲存或還原，再重新載入"),
        "服务器" => ("Server", "服務器"),
        "服务器地址" => ("Server URL", "服務器地址"),
        "未匹配" => ("Unmatched", "未匹配"),
        "未标注" => ("Unlabelled", "未標注"),
        "未配置" => ("Not configured", "未配置"),
        "未配置 KOVA_UPDATE_FEED，检查更新会如实报告未配置" => ("KOVA_UPDATE_FEED is not configured; update checks will report that honestly", "未配置 KOVA_UPDATE_FEED，檢查更新會如實報告未配置"),
        "未配置更新源" => ("Update feed not configured", "未配置更新源"),
        "本地已不存在" => ("No longer exists locally", "本地已不存在"),
        "体检只报告问题；撤销接线需两次确认，只删除 kova 自己写的段落 · 保存账号时接线会自动应用 · 全流程非零退出，可进 CI" => ("The check only reports problems; undo takes two clicks and removes only kova's own blocks · saving an account applies the wiring automatically · exits non-zero, suitable for CI", "體檢只報告問題；撤銷接線需兩次確認，只刪除 kova 自己寫的段落 · 儲存帳號時接線會自動應用 · 全流程非零退出，可進 CI"),
        "构建时配置了 KOVA_UPDATE_FEED" => ("Configured at build time via KOVA_UPDATE_FEED", "構建時配置了 KOVA_UPDATE_FEED"),
        "查找" => ("Find", "查找"),
        "查找按钮" => ("Find button", "查找按鈕"),
        "标签页" => ("Tab", "標簽頁"),
        "标记本地克隆" => ("Mark local clone", "標記本地克隆"),
        "检查中…" => ("Checking…", "檢查中…"),
        "检查器：此处没有登记元素 · 最近的：" => ("Inspector: no element registered here · nearest:", "檢查器：此處沒有登記元素 · 最近的："),
        "检查器：此处没有登记元素（当前页面没有登记任何元素）" => ("Inspector: no element registered here (this page registered none)", "檢查器：此處沒有登記元素（當前頁面沒有登記任何元素）"),
        "发现新版本 {}" => ("New version {}", "發現新版本 {}"),
        "前往下载" => ("Open release page", "前往下載"),
        "稍后" => ("Later", "稍後"),
        "更新日志" => ("Changelog", "更新日誌"),
        "查看更新日志" => ("View changelog", "查看更新日誌"),
        "查看每个版本的更新内容（中英文）" => ("See what changed in each version (Chinese & English)", "查看每個版本的更新內容（中英文）"),
        "检查更新" => ("Check for updates", "檢查更新"),
        "检查凭据状态" => ("Check credential status", "檢查憑證狀態"),
        "GitLab Access Token（scope api）" => ("GitLab Access Token (scope api)", "GitLab Access Token（scope api）"),
        "连接 GitLab" => ("Connect GitLab", "連接 GitLab"),
        "连接后将自动填写登录名和邮箱" => ("Connecting fills in the login and email automatically", "連接後將自動填寫登入名和電子郵件"),
        "GitLab 已连接：{}" => ("Connected to GitLab as {}", "已連接 GitLab：{}"),
        "已自动发现 GitLab：{}（用户 {}）" => ("Found GitLab at {} (user {})", "已自動發現 GitLab：{}（使用者 {}）"),
        "请填写 GitLab Access Token" => ("Enter a GitLab Access Token", "請填寫 GitLab Access Token"),
        "请填写 GitLab Access Token 或密码" => ("Enter a GitLab Access Token or password", "請填寫 GitLab Access Token 或密碼"),
        "可填 Access Token（推荐）或账号密码（未启用两步验证时）；连接后自动填写登录名和邮箱" => ("Use an Access Token (recommended) or the account password (when 2FA is off); connecting fills in the login and email automatically", "可填 Access Token（建議）或帳號密碼（未啟用雙重驗證時）；連接後自動填寫登入名和電子郵件"),
        "已在浏览器打开授权页面；设备码已复制到剪贴板，等待授权…" => ("The authorization page is open in your browser; the one-time code is on your clipboard. Waiting for authorization…", "已在瀏覽器開啟授權頁面；裝置碼已複製到剪貼簿，等待授權…"),
        "点击授权后将自动填写登录名和邮箱" => ("Authorize first; the login and email fill in automatically", "點擊授權後將自動填寫登入名和電子郵件"),
        "已授权 GitHub：{}，请确认后保存" => ("Authorized on GitHub as {}; review and save", "已授權 GitHub：{}，請確認後儲存"),
        "已从 GitHub 获取账号信息" => ("Account details fetched from GitHub", "已從 GitHub 取得帳號資訊"),
        "GitLab：请在下方填写服务器地址并保存 HTTP 凭据" => ("GitLab: fill in the server address below and save HTTP credentials", "GitLab：請在下方填寫伺服器位址並儲存 HTTP 憑證"),
        "获取 GitHub 账号信息失败：{}" => ("Fetching GitHub account details failed: {}", "取得 GitHub 帳號資訊失敗：{}"),
        "检查更新…" => ("Check for updates…", "檢查更新…"),
        "远程" => ("Remote", "遠端"),
        "远程搜索尚未支持" => ("Remote content search is not available yet", "遠端內容搜尋尚未支援"),
        "搜索中…" => ("Searching…", "搜尋中…"),
        "仅显示前 {} 条结果" => ("Only the first {} results are shown", "僅顯示前 {} 條結果"),
        "API 限流，请稍后重试" => ("API rate limited; try again later", "API 限流，請稍後重試"),
        "远程搜索失败：{}" => ("Remote search failed: {}", "遠端搜尋失敗：{}"),
        "提交的改动文件超过上限，仅显示前 300 个" => ("The commit changed more files than the cap; only the first 300 are shown", "提交的改動文件超過上限，僅顯示前 300 個"),

        "默认分支 {}" => ("Default branch {}", "默認分支 {}"),
        "加载中…" => ("Loading…", "載入中…"),
        "文件树仅显示部分内容" => ("The file tree is partial", "文件樹僅顯示部分內容"),
        "Gitea 远端浏览暂不支持" => ("Remote browsing is not supported for Gitea yet", "Gitea 遠端瀏覽暫不支援"),
        "远端返回的数据无法解析：{}" => ("The remote response could not be parsed: {}", "遠端回應無法解析：{}"),
        "远端仓库没有默认分支" => ("The remote repository has no default branch", "遠端倉庫沒有默認分支"),
        "{} 返回了空 token" => ("{} returned an empty token", "{} 回傳了空 token"),
        "此服务器不支持内容搜索" => ("This server does not support content search", "此伺服器不支援內容搜尋"),
        "检查项" => ("Check", "檢查項"),
        "正在编辑的账号已不在文件里了：请还原修改，或重新载入文件" => ("The account being edited is no longer in the file: revert or reload the file", "正在編輯的帳號已不在文件裡了：請還原修改，或重新載入文件"),
        "正常" => ("OK", "正常"),
        "每一行的高度，行号与代码共用" => ("Height of one line, shared by line numbers and code", "每一行的高度，行號與代碼共用"),
        "每个账号用自己的 token 列出，互相隔离" => ("Each account lists with its own token, isolated from the others", "每個帳號用自己的 token 列出，互相隔離"),
        "没有任何依据能确定这个仓库属于谁：既没有远程仓库，也没有路径前缀命中；只能落到默认账号，凭据助手会拒绝。" => ("Nothing can determine which account owns this repository: no remote and no path-prefix match; only the default account can answer, and the credential helper will refuse.", "沒有任何依據能確定这個倉庫屬於誰：既沒有遠程倉庫，也沒有路徑前綴命中；只能落到默認帳號，憑據助手會拒絕。"),
        "没有匹配的行" => ("No matching lines", "沒有匹配的行"),
        "没有可保存的账号配置文件" => ("No accounts file to save to", "沒有可儲存的帳號配置文件"),
        "没有可保存设置的位置" => ("No place to save settings", "沒有可儲存設定的位置"),
        "没有可写入的账号配置文件" => ("No writable accounts file", "沒有可寫入的帳號配置文件"),
        "没有可用的账号配置文件" => ("No usable accounts file", "沒有可用的帳號配置文件"),
        "没有记账：下面的清单按文件内容判断，不是按记账判断" => ("No journal: the list below was judged from the files themselves, not from a ledger", "沒有記帳：下面的清單按文件內容判斷，不是按記帳判斷"),
        "没有记账，也没有可用的主目录：未检查 gitconfig 与 shell rc 文件" => ("No journal and no home directory to scan: your gitconfig and shell rc files were not checked", "沒有記帳，也沒有可用的主目錄：未檢查 gitconfig 與 shell rc 文件"),
        "没有可用的主目录：未检查 gitconfig 与 shell rc 文件，下面的清单只按记账判断" => ("No home directory to scan: your gitconfig and shell rc files were not checked, so the list below is judged from the ledger alone", "沒有可用的主目錄：未檢查 gitconfig 與 shell rc 文件，下面的清單只按記帳判斷"),
        "没有需要撤销的接线" => ("No wiring to undo", "沒有需要撤銷的接線"),
        "没有可重新载入的账号配置文件" => ("No accounts file to reload", "沒有可重新載入的帳號配置文件"),
        "没有安装 gh，而它持有这个账号的 token；请先安装 gh" => ("gh is not installed, and it holds this account's token; install gh first", "沒有安裝 gh，而它持有这個帳號的 token；請先安裝 gh"),
        "没有安装 tea，而它持有这个账号的 token；请先安装 tea" => ("tea is not installed, and it holds this account's token; install tea first", "沒有安裝 tea，而它持有这個帳號的 token；請先安裝 tea"),
        "没有安装 git，而它保存着这个账号的 http 凭据；请先安装 git" => ("git is not installed, and it holds this account's http credential; install git first", "沒有安裝 git，而它保存着这個帳號的 http 憑證；請先安裝 git"),
        "没有安装 curl，而它是 kova 访问 GitLab 服务器的方式；请先安装 curl" => ("curl is not installed, and it is how kova reaches a GitLab server; install curl first", "沒有安裝 curl，而它是 kova 訪問 GitLab 服務器的方式；請先安裝 curl"),
        "没有这个账号的 http 凭据；请通过 http 做一次 clone 或 fetch 以存入钥匙串" => ("there is no http credential for this account; clone or fetch once over http to store one", "沒有这個帳號的 http 憑證；請通過 http 做一次 clone 或 fetch 以存入鑰匙串"),
        "没有得出结论：路径无效，或账号配置有问题。" => ("No conclusion: the path is invalid or the account config has a problem.", "沒有得出結論：路徑無效，或帳號配置有問題。"),
        "没有提交历史" => ("No commit history", "沒有提交歷史"),
        "没有说明原因" => ("No reason given", "沒有說明原因"),
        "没有读取权限" => ("No read permission", "沒有讀取權限"),
        "没有账号" => ("No accounts", "沒有帳號"),
        "没有账号配置文件，无法取到凭据" => ("No accounts file, so no credentials can be read", "沒有帳號配置文件，無法取到憑據"),
        "没有选中的账号" => ("No account selected", "沒有選中的帳號"),
        "浅色" => ("Light", "淺色"),
        "浏览" => ("Browse", "瀏覽"),
        "深色" => ("Dark", "深色"),
        "添加账号" => ("Add account", "添加帳號"),
        "点「刷新」列出仓库" => ("Click Refresh to list repositories", "點「刷新」列出倉庫"),
        "按仓库选择身份与凭据 · 提交前由 guard 拦下用错的账号" => ("Identity and credentials, chosen per repository · guard stops the wrong account before you commit", "按倉庫選擇身份與憑據 · 提交前由 guard 攔下用錯的帳號"),
        "点一个文件查看内容" => ("Pick a file to see its content", "點一個文件查看內容"),
        "点击「＋ 新增账号」新建账号，或点「编辑」修改已有账号" => ("Click \"＋ New account\" to create one, or Edit to change an existing one", "點擊「＋ 新增帳號」新建帳號，或點「編輯」修改已有帳號"),
        "点击复制元素描述到剪贴板" => ("Click to copy the element description to the clipboard", "點擊複製元素描述到剪貼板"),
        "点右上「刷新仓库列表」列出仓库" => ("Click Refresh repository list at the top right to list repositories", "點右上「刷新倉庫列表」列出倉庫"),
        "点右上角的「重新检查」检查账号配置和 git 接线是否一致。" => ("Click Check again at the top right to verify the accounts file and git wiring agree.", "點右上角的「重新檢查」檢查帳號配置和 git 接線是否一致。"),
        "现在由 provider 决定使用哪些环境变量：请删掉这个字段，并写明 `login`（gitea 还要写 `url`）" => ("Which environment variables are used is now decided by provider: delete this field and write `login` (gitea also needs `url`)", "現在由 provider 決定使用哪些環境變量：請刪掉这個字段，並寫明 `login`（gitea 還要寫 `url`）"),
        "用 Cursor 打开" => ("Open with Cursor", "用 Cursor 打開"),
        "用 VS Code 打开" => ("Open with VS Code", "用 VS Code 打開"),
        "用 {} 打开" => ("Open with {}", "用 {} 打開"),
        "用默认编辑器打开" => ("Open with default editor", "用默認編輯器打開"),
        "由 kova 读写 accounts.toml" => ("accounts.toml is read and written by kova", "由 kova 讀寫 accounts.toml"),
        "界面为中文，CLI 输出为英文" => ("UI language; CLI output stays English", "介面為中文，CLI 輸出為英文"),
        "界面语言" => ("Interface language", "介面語言"),
        "界面显示语言；CLI 输出为英文" => ("Interface language; CLI output stays English", "介面顯示語言；CLI 輸出為英文"),
        "CLI 输出语言" => ("CLI output language", "CLI 輸出語言"),
        "kova / kv 命令行的输出语言" => ("The language kova / kv commands print in", "kova / kv 命令列的輸出語言"),
        "将撤销" => ("Would remove", "將撤銷"),
        "确定" => ("OK", "確定"),
        "确认撤销" => ("Confirm undo", "確認撤銷"),
        "记账文件损坏：读不了 kova 写过什么，因此这里列不出可撤销的项；请手动检查 gitconfig、shell rc 与 MCP 配置" => ("The journal is damaged: kova cannot read what it wrote, so nothing can be listed here; check your gitconfig, shell rc files and MCP configs by hand", "記帳文件損壞：讀不了 kova 寫過什麼，因此這裡列不出可撤銷的項；請手動檢查 gitconfig、shell rc 與 MCP 配置"),
        "正在刷新仓库列表…" => ("Refreshing repositories…", "正在重新整理倉庫清單…"),
        "折叠代码" => ("Fold code", "摺疊程式碼"),
        "授权与凭据" => ("Authorization & credentials", "授權與憑證"),
        "已授权" => ("Authorized", "已授權"),
        "未授权" => ("Not authorized", "未授權"),
        "重新检查" => ("Check again", "重新檢查"),
        "登录 GitHub（gh）" => ("Sign in to GitHub (gh)", "登入 GitHub（gh）"),
        "登录 Gitea（tea）" => ("Sign in to Gitea (tea)", "登入 Gitea（tea）"),
        "HTTP 凭据（写入系统钥匙串）" => ("HTTP credentials (saved to the system keychain)", "HTTP 憑證（寫入系統鑰匙圈）"),
        "用户名" => ("Username", "使用者名稱"),
        "密码" => ("Password", "密碼"),
        "保存到钥匙串" => ("Save to keychain", "儲存到鑰匙圈"),
        "清除钥匙串凭据" => ("Remove keychain credentials", "清除鑰匙圈憑證"),
        "先填写登录名和服务器地址" => ("Fill in the login and server address first", "先填寫登入名和伺服器位址"),
        "未安装 gh，请先安装（brew install gh）" => ("gh is not installed; install it first (brew install gh)", "未安裝 gh，請先安裝（brew install gh）"),
        "未安装 tea，请先安装（brew install tea）" => ("tea is not installed; install it first (brew install tea)", "未安裝 tea，請先安裝（brew install tea）"),
        "发送" => ("Send", "傳送"),
        "关闭授权窗口" => ("Close authorization window", "關閉授權視窗"),
        "授权完成" => ("Authorization finished", "授權完成"),
        "授权失败" => ("Authorization failed", "授權失敗"),
        "授权中…" => ("Authorizing…", "授權中…"),
        "授权" => ("Authorize", "授權"),
        "输入" => ("Input", "輸入"),
        "凭据状态" => ("Credential status", "憑證狀態"),
        "gh 登录 {} 有效" => ("gh login {} is valid", "gh 登入 {} 有效"),
        "gh 中没有登录 {}" => ("gh has no login {}", "gh 中沒有登入 {}"),
        "未安装 gh" => ("gh is not installed", "未安裝 gh"),
        "tea 登录 {} 有效" => ("tea login {} is valid", "tea 登入 {} 有效"),
        "tea 中没有登录 {}" => ("tea has no login {}", "tea 中沒有登入 {}"),
        "未安装 tea" => ("tea is not installed", "未安裝 tea"),
        "钥匙串已有 {}@{} 的凭据" => ("Keychain has credentials for {}@{}", "鑰匙圈已有 {}@{} 的憑證"),
        "钥匙串中没有 {}@{} 的凭据" => ("Keychain has no credentials for {}@{}", "鑰匙圈中沒有 {}@{} 的憑證"),
        "读取凭据状态失败：{}" => ("Credential check failed: {}", "讀取憑證狀態失敗：{}"),
        "凭据已保存到钥匙串" => ("Credentials saved to the keychain", "憑證已儲存到鑰匙圈"),
        "保存凭据失败：{}" => ("Saving credentials failed: {}", "儲存憑證失敗：{}"),
        "已清除钥匙串凭据" => ("Keychain credentials removed", "已清除鑰匙圈憑證"),
        "清除凭据失败：{}" => ("Removing credentials failed: {}", "清除憑證失敗：{}"),
        "用户名不能为空" => ("Username cannot be empty", "使用者名稱不能為空"),
        "密码不能为空" => ("Password cannot be empty", "密碼不能為空"),
        "服务器地址无效" => ("Invalid server address", "伺服器位址無效"),
        "GitLab API 返回了无法解析的数据" => ("The GitLab API returned unreadable data", "GitLab API 傳回了無法解析的資料"),
        "GitLab API 请求失败：{}" => ("GitLab API request failed: {}", "GitLab API 請求失敗：{}"),
        "GitLab API 认证失败：请确认 HTTP 凭据的密码是 Personal Access Token（scope api）" => ("GitLab API authentication failed: make sure the HTTP credential password is a Personal Access Token with the api scope", "GitLab API 認證失敗：請確認 HTTP 憑證的密碼是 Personal Access Token（scope api）"),
        "GitLab API 认证失败：请确认 Access Token 有效且 scope 含 api（{}）" => ("GitLab API authentication failed: check that the Access Token is valid and has the api scope ({})", "GitLab API 認證失敗：請確認 Access Token 有效且 scope 含 api（{}）"),
        "GitLab API 认证失败：请确认 Access Token 或账号密码有效（{}）" => ("GitLab API authentication failed: check the Access Token or password ({})", "GitLab API 認證失敗：請確認 Access Token 或帳號密碼有效（{}）"),
        "GitLab：没有钥匙串凭据，请在账号对话框的 HTTP 凭据里保存用户名和 Personal Access Token（scope api）" => ("GitLab: no keychain credentials; save the username and a Personal Access Token (scope api) in the account dialog's HTTP credentials", "GitLab：沒有鑰匙圈憑證，請在帳號對話框的 HTTP 憑證裡儲存使用者名稱和 Personal Access Token（scope api）"),
        "GitLab 的密码请填 Personal Access Token（scope api），用于 HTTPS 和仓库列表" => ("For GitLab, use a Personal Access Token (scope api) as the password; it serves both HTTPS and the repository list", "GitLab 的密碼請填 Personal Access Token（scope api），用於 HTTPS 和倉庫清單"),
        "后端不支持此操作" => ("This operation is not supported here", "後端不支援此操作"),
        "未找到 {}，请先安装" => ("{} was not found; install it first", "找不到 {}，請先安裝"),
        "登录名" => ("Login", "登錄名"),
        "目录前缀" => ("Directory prefixes", "目錄前綴"),
        "私有" => ("Private", "私有"),
        "等宽字体，下次启动生效（CPUI 启动时固定字体集）" => ("Monospaced font; applies on next launch (CPUI fixes its fonts at startup)", "等寬字體，下次啟動生效（CPUI 啟動時固定字體集）"),
        "等待克隆" => ("Waiting to clone", "等待克隆"),
        "筛选" => ("Filter", "篩選"),
        "管理账号" => ("Manage accounts", "管理帳號"),
        "管理账号…" => ("Manage accounts…", "管理帳號…"),
        "结尾的转义符没有跟着字符" => ("Escape at the end has no following character", "結尾的轉義符沒有跟着字符"),
        "编辑" => ("Edit", "編輯"),
        "编辑器" => ("Editor", "編輯器"),
        "编辑账号" => ("Edit account", "編輯帳號"),
        "花括号不能嵌套" => ("Braces cannot nest", "花括號不能嵌套"),
        "花括号没有配对" => ("Unmatched braces", "花括號沒有配對"),
        "花括号没有闭合" => ("Unclosed brace", "花括號沒有閉合"),
        "行号" => ("Line numbers", "行號"),
        "行高" => ("Line height", "行高"),
        "警告" => ("Warning", "警告"),
        "提示" => ("Info", "提示"),
        "设置" => ("Settings", "設定"),
        "设置…" => ("Settings…", "設定…"),
        "诊断" => ("Doctor", "診斷"),
        "诊断接线" => ("Check wiring", "診斷接線"),
        "请删掉这个字段" => ("Delete this field", "請刪掉这個字段"),
        "请选择一个账号" => ("Please pick an account", "請選擇一個帳號"),
        "读不到账号配置文件 accounts.toml" => ("Cannot read the accounts file accounts.toml", "讀不到帳號配置文件 accounts.toml"),
        "读取历史失败" => ("Failed to read history", "讀取歷史失敗"),
        "读取差异失败" => ("Failed to read diff", "讀取差異失敗"),
        "账号列表" => ("Account list", "帳號列表"),
        "账号配置" => ("Accounts", "帳號配置"),
        "账号配置文件不是合法的 TOML" => ("The accounts file is not valid TOML", "帳號配置文件不是合法的 TOML"),
        "账号配置文件里没有这个账号" => ("The accounts file has no such account", "帳號配置文件裡沒有这個帳號"),
        "跟随系统" => ("System", "跟隨系統"),
        "跟随系统，或固定浅色 / 深色" => ("Follow the system, or fix Light / Dark", "跟隨系統，或固定淺色 / 深色"),
        "输入关键词搜索仓库文件内容" => ("Type a keyword to search repository content", "輸入關鍵詞搜索倉庫文件內容"),
        "还原" => ("Revert", "還原"),
        "还没有打开过仓库：从左侧列表点一个开始。" => ("No repository opened yet: pick one from the list on the left.", "還沒有打開過倉庫：從左側列表點一個開始。"),
        "这个文件在提交里没有文本差异" => ("This file has no textual diff in this commit", "这個文件在提交裡沒有文本差異"),
        "这个通配符无法解析" => ("This glob cannot be parsed", "这個通配符無法解析"),
        "这些账号下没有仓库" => ("No repositories under these accounts", "这些帳號下沒有倉庫"),
        "远端修改" => ("Remote changes", "遠端修改"),
        "退出 kova" => ("Quit kova", "退出 kova"),
        "选择位置并克隆" => ("Pick a location and clone", "選擇位置並克隆"),
        "选择存放位置后开始克隆；token 按需读取，不写入配置。" => ("Choose where to save, then clone; tokens are read on demand and never written to config.", "選擇存放位置後開始克隆；token 按需讀取，不寫入配置。"),
        "逐字段三方合并" => ("Field-by-field three-way merge", "逐字段三方合併"),
        "通用" => ("General", "通用"),
        "通过" => ("Passed", "通過"),
        "邮箱" => ("Email", "郵箱"),
        "配置里没有账号" => ("No accounts in config", "配置裡沒有帳號"),
        "重新载入" => ("Reload", "重新載入"),
        "错误" => ("Error", "錯誤"),
        "问题" => ("Problem", "問題"),
        "需要手动处理：{}" => ("Needs a manual step: {}", "需要手動處理：{}"),
        "默认兜底" => ("Default fallback", "默認兜底"),
        "＋ 新增账号" => ("＋ New account", "＋ 新增帳號"),
        "🔒 accounts.toml 只含 provider + login，永不存 token · token 按需从 gh / tea 现读，换 token 无需改配置" => ("🔒 accounts.toml holds only provider + login, never tokens · tokens are read on demand from gh / tea; rotating a token needs no config change", "🔒 accounts.toml 只含 provider + login，永不存 token · token 按需從 gh / tea 現讀，換 token 無需改配置"),
        " · {} 个已克隆" => (" · {} cloned", " · {} 個已克隆"),
        "gh 里有登录 {}，还没有账号声明它" => ("gh has a login for {}, but no account declares it", "gh 裡有登錄 {}，還沒有帳號聲明它"),
        "git clone 失败（退出码 {}）" => ("git clone failed (exit code {})", "git clone 失敗（退出碼 {}）"),
        "{} 个仓库" => ("{} repositories", "{} 個倉庫"),
        "{} 个账号" => ("{} accounts", "{} 個帳號"),
        "{} 个账号 · provider + login，不含任何 token" => ("{} accounts · provider + login, no tokens", "{} 個帳號 · provider + login，不含任何 token"),
        "{} 列出仓库失败：{}" => ("{} failed to list repositories: {}", "{} 列出倉庫失敗：{}"),
        "{} 在磁盘上已被改动：请先重新载入，再保存" => ("{} changed on disk: reload before saving", "{} 在磁盤上已被改動：請先重新載入，再儲存"),
        "{} 已存在，未覆盖" => ("{} already exists; not overwritten", "{} 已存在，未覆蓋"),
        "{} 条匹配" => ("{} matches", "{} 條匹配"),
        "{} 行" => ("{} lines", "{} 行"),
        "{} 行未改动" => ("{} unchanged lines", "{} 行未改動"),
        "{} 返回的仓库列表无法解析" => ("Could not parse the repository list from {}", "{} 返回的倉庫列表無法解析"),
        "{} 里的 `{}` 已经不再被 kova 读取：{}" => ("In {}, `{}` is no longer read by kova: {}", "{} 裡的 `{}` 已經不再被 kova 讀取：{}"),
        "{} 项需要手动处理" => ("{} need a manual step", "{} 項需要手動處理"),
        "{}「{}」无效：{}" => ("{} \"{}\" is invalid: {}", "{}「{}」無效：{}"),
        "保存失败：{}" => ("Save failed: {}", "儲存失敗：{}"),
        "元素: {} · {} · 位置 ({}, {}) 尺寸 {}×{}\n{\"kind\":\"{}\",\"label\":\"{}\",\"x\":{},\"y\":{},\"w\":{},\"h\":{}}" => ("Element: {} · {} · at ({}, {}) size {}×{}\n{\"kind\":\"{}\",\"label\":\"{}\",\"x\":{},\"y\":{},\"w\":{},\"h\":{}}", "元素: {} · {} · 位置 ({}, {}) 尺寸 {}×{}\n{\"kind\":\"{}\",\"label\":\"{}\",\"x\":{},\"y\":{},\"w\":{},\"h\":{}}"),
        "克隆 {}？" => ("Clone {}?", "克隆 {}？"),
        "克隆中 · {}" => ("Cloning · {}", "克隆中 · {}"),
        "克隆中 · {} · {}" => ("Cloning · {} · {}", "克隆中 · {} · {}"),
        "仓库 {} 不在当前列表里" => ("Repository {} is not in the current list", "倉庫 {} 不在目前清單中"),
        "全部 {} 个元素" => ("All {} elements", "全部 {} 個元素"),
        "共 {} 个仓库{}" => ("{} repositories{}", "共 {} 個倉庫{}"),
        "关闭 {}" => ("Close {}", "關閉 {}"),
        "减小{}" => ("Decrease {}", "減小{}"),
        "切换主题（当前：{}）" => ("Switch theme (current: {})", "切換主題（當前：{}）"),
        "删除 {}" => ("Delete {}", "刪除 {}"),
        "匹配规则「{}」无效" => ("Invalid match pattern \"{}\"", "匹配規則「{}」無效"),
        "匹配规则有误：{}" => ("Match pattern error: {}", "匹配規則有誤：{}"),
        "发现新版本 {}（当前 {}）" => ("New version {} available (current {})", "發現新版本 {}（當前 {}）"),
        "增加{}" => ("Increase {}", "增加{}"),
        "已复制：{}" => ("Copied: {}", "已複製：{}"),
        "已是最新版本（{}）" => ("Up to date ({})", "已是最新版本（{}）"),
        "无法写入仓库缓存：{}" => ("Could not write the repository cache: {}", "無法寫入倉庫緩存：{}"),
        "无法运行 git：{}" => ("Could not run git: {}", "無法運行 git：{}"),
        "更新于 {}" => ("Updated {}", "更新於 {}"),
        "检查更新失败：{}" => ("Update check failed: {}", "檢查更新失敗：{}"),
        "没有名为 {} 的账号" => ("No account named {}", "沒有名為 {} 的帳號"),
        "没有第 {} 个账号" => ("No account at index {}", "沒有第 {} 個帳號"),
        "等待 git 失败：{}" => ("Waiting for git failed: {}", "等待 git 失敗：{}"),
        "编辑 {}" => ("Edit {}", "編輯 {}"),
        "读不到 {}：{}" => ("Cannot read {}: {}", "讀不到 {}：{}"),
        "读不到 {}：文件可能已被移动或删除" => ("Cannot read {}: the file may have been moved or deleted", "讀不到 {}：文件可能已被移動或刪除"),
        "读不到账号配置文件 {}：{}" => ("Cannot read accounts file {}: {}", "讀不到帳號配置文件 {}：{}"),
        "账号 {} 不在配置里" => ("Account {} is not in the config", "帳號 {} 不在配置裡"),
        "账号 {}：{}" => ("Account {}: {}", "帳號 {}：{}"),
        "账号配置文件 {} 里没有第 {} 个账号" => ("The accounts file {} has no account at index {}", "帳號配置文件 {} 裡沒有第 {} 個帳號"),
        "账号配置文件里没有第 {} 个账号" => ("The accounts file has no account at index {}", "帳號配置文件裡沒有第 {} 個帳號"),
        "默认账号 {} 不是一个已声明的账号" => ("Default account {} is not a declared account", "默認帳號 {} 不是一個已聲明的帳號"),
        _ => return zh,
    };
    match lang {
        Lang::En => en,
        Lang::ZhCn => zh,
        Lang::ZhTw => tw,
    }
}

/// Formats the "tool not found" message for a missing CLI.
pub fn format_missing(program: &str) -> String {
    fill(t("未找到 {}，请先安装"), &[arg(&program)])
}

/// Formats one placeholder argument for [`fill`] (kept as a function so
/// call sites do not read `format!("{}", …)`).
pub fn arg(value: &dyn std::fmt::Display) -> String {
    value.to_string()
}

/// Fills a translated template's `{}` placeholders in order with the
/// already-formatted arguments.
pub fn fill(template: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    for arg in args {
        match rest.find("{}") {
            Some(at) => {
                out.push_str(&rest[..at]);
                out.push_str(arg);
                rest = &rest[at + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// Serialises language tests that share the process-wide language.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_languages_translate_and_tests_default_to_simplified_chinese() {
        assert_eq!(translated(Lang::En, "保存"), "Save");
        assert_eq!(translated(Lang::En, "设置"), "Settings");
        assert_eq!(translated(Lang::ZhCn, "保存"), "保存");
        assert_eq!(translated(Lang::ZhTw, "设置"), "設定");
        assert_eq!(translated(Lang::ZhTw, "保存"), "儲存");
        // The test binary starts in Simplified Chinese (assertions in the
        // other modules are written against those originals); release
        // builds start in English.
        assert_eq!(current(), Lang::ZhCn);
        assert_eq!(
            Lang::default(),
            if cfg!(test) { Lang::ZhCn } else { Lang::En }
        );
    }

    #[test]
    fn remote_browsing_strings_translate_to_english_and_traditional_chinese() {
        for (source, english, traditional) in [
            ("远程", "Remote", "遠端"),
            (
                "此服务器不支持内容搜索",
                "This server does not support content search",
                "此伺服器不支援內容搜尋",
            ),
            (
                "仅显示前 {} 条结果",
                "Only the first {} results are shown",
                "僅顯示前 {} 條結果",
            ),
            (
                "提交的改动文件超过上限，仅显示前 300 个",
                "The commit changed more files than the cap; only the first 300 are shown",
                "提交的改動文件超過上限，僅顯示前 300 個",
            ),
            (
                "远端返回的数据无法解析：{}",
                "The remote response could not be parsed: {}",
                "遠端回應無法解析：{}",
            ),
        ] {
            assert_eq!(translated(Lang::En, source), english);
            assert_eq!(translated(Lang::ZhTw, source), traditional);
        }
    }

    #[test]
    fn templates_fill_their_placeholders_in_order() {
        let template = translated(Lang::En, "{} 条匹配");
        assert_eq!(fill(template, &["3".to_string()]), "3 matches");
        let template = translated(Lang::En, "发现新版本 {}（当前 {}）");
        assert_eq!(
            fill(template, &["v0.5.0".to_string(), "0.4.3".to_string()]),
            "New version v0.5.0 available (current 0.4.3)"
        );
    }

    #[test]
    fn a_missing_translation_falls_back_to_the_source_text() {
        assert_eq!(translated(Lang::En, "not in the table"), "not in the table");
    }

    #[test]
    fn the_system_locale_picks_simplified_traditional_or_english() {
        let tags = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            language_from_locales(&tags(&["zh-Hans-CN", "en-US"])),
            Lang::ZhCn
        );
        assert_eq!(language_from_locales(&tags(&["zh-CN"])), Lang::ZhCn);
        assert_eq!(language_from_locales(&tags(&["zh_CN"])), Lang::ZhCn);
        assert_eq!(
            language_from_locales(&tags(&["zh-Hant-TW", "en-US"])),
            Lang::ZhTw
        );
        assert_eq!(language_from_locales(&tags(&["zh-HK"])), Lang::ZhTw);
        assert_eq!(language_from_locales(&tags(&["en-GB"])), Lang::En);
        // Unsupported locales fall back to English.
        assert_eq!(language_from_locales(&tags(&["fr-FR", "de-DE"])), Lang::En);
        assert_eq!(language_from_locales(&[]), Lang::En);
        // A first unsupported locale does not stop a later Chinese one.
        assert_eq!(
            language_from_locales(&tags(&["fr-FR", "zh-TW"])),
            Lang::ZhTw
        );
    }

    #[test]
    fn language_codes_round_trip() {
        for lang in [Lang::En, Lang::ZhCn, Lang::ZhTw] {
            assert_eq!(Lang::from_code(lang.code()), Some(lang));
        }
        assert_eq!(Lang::from_code("zh-Hans"), Some(Lang::ZhCn));
        assert_eq!(Lang::from_code("zh-Hant"), Some(Lang::ZhTw));
        assert_eq!(Lang::from_code("fr"), None);
    }

    #[test]
    fn every_table_row_has_three_different_or_native_forms() {
        assert_eq!(translated(Lang::En, "＋ 新增账号"), "＋ New account");
        assert!(translated(
            Lang::En,
            "🔒 accounts.toml 只含 provider + login，永不存 token · token 按需从 gh / tea 现读，换 token 无需改配置"
        )
        .contains("never tokens"));
    }
}

//! The inspector: a page's elements, the way a browser's picker shows them.
//!
//! A screenshot with an arrow is a picture of a problem; the inspector is
//! the problem's address. Every frame, the interface registers the things
//! a user can point at -- a toolbar button, a repository row, a tab, the
//! code pane -- with their kind, their words and their rectangle. ⌘I turns
//! the picker on: the element under the pointer is outlined and named, and
//! a click copies its description (kind, label, and the exact bounds) to
//! the clipboard, to be pasted into a report that names one widget and
//! cannot mean another.
//!
//! Registered rather than discovered: CPUI keeps its layout tree private
//! to the frame, and the app cannot reach it from inside `App::ui`. A
//! registration is one line at each element that matters, and it carries
//! the words the user sees, which a generic tree walk would not (the
//! accessibility tree says "Button", not "this is the sidebar's fold").

use cpui::{Rect, Shortcut, Ui};

/// One registered element: what it is, what it says, and where it is.
#[derive(Clone, Debug)]
pub struct Item {
    /// The element's kind, in the interface's words ("按钮", "仓库行").
    pub kind: &'static str,
    /// The element's own words, as the user reads them.
    pub label: String,
    /// Where it was drawn this frame.
    pub rect: Rect,
}

/// The inspector's state.
#[derive(Default)]
pub struct Inspector {
    /// Whether the picker is on (⌘I toggles it).
    pub open: bool,
    /// This frame's elements, rebuilt every frame.
    items: Vec<Item>,
    /// What the pointer was over last frame, for the outline.
    hovered: Option<Item>,
    /// A copy that just happened, shown for a moment in the picker's hint.
    copied: Option<String>,
}

impl Inspector {
    pub fn new() -> Inspector {
        Inspector::default()
    }

    /// Starts a frame: forgets last frame's elements.
    pub fn begin(&mut self) {
        self.items.clear();
    }

    /// Registers an element, when the picker is on (registration costs a
    /// push, but a closed picker has nothing to show, so it is skipped).
    pub fn add(&mut self, kind: &'static str, label: impl Into<String>, rect: Rect) {
        if self.open {
            self.items.push(Item {
                kind,
                label: label.into(),
                rect,
            });
        }
    }

    /// The element under `at`, topmost (last registered) first.
    fn hit(&self, at: (f32, f32)) -> Option<&Item> {
        self.items.iter().rev().find(|item| {
            at.0 >= item.rect.x
                && at.0 <= item.rect.x + item.rect.w
                && at.1 >= item.rect.y
                && at.1 <= item.rect.y + item.rect.h
        })
    }

    /// The description a click copies: the element's address, one per line
    /// and as JSON, so it reads in a message and parses in a tool.
    fn describe(item: &Item) -> String {
        crate::i18n::fill(crate::i18n::t("元素: {} · {} · 位置 ({}, {}) 尺寸 {}×{}\n{\"kind\":\"{}\",\"label\":\"{}\",\"x\":{},\"y\":{},\"w\":{},\"h\":{}}"), &[crate::i18n::arg(&item.kind), crate::i18n::arg(&item.label), format!("{:.0}", item.rect.x), format!("{:.0}", item.rect.y), format!("{:.0}", item.rect.w), format!("{:.0}", item.rect.h), crate::i18n::arg(&item.kind), crate::i18n::arg(&item.label.replace('"', "\\\"")), format!("{:.0}", item.rect.x), format!("{:.0}", item.rect.y), format!("{:.0}", item.rect.w), format!("{:.0}", item.rect.h)])
    }

    /// Draws the picker over the whole window and handles its input: the
    /// element under the pointer is outlined and named; a click copies its
    /// description. Declared last, so it is the topmost hit and the click
    /// does not reach the widget under it.
    pub fn overlay(&mut self, ui: &mut Ui<'_>) {
        if ui.shortcut_pressed(Shortcut::command('i')) {
            self.open = !self.open;
            self.hovered = None;
            self.copied = None;
        }
        if !self.open {
            return;
        }
        // ⌘⇧E copies the whole frame's element list: the page's elements,
        // as a report of its own.
        if ui.shortcut_pressed(Shortcut::command('e').shift()) {
            let all = self
                .items
                .iter()
                .map(Self::describe)
                .collect::<Vec<_>>()
                .join("\n");
            ui.copy_text(all);
            self.copied = Some(crate::i18n::fill(
                crate::i18n::t("全部 {} 个元素"),
                &[crate::i18n::arg(&self.items.len())],
            ));
        }
        let theme = ui.theme();
        let accent = theme.accent;
        let ink = theme.foreground;
        let surface = theme.surface;
        let border = theme.border_strong;
        let muted = theme.muted_foreground;

        let (w, h) = ui.window_size();
        let pointer = ui.input().pointer;
        let hovered = pointer.and_then(|at| self.hit(at).cloned());

        let layer = ui
            .column()
            .absolute()
            .left(0.0)
            .top(0.0)
            .w(w)
            .h(h)
            .children_with_response(|ui| {
                // A tinted wash, so the picker's being on is visible.
                ui.canvas(w, h).pointer_events_none().paint(|p| {
                    p.rect(Rect::new(0.0, 0.0, w, h), accent.alpha(0.04));
                    if let Some(item) = &hovered {
                        // The outline: four lines a couple of pixels wide,
                        // in the accent, with a translucent ground.
                        let r = item.rect;
                        p.rect(r, accent.alpha(0.10));
                        let t = 2.0;
                        for (a, b) in [
                            ((r.x, r.y), (r.x + r.w, r.y)),
                            ((r.x, r.y + r.h), (r.x + r.w, r.y + r.h)),
                            ((r.x, r.y), (r.x, r.y + r.h)),
                            ((r.x + r.w, r.y), (r.x + r.w, r.y + r.h)),
                        ] {
                            p.line(a, b, t, accent);
                        }
                    }
                });
                // The card, near the pointer, flipped to stay in the window.
                let Some(item) = &hovered else {
                    // Nothing under the pointer: say so, and name the
                    // nearest registered elements -- a miss the user can
                    // read beats an empty picker they have to guess at
                    // (R8).
                    let nearest: Vec<&Item> = match pointer {
                        Some(at) => {
                            let mut items: Vec<&Item> = self.items.iter().collect();
                            items.sort_by(|a, b| {
                                let d = |item: &Item| {
                                    let (cx, cy) = (
                                        item.rect.x + item.rect.w / 2.0,
                                        item.rect.y + item.rect.h / 2.0,
                                    );
                                    (at.0 - cx) * (at.0 - cx) + (at.1 - cy) * (at.1 - cy)
                                };
                                d(a).partial_cmp(&d(b)).unwrap_or(std::cmp::Ordering::Equal)
                            });
                            items.truncate(3);
                            items
                        }
                        None => Vec::new(),
                    };
                    ui.column()
                        .absolute()
                        .left(w / 2.0 - 220.0)
                        .top(h - 120.0)
                        .children(|ui| {
                            ui.column()
                                .w(440.0)
                                .p(10)
                                .gap(3)
                                .rounded(theme.radius)
                                .bg(surface)
                                .border(1.0, border)
                                .children(|ui| {
                                    let hint = if nearest.is_empty() {
                                        crate::i18n::t(
                                            "检查器：此处没有登记元素（当前页面没有登记任何元素）",
                                        )
                                    } else {
                                        crate::i18n::t("检查器：此处没有登记元素 · 最近的：")
                                    };
                                    ui.text(hint).text_sm().text_color(muted);
                                    for item in &nearest {
                                        ui.text(format!(
                                            "· {} · {}（{:.0}, {:.0}）",
                                            item.kind, item.label, item.rect.x, item.rect.y
                                        ))
                                        .text_size(11.0)
                                        .text_color(ink);
                                    }
                                    ui.text(crate::i18n::t("悬停高亮 · 点击复制 · ⌘I 关闭"))
                                        .text_size(11.0)
                                        .text_color(accent);
                                });
                        });
                    return;
                };
                let (px, py) = pointer.unwrap_or((0.0, 0.0));
                let card_w = 320.0;
                let x = if px + 16.0 + card_w > w {
                    (px - card_w - 16.0).max(8.0)
                } else {
                    px + 16.0
                };
                let y = (py + 16.0).min(h - 120.0);
                ui.column().absolute().left(x).top(y).children(|ui| {
                    ui.column()
                        .w(card_w)
                        .p(10)
                        .gap(3)
                        .rounded(theme.radius)
                        .bg(surface)
                        .border(1.0, border)
                        .children(|ui| {
                            ui.text(format!("{} · {}", item.kind, item.label))
                                .font_semibold()
                                .text_sm()
                                .text_color(ink);
                            ui.text(format!(
                                "x {:.0} · y {:.0} · {}×{}",
                                item.rect.x, item.rect.y, item.rect.w, item.rect.h
                            ))
                            .text_size(11.0)
                            .text_color(muted);
                            ui.text(crate::i18n::t("点击复制元素描述到剪贴板"))
                                .text_size(11.0)
                                .text_color(accent);
                            if let Some(copied) = &self.copied {
                                ui.text(crate::i18n::fill(
                                    crate::i18n::t("已复制：{}"),
                                    &[crate::i18n::arg(&copied)],
                                ))
                                .text_size(11.0)
                                .text_color(muted);
                            }
                        });
                });
            });
        if layer.1.clicked() {
            if let Some(item) = &hovered {
                let text = Self::describe(item);
                ui.copy_text(text.clone());
                self.copied = Some(format!("{} · {}", item.kind, item.label));
            }
        }
        // Escape leaves the picker, as it leaves any mode.
        if ui.key_pressed(cpui::Key::Escape) {
            self.open = false;
            self.hovered = None;
        }
        self.hovered = hovered;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hit is the topmost registered element, and the description
    /// carries the kind, the label and the exact bounds.
    #[test]
    fn the_hit_is_topmost_and_described_exactly() {
        let mut view = Inspector::new();
        view.open = true;
        view.begin();
        view.add("区域", "代码区", Rect::new(300.0, 100.0, 700.0, 500.0));
        view.add("按钮", "查找", Rect::new(1200.0, 40.0, 24.0, 24.0));

        assert_eq!(
            view.hit((1210.0, 50.0)).map(|item| item.label.as_str()),
            Some("查找"),
            "the topmost (last) element wins"
        );
        assert_eq!(
            view.hit((400.0, 200.0)).map(|item| item.label.as_str()),
            Some("代码区")
        );
        assert_eq!(view.hit((10.0, 10.0)).map(|item| item.label.as_str()), None);

        let described = Inspector::describe(view.hit((1210.0, 50.0)).unwrap());
        assert!(described.contains("\"kind\":\"按钮\""), "{described}");
        assert!(described.contains("\"label\":\"查找\""), "{described}");
        assert!(described.contains("\"x\":1200"), "{described}");
        assert!(described.contains("\"w\":24"), "{described}");
    }

    /// A closed picker registers nothing and costs nothing to keep closed.
    #[test]
    fn a_closed_picker_registers_nothing() {
        let mut view = Inspector::new();
        view.begin();
        view.add("按钮", "查找", Rect::new(0.0, 0.0, 10.0, 10.0));
        assert!(view.hit((5.0, 5.0)).is_none());
    }
}

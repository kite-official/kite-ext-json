//! Literal search over the displayed document. Offsets are UTF-8 bytes,
//! shared with the editor and the read-only filter preview.
use cpui::{IconName, Key, Shortcut, Ui};

#[derive(Default)]
pub(crate) struct Find {
    pub requested: bool,
    pub open: bool,
    pub query: String,
    pub hits: Vec<usize>,
    pub current: usize,
    origin: usize,
}

impl Find {
    fn refresh(&mut self, document: &str) {
        self.hits.clear();
        self.current = 0;
        if self.query.is_empty() {
            return;
        }
        // ASCII case folding preserves byte offsets, including around CJK text.
        let needle = self.query.to_ascii_lowercase();
        self.hits.extend(
            document
                .to_ascii_lowercase()
                .match_indices(&needle)
                .map(|(start, _)| start),
        );
        let next = self.hits.partition_point(|&hit| hit < self.origin);
        if next < self.hits.len() {
            self.current = next;
        }
    }

    pub fn close(&mut self) {
        self.requested = false;
        self.open = false;
        self.hits.clear();
        self.current = 0;
    }

    /// Returns the byte offset to reveal only when the user searches or steps.
    /// Ordinary repaints must leave wheel scrolling alone.
    pub fn bar(
        &mut self,
        ui: &mut Ui<'_>,
        document: &str,
        selection: Option<(usize, usize)>,
        cursor: usize,
    ) -> Option<usize> {
        let opening = std::mem::take(&mut self.requested)
            || ui.shortcut_pressed(Shortcut::command('f'))
            || ui.shortcut_pressed(Shortcut::new('f').ctrl());
        if opening {
            self.origin = selection.map_or(cursor, |s| s.0);
            if !self.open
                && let Some((start, end)) = selection
                && let Some(selected) = document.get(start..end)
                && !selected.contains(['\n', '\r'])
            {
                self.query = selected.to_owned();
            }
            self.open = true;
        }
        if !self.open {
            return None;
        }
        if ui.take_key(Key::Escape) {
            self.close();
            return None;
        }
        let enter = ui.take_key(Key::Enter);
        let mut previous = enter && ui.input().shift || ui.take_key(Key::Up);
        let mut next = enter && !ui.input().shift || ui.take_key(Key::Down);
        let mut reveal = opening;
        let mut close = false;
        ui.row()
            .w_fill()
            .h(40.0)
            .items_center()
            .px(6.0)
            .gap(5.0)
            .children(|ui| {
                let accent = ui.theme().accent;
                ui.icon(IconName::Search).size(16.0).text_color(accent);
                let input = ui
                    .text_input(&mut self.query)
                    .placeholder("在当前内容中查找")
                    .w_fill()
                    .response();
                if opening || !input.focused() {
                    ui.focus(&input);
                }
                if opening {
                    ui.select_text(&input, 0..self.query.len());
                }
                if opening || input.changed() {
                    self.refresh(document);
                    reveal = true;
                }
                let empty = self.hits.is_empty();
                let count = if self.query.is_empty() {
                    String::new()
                } else if empty {
                    "无匹配".to_owned()
                } else {
                    format!("{} / {}", self.current + 1, self.hits.len())
                };
                ui.text(count).text_size(12.0).muted();
                previous |= ui
                    .button("")
                    .icon(IconName::ChevronUp)
                    .ghost()
                    .disabled(empty)
                    .tooltip("上一个 · Shift + Enter")
                    .clicked();
                next |= ui
                    .button("")
                    .icon(IconName::ChevronDown)
                    .ghost()
                    .disabled(empty)
                    .tooltip("下一个 · Enter")
                    .clicked();
                close = ui
                    .button("")
                    .icon(IconName::Close)
                    .ghost()
                    .tooltip("关闭查找 · Esc")
                    .clicked();
            });
        if close {
            self.close();
            ui.request_repaint();
            return None;
        }
        let count = self.hits.len();
        if (previous || next) && count != 0 {
            let step = if previous { count - 1 } else { 1 };
            self.current = (self.current + step) % count;
            reveal = true;
            ui.request_repaint();
        }
        if reveal {
            self.hits.get(self.current).copied()
        } else {
            None
        }
    }
}

use super::lists::{search_box, tool_button};
use super::*;
use std::io::{self, Read, Seek, SeekFrom};

const PREVIEW_LINES: usize = 25;
const FILES: [&str; 2] = ["launcher.log", "mihomo.log"];

#[derive(Default)]
struct Snapshot {
    text: String,
    more: bool,
    shown: usize,
}

// For the unfiltered preview read complete lines from the end without imposing
// an arbitrary line length. Filtering and expanding inspect the entire history.
fn read_log(path: &Path, expanded: bool, query: &str) -> io::Result<Snapshot> {
    let mut file = fs::File::open(path)?;
    let end = file.metadata()?.len();
    let mut start = if expanded || !query.is_empty() {
        0
    } else {
        end
    };
    let mut breaks = 0;
    let mut block = [0; 8192];
    while start > 0 && breaks <= PREVIEW_LINES {
        let n = start.min(block.len() as u64) as usize;
        start -= n as u64;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut block[..n])?;
        breaks += block[..n].iter().filter(|&&b| b == b'\n').count();
    }
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(end - start).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(snapshot(text.lines().rev(), expanded, query))
}

fn snapshot<'a>(lines: impl Iterator<Item = &'a str>, expanded: bool, query: &str) -> Snapshot {
    let mut lines = lines.filter(|line| query.is_empty() || line.to_lowercase().contains(query));
    let limit = if expanded { usize::MAX } else { PREVIEW_LINES };
    let mut text = String::new();
    let mut shown = 0;
    for line in lines.by_ref().take(limit) {
        if shown > 0 {
            text.push('\n');
        }
        text.push_str(line);
        shown += 1;
    }
    Snapshot {
        text,
        shown,
        more: lines.next().is_some(),
    }
}

struct Panel {
    input: Entity<TextareaState>,
    expanded: bool,
    more: bool,
    shown: usize,
    stamp: Option<(u64, std::time::SystemTime)>,
    pending: bool,
    error: bool,
}

impl Panel {
    fn reading(&self, cx: &App) -> bool {
        let state = self.input.read(cx);
        !state.selected_range().is_empty() || state.scroll_offset() != point(px(0.), px(0.))
    }

    fn reset(&mut self, cx: &mut Context<Main>) {
        self.stamp = None;
        self.input.update(cx, |state, cx| {
            state.set_selected_range(0..0, cx);
            state.set_scroll_offset(point(px(0.), px(0.)), cx);
        });
    }
}

pub(super) struct Journal {
    panels: [Panel; 2],
    fallback: VecDeque<String>,
    search: Entity<InputState>,
    query: String,
    maximized: Option<usize>,
}

impl Journal {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Main>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Найти в журнале"));
        cx.subscribe_in(
            &search,
            window,
            |this, search, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let query = search.read(cx).value().trim().to_lowercase();
                if query == this.journal.query {
                    return;
                }
                this.journal.query = query;
                for panel in &mut this.journal.panels {
                    panel.reset(cx);
                }
                this.journal.refresh(&this.root, window, cx);
                cx.notify();
            },
        )
        .detach();
        Self {
            search,
            query: String::new(),
            maximized: None,
            panels: std::array::from_fn(|_| Panel {
                input: cx.new(|cx| TextareaState::new(window, cx).soft_wrap(false)),
                expanded: false,
                more: false,
                shown: 0,
                stamp: None,
                pending: false,
                error: false,
            }),
            fallback: VecDeque::new(),
        }
    }

    pub(super) fn record(&mut self, line: String) {
        if self.fallback.len() == 300 {
            self.fallback.pop_front();
        }
        self.fallback.push_back(line);
    }

    pub(super) fn refresh(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Main>) {
        for (i, file) in FILES.iter().enumerate() {
            let path = root.join("data/logs").join(file);
            let panel = &mut self.panels[i];
            if panel.pending || (panel.stamp.is_some() && panel.reading(cx)) {
                continue;
            }
            let stamp = fs::metadata(&path)
                .ok()
                .and_then(|m| Some((m.len(), m.modified().ok()?)));
            if stamp.is_some() && stamp == panel.stamp {
                continue;
            }
            let expanded = panel.expanded;
            let query = self.query.clone();
            panel.pending = true;
            cx.spawn_in(window, async move |this, cx| {
                let (result, query) = cx
                    .background_executor()
                    .spawn(async move {
                        let result = read_log(&path, expanded, &query);
                        (result, query)
                    })
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let panel = &mut this.journal.panels[i];
                    panel.pending = false;
                    // Coalesce rapid search edits; never display results for an older query.
                    if panel.expanded != expanded || query != this.journal.query {
                        this.journal.refresh(&this.root, window, cx);
                        return;
                    }
                    if panel.stamp.is_some() && panel.reading(cx) {
                        return;
                    }
                    panel.error = result
                        .as_ref()
                        .is_err_and(|e| e.kind() != io::ErrorKind::NotFound);
                    panel.stamp = if panel.error { None } else { stamp };
                    let snapshot = result.unwrap_or_else(|_| {
                        if i == 0 {
                            snapshot(
                                this.journal.fallback.iter().rev().map(String::as_str),
                                expanded,
                                &query,
                            )
                        } else {
                            Snapshot::default()
                        }
                    });
                    panel.more = snapshot.more;
                    panel.shown = snapshot.shown;
                    if panel.input.read(cx).text() != snapshot.text.as_str() {
                        panel
                            .input
                            .update(cx, |state, cx| state.set_value(snapshot.text, window, cx));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

impl Main {
    fn log_panel(
        &self,
        i: usize,
        title: &'static str,
        glyph: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel = &self.journal.panels[i];
        let accent = self.accent();
        let empty = panel.shown == 0;
        let expanded = panel.expanded;
        let max = self.journal.maximized == Some(i);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px(px(16.))
            .py(px(11.))
            .child(icon(glyph, 19., accent))
            .child(text(title, 16., TEXT).font_weight(FontWeight::MEDIUM))
            .child(
                text(panel.shown.to_string(), 11., MUTED)
                    .font_family(MONO)
                    .px_1()
                    .rounded(px(5.))
                    .bg(c(MUTED).opacity(0.10)),
            )
            .child(div().flex_1())
            .when(expanded || panel.more, |s| {
                s.child(
                    button(
                        ("expand-log", i),
                        if expanded {
                            "Свернуть"
                        } else {
                            "Показать всё"
                        },
                        false,
                        true,
                        accent,
                    )
                    .h(px(32.))
                    .px_3()
                    .gap_2()
                    .text_size(px(13.))
                    .child(icon(
                        if expanded {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        15.,
                        c(TEXT),
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let panel = &mut this.journal.panels[i];
                        panel.expanded = !panel.expanded;
                        panel.reset(cx);
                        this.journal.refresh(&this.root, window, cx);
                        cx.notify();
                    })),
                )
            })
            .child(
                why(
                    tool_button(("copy-log", i), "copy", "", !empty, accent)
                        .px_0()
                        .size(px(32.)),
                    Some("Скопировать показанные строки"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = this.journal.panels[i].input.read(cx).value();
                    if !value.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
                        this.toast("Строки скопированы", OK);
                        cx.notify();
                    }
                })),
            )
            .child(
                why(
                    tool_button(
                        ("maximize-log", i),
                        if max { "shrink" } else { "expand" },
                        "",
                        true,
                        accent,
                    )
                    .size(px(32.))
                    .px_0(),
                    Some(if max {
                        "Вернуть обе области"
                    } else {
                        "Увеличить область журнала"
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.journal.maximized = if max { None } else { Some(i) };
                    cx.notify();
                })),
            );
        let body = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(c(BACKGROUND).opacity(0.65))
            .border_t_1()
            .border_color(c(BORDER))
            .px(px(6.))
            .when(empty, |s| {
                s.child(
                    text(
                        if panel.error {
                            "Не удалось прочитать журнал"
                        } else if panel.pending {
                            "Загрузка…"
                        } else if !self.journal.query.is_empty() {
                            "Нет совпадений"
                        } else {
                            "Записей пока нет"
                        },
                        14.,
                        MUTED,
                    )
                    .p_3(),
                )
            })
            .when(!empty, |s| {
                s.child(
                    Textarea::new(&panel.input)
                        .aria_label(title)
                        .readonly(true)
                        .appearance(false)
                        .bordered(false)
                        .h(relative(1.))
                        .w_full()
                        .font_family(MONO)
                        .text_size(px(13.))
                        .line_height(px(23.))
                        .text_color(c(TEXT)),
                )
            });
        card()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .p_0()
            .gap_0()
            .child(header)
            .child(body)
    }

    pub(super) fn journal_page(&self, cx: &mut Context<Self>) -> Div {
        let root = self.root.clone();
        let accent = self.accent();
        let back = div()
            .id("journal-back")
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .child(icon("chevron-left", 15., c(MUTED)))
            .child(text("Настройки", 13., MUTED))
            .on_click(cx.listener(|this, _, _, cx| {
                this.page = Page::Settings;
                cx.notify();
            }));
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(27.))
            .py(px(20.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().flex().flex_col().gap_1().child(back).child(
                            text("Журнал событий", 25., TEXT).font_weight(FontWeight::MEDIUM),
                        ),
                    )
                    .child(
                        div()
                            .w(px(236.))
                            .child(search_box(&self.journal.search, "Найти в журнале")),
                    )
                    .child(
                        tool_button("logs", "folder-open", "Папка логов", true, accent).on_click(
                            move |_, _, _| {
                                let path = root.join("data/logs");
                                let _ = fs::create_dir_all(&path);
                                platform::open(&path);
                            },
                        ),
                    ),
            )
            .when(self.journal.maximized != Some(1), |s| {
                s.child(self.log_panel(0, "События приложения", "activity", cx))
            })
            .when(self.journal.maximized != Some(0), |s| {
                s.child(self.log_panel(1, "Подробный лог mihomo", "terminal", cx))
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(icon("info", 16., c(MUTED)))
                    .child(text(
                        "Новые записи сверху. Логи могут содержать домены и IP.",
                        13.,
                        MUTED,
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{fs, read_log};

    #[test]
    fn preview_and_history_keep_newest_first_and_complete_utf8_lines() {
        let path = std::env::temp_dir().join(format!("warp-log-test-{}.txt", std::process::id()));
        let mut lines: Vec<String> = (1..=90).map(|i| format!("строка {i}")).collect();
        lines[65] = "ю".repeat(30000);
        for ending in ["", "\r\n"] {
            fs::write(&path, format!("{}{ending}", lines.join("\r\n"))).unwrap();
            let latest = read_log(&path, false, "").unwrap();
            assert!(latest.more);
            assert_eq!(
                latest.text.lines().collect::<Vec<_>>(),
                lines.iter().rev().take(25).collect::<Vec<_>>()
            );
            let full = read_log(&path, true, "").unwrap();
            assert_eq!(full.text.lines().count(), 90);
            assert!(full.text.starts_with("строка 90\n"));
            assert!(full.text.ends_with("\nстрока 1"));
            let filtered = read_log(&path, false, "строка 12").unwrap();
            assert_eq!(filtered.text, "строка 12");
            assert!(!filtered.more);
        }
        fs::write(&path, lines[..25].join("\n")).unwrap();
        assert!(!read_log(&path, false, "").unwrap().more);
        fs::remove_file(path).unwrap();
    }
}

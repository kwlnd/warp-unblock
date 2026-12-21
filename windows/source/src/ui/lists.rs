use super::*;

pub(super) struct ListTools {
    pub(super) original: [String; 3],
    search: Entity<InputState>,
    cursor: usize,
}

impl ListTools {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Main>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Найти домен"));
        cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.find_domain(0, window, cx),
                InputEvent::PressEnter { shift, .. } => {
                    this.find_domain(if *shift { -1 } else { 1 }, window, cx)
                }
                _ => {}
            },
        )
        .detach();
        Self {
            original: Default::default(),
            search,
            cursor: 0,
        }
    }
}

fn matches(value: &str, query: &str) -> Vec<usize> {
    if query.is_empty() {
        return vec![];
    }
    // Domain names are ASCII. Avoid lowercasing Unicode comments since byte
    // positions must stay identical to those in the editor.
    value
        .to_ascii_lowercase()
        .match_indices(&query.to_ascii_lowercase())
        .map(|(i, _)| i)
        .collect()
}

fn sorted_domains(value: &str) -> String {
    let mut lines: Vec<_> = value.lines().collect();
    // Sort only contiguous blocks, keeping comment and section boundaries.
    for block in
        lines.split_mut(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
    {
        block.sort_by_cached_key(|line| line.trim().to_ascii_lowercase());
    }
    let mut result = lines.join("\n");
    if value.ends_with('\n') {
        result.push('\n')
    }
    result
}

pub(super) fn tool_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: &'static str,
    enabled: bool,
    accent: Hsla,
) -> Stateful<Div> {
    button(id, "", false, enabled, accent)
        .gap_2()
        .px(px(12.))
        .flex_none()
        .child(icon(glyph, 16., c(if enabled { TEXT } else { MUTED })))
        .when(!label.is_empty(), |s| s.child(label))
}

pub(super) fn search_box(state: &Entity<InputState>, label: &'static str) -> Input {
    Input::new(state)
        .aria_label(label)
        .prefix(icon("search", 16., c(MUTED)))
        .cleanable(true)
        .min_h(px(36.))
        .w_full()
        .text_size(px(14.))
        .rounded(px(10.))
        .bg(c(BACKGROUND).opacity(0.65))
        .border_color(c(BORDER))
}

impl Main {
    fn find_domain(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editors) = &self.lists else { return };
        let editor = &editors[self.list_tab];
        let query = self.list_tools.search.read(cx).value();
        let indices = matches(&editor.read(cx).value(), &query);
        let cursor = &mut self.list_tools.cursor;
        *cursor = if step == 0 || indices.is_empty() {
            0
        } else {
            (*cursor as isize + step).rem_euclid(indices.len() as isize) as usize
        };
        let range = indices
            .get(*cursor)
            .map(|p| *p..*p + query.len())
            .unwrap_or(0..0);
        let focus = self.list_tools.search.read(cx).focus_handle(cx);
        editor.update(cx, |state, cx| {
            state.set_selection_focus(Some(focus), cx);
            state.set_selected_range(range, cx);
            if step != 0 {
                state.focus(window, cx);
            }
        });
        cx.notify();
    }

    pub(super) fn lists_page(&self, cx: &mut Context<Self>) -> Div {
        let accent = self.accent();
        let locked = self.busy || self.running || self.locked();
        let index = self.list_tab;
        let mut page = div()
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
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                text("Списки доменов", 26., TEXT).font_weight(FontWeight::MEDIUM),
                            )
                            .child(text(
                                "Выберите, как приложение будет открывать сайты.",
                                14.,
                                MUTED,
                            )),
                    )
                    .child(
                        tool_button(
                            "list-paste",
                            "clipboard",
                            "Вставить список",
                            !locked,
                            accent,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if locked {
                                    return;
                                }
                                let Some(value) = cx
                                    .read_from_clipboard()
                                    .and_then(|item| item.text())
                                    .filter(|s| !s.trim().is_empty())
                                else {
                                    this.toast("В буфере обмена нет текста", WARN);
                                    return;
                                };
                                if let Some(editors) = &this.lists {
                                    editors[index].update(cx, |input, cx| {
                                        let original = input.value();
                                        let joined = if original.trim().is_empty() {
                                            value.trim().to_owned()
                                        } else {
                                            format!("{}\n{}", original.trim_end(), value.trim())
                                        };
                                        input.replace_all(joined, window, cx);
                                    });
                                    this.list_message.clear();
                                    cx.notify();
                                }
                            },
                        )),
                    ),
            );
        let Some(editors) = &self.lists else {
            return page.child(text(
                if self.list_message.is_empty() {
                    "Загрузка…".to_string()
                } else {
                    self.list_message.clone()
                },
                14.,
                MUTED,
            ));
        };
        let mut tabs = div()
            .flex()
            .gap_1()
            .p(px(3.))
            .rounded(px(12.))
            .bg(c(SIDEBAR))
            .border_1()
            .border_color(c(BORDER));
        let mut changed = false;
        for (i, title) in features::LIST_TITLES.iter().enumerate() {
            let active = i == index;
            let input = editors[i].read(cx);
            changed |= input.text() != self.list_tools.original[i].as_str();
            let count = input
                .value()
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                .count();
            let glyph = ["globe", "arrow-right-left", "lock-keyhole"][i];
            tabs = tabs.child(
                div()
                    .id(("list-tab", i))
                    .px(px(11.))
                    .h(px(35.))
                    .flex()
                    .gap_2()
                    .items_center()
                    .rounded(px(9.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(if active { TEXT } else { MUTED }))
                    .when(active, |s| s.bg(c(SURFACE_HOVER)))
                    .soft_hover(9.)
                    .child(icon(glyph, 16., c(if active { TEXT } else { MUTED })))
                    .child(*title)
                    .child(
                        text(count.to_string(), 11., if active { ACCENT } else { MUTED })
                            .font_family(MONO)
                            .px_1()
                            .rounded(px(5.))
                            .bg(c(if active { ACCENT } else { MUTED }).opacity(0.10)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.list_tab = i;
                        this.list_tools.cursor = 0;
                        this.list_tools
                            .search
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        cx.notify();
                    })),
            );
        }
        let current = editors[index].read(cx);
        let value = current.value();
        let lines = value.split('\n').count();
        let query = self.list_tools.search.read(cx).value();
        let count = matches(&value, &query).len();
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .px(px(16.))
            .py(px(12.))
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(280.))
                    .child(search_box(&self.list_tools.search, "Найти домен")),
            )
            .when(!query.is_empty(), |s| {
                s.child(text(
                    if count > 0 {
                        format!("{} / {}", (self.list_tools.cursor + 1).min(count), count)
                    } else {
                        "Не найдено".into()
                    },
                    12.,
                    MUTED,
                ))
            });
        if count > 0 {
            for (step, glyph, hint) in [(-1, "chevron-up", "Назад"), (1, "chevron-down", "Далее")]
            {
                bar = bar.child(
                    why(
                        tool_button(glyph, glyph, "", true, accent)
                            .px_0()
                            .size(px(32.)),
                        Some(hint),
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.find_domain(step, window, cx)),
                    ),
                );
            }
        }
        bar =
            bar.child(div().flex_auto())
                .child(
                    tool_button("sort-list", "arrow-up-down", "Сортировать", !locked, accent)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if locked {
                                return;
                            }
                            if let Some(editors) = &this.lists {
                                editors[index].update(cx, |input, cx| {
                                    let sorted = sorted_domains(&input.value());
                                    input.replace_all(sorted, window, cx);
                                });
                                this.list_message.clear();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    why(
                        tool_button("copy-list", "copy", "", true, accent)
                            .size(px(36.))
                            .px_0(),
                        Some("Скопировать список"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editors) = &this.lists {
                            let text = editors[index].read(cx).value();
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                            this.toast("Список скопирован", OK);
                            cx.notify();
                        }
                    })),
                );
        let line_height = current.line_height().unwrap_or(px(26.));
        let offset = current.scroll_offset().y;
        let first = ((-offset.as_f32() / line_height.as_f32().max(1.))
            .floor()
            .max(0.)) as usize;
        let numbers = (first + 1..=lines.min(first + 100))
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let gutter = div()
            .w(px(52.))
            .flex_none()
            .h_full()
            .relative()
            .overflow_hidden()
            .bg(c(SURFACE))
            .border_r_1()
            .border_color(c(BORDER))
            .child(
                div()
                    .absolute()
                    .top(px(8.) + offset + line_height * first as f32)
                    .right(px(12.))
                    .text_right()
                    .font_family(MONO)
                    .text_size(px(12.))
                    .line_height(line_height)
                    .text_color(c(MUTED))
                    .child(numbers),
            );
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(c(BACKGROUND).opacity(0.60))
            .border_y_1()
            .border_color(c(BORDER))
            .child(gutter)
            .child(
                div().flex_1().min_w_0().h_full().child(
                    Textarea::new(&editors[index])
                        .aria_label(features::LIST_TITLES[index])
                        .h(relative(1.))
                        .w_full()
                        .font_family(MONO)
                        .text_size(px(14.))
                        .line_height(px(26.))
                        .appearance(false)
                        .bordered(false)
                        .readonly(locked),
                ),
            );
        let message = if locked {
            "Для редактирования отключите соединение и дождитесь завершения операции."
        } else {
            match index {
                0 => "Через WARP. По одному домену на строку, +.example.com включает поддомены.",
                1 => "Без прокси. Прямые исключения важнее обоих списков. +.example.com включает поддомены.",
                _ => "Через VLESS, без ключа — через WARP. +.example.com включает поддомены.",
            }
        };
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px(px(18.))
            .py(px(14.))
            .child(icon("info", 16., c(MUTED)))
            .child(text(message, 13., if locked { WARN } else { MUTED }).flex_1())
            .child(text(format!("Строк: {lines}"), 13., MUTED));
        page = page.child(div().flex().flex_none().child(tabs)).child(
            card()
                .flex_1()
                .min_h_0()
                .p_0()
                .gap_0()
                .overflow_hidden()
                .child(bar)
                .child(body)
                .child(footer),
        );
        let status = if changed {
            "Есть несохранённые изменения"
        } else if self.list_message.is_empty() {
            "Все изменения сохранены"
        } else {
            self.list_message.as_str()
        };
        let enabled = changed && !locked;
        page.child(
            div()
                .flex()
                .flex_none()
                .gap_2()
                .items_center()
                .child(icon(
                    if changed { "pencil" } else { "circle-check" },
                    16.,
                    c(if changed { MUTED } else { OK }),
                ))
                .child(text(status.to_owned(), 13., MUTED).flex_1().min_w_0())
                .child(
                    tool_button("undo-list", "rotate-ccw", "Отменить", enabled, accent).on_click(
                        cx.listener(move |this, _, window, cx| {
                            if !enabled {
                                return;
                            }
                            if let Some(editors) = &this.lists {
                                for (input, stored) in editors.iter().zip(&this.list_tools.original)
                                {
                                    input.update(cx, |state, cx| {
                                        state.set_value(stored.clone(), window, cx)
                                    });
                                }
                            }
                            this.list_message.clear();
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    button("save-lists", "", true, enabled, accent)
                        .gap_2()
                        .child(icon(
                            "check",
                            16.,
                            c(if enabled { ON_ACCENT } else { MUTED }),
                        ))
                        .child("Сохранить списки")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if enabled {
                                this.save_lists(window, cx);
                                cx.notify();
                            }
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{matches, sorted_domains};
    #[test]
    fn search_offsets_remain_utf8_bytes() {
        let value = "# Тест\nEXAMPLE.com\nexample.org";
        let offsets = matches(value, "example");
        assert_eq!(offsets.len(), 2);
        assert_eq!(&value[offsets[1]..], "example.org");
        assert!(matches(value, "").is_empty());
    }
    #[test]
    fn sort_preserves_comments_and_empty_sections() {
        assert_eq!(
            sorted_domains("b\na\n# hello\nd\nc\n\nz\n"),
            "a\nb\n# hello\nc\nd\n\nz\n"
        );
    }
}

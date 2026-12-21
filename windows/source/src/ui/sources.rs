use super::*;

// DirectWrite only searches installed fonts for fallback. Select the bundled
// color font first for emoji names and let the system shape ordinary text.
#[cfg(windows)]
fn name_font(name: &str) -> &'static str {
    if name.chars().any(|c| matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{2300}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')) {
        "Warp Emoji"
    } else {
        FONT
    }
}

#[cfg(unix)]
fn name_font(_: &str) -> &'static str {
    // cosmic-text falls back to Noto Color Emoji for missing glyphs.
    FONT
}

type Source = (String, String);

fn saved_sources(settings: &Settings) -> Vec<Source> {
    let names = settings.ai_vless_names.lines().collect::<Vec<_>>();
    settings
        .ai_vless
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .enumerate()
        .map(|(i, value)| {
            let name = names
                .get(i)
                .map(|name| name.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| Vless::suggested_name(value, i));
            (name, value.to_owned())
        })
        .collect()
}

fn source_settings(settings: &Settings, sources: &[Source]) -> Settings {
    let mut next = settings.clone();
    next.ai_vless = sources
        .iter()
        .map(|(_, source)| source.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    next.ai_vless_names = sources
        .iter()
        .map(|(name, _)| name.replace(['\r', '\n'], " "))
        .collect::<Vec<_>>()
        .join("\n");
    next
}

pub(super) struct Sources {
    items: Vec<Source>,
    key: Entity<InputState>,
    name: Entity<InputState>,
    suggested: String,
    latency: HashMap<String, u64>,
    editing: Option<usize>,
    add_draft: Option<(Source, String)>,
    check: Option<mpsc::Receiver<anyhow::Result<u64>>>,
    result: Option<(String, u32)>,
}

impl Sources {
    pub(super) fn new(settings: &Settings, window: &mut Window, cx: &mut Context<Main>) -> Self {
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("vless://… или https://…")
        });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Например, Амстердам"));
        cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        cx.subscribe_in(&key, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.sources.key_changed(window, cx);
                cx.notify();
            }
        })
        .detach();
        Self {
            items: saved_sources(settings),
            key,
            name,
            suggested: String::new(),
            latency: HashMap::new(),
            editing: None,
            add_draft: None,
            check: None,
            result: None,
        }
    }

    pub(super) fn reload(
        &mut self,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Main>,
    ) {
        self.latency.clear();
        self.add_draft = None;
        self.items = saved_sources(settings);
        self.edit(None, window, cx);
    }

    fn edit(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Main>) {
        if self.editing.is_none() && index.is_some() {
            self.add_draft = Some((
                (
                    self.name.read(cx).value().to_string(),
                    self.key.read(cx).value().to_string(),
                ),
                std::mem::take(&mut self.suggested),
            ));
        }
        let ((name, key), suggested) = match index {
            Some(i) => (self.items[i].clone(), String::new()),
            None => self.add_draft.take().unwrap_or_default(),
        };
        self.editing = index;
        self.check = None;
        self.result = None;
        self.suggested = suggested;
        self.key
            .update(cx, |state, cx| state.set_value(key, window, cx));
        self.name
            .update(cx, |state, cx| state.set_value(name, window, cx));
    }

    fn key_changed(&mut self, window: &mut Window, cx: &mut Context<Main>) {
        self.check = None;
        self.result = None;
        let key = self.key.read(cx).value();
        let name = self.name.read(cx).value();
        if name.trim().is_empty() || name.as_ref() == self.suggested {
            self.suggested = if key.trim().is_empty() {
                String::new()
            } else {
                Vless::suggested_name(key.trim(), self.items.len())
            };
            self.name.update(cx, |state, cx| {
                state.set_value(self.suggested.clone(), window, cx)
            });
        }
    }
}

fn label(glyph: &'static str, caption: &'static str) -> Div {
    div()
        .flex()
        .gap_2()
        .items_center()
        .child(icon(glyph, 16., c(MUTED)))
        .child(text(caption, 14., TEXT).font_weight(FontWeight::MEDIUM))
}

fn icon_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    hint: &'static str,
    enabled: bool,
    accent: Hsla,
) -> Stateful<Div> {
    why(
        button(id, "", false, enabled, accent)
            .size(px(36.))
            .px_0()
            .flex_none()
            .child(icon(glyph, 18., c(if enabled { TEXT } else { MUTED }))),
        Some(hint),
    )
}

impl Main {
    fn source_locked(&self) -> bool {
        self.busy || self.running || self.locked()
    }

    fn store_sources(
        &mut self,
        items: Vec<Source>,
        onboarding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = source_settings(&self.settings, &items);
        next.disclaimer_ack |= onboarding;
        if onboarding {
            next.first_pick_offset = Some(0);
        }
        if let Err(error) = next.save(&self.root) {
            self.toast(format!("Не удалось сохранить настройки. {error}"), ERROR);
        } else {
            self.settings = next;
            self.sources
                .latency
                .retain(|key, _| items.iter().any(|(_, v)| v == key));
            self.sources.items = items;
            self.sources.edit(None, window, cx);
            if onboarding {
                self.modal = None;
                let settings = self.settings.clone();
                self.action(Command::Start(settings), "Подбираю лучший профиль WARP…");
            }
        }
        cx.notify();
    }

    fn submit_source(&mut self, onboarding: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.source_locked() && !onboarding {
            return;
        }
        let value = self.sources.key.read(cx).value().trim().to_owned();
        let mut items = self.sources.items.clone();
        if !value.is_empty() || !onboarding {
            if let Err(error) = Vless::validate_sources(&value) {
                self.toast(error.to_string(), WARN);
                return;
            }
            if items
                .iter()
                .enumerate()
                .any(|(i, (_, key))| Some(i) != self.sources.editing && key == &value)
            {
                self.toast("Этот источник уже есть в списке", WARN);
                return;
            }
            let mut name = self.sources.name.read(cx).value().trim().to_owned();
            if name.is_empty() {
                name = Vless::suggested_name(&value, items.len());
            }
            if let Some(i) = self.sources.editing {
                items[i] = (name, value);
            } else {
                items.push((name, value));
            }
            if let Err(error) =
                Vless::validate_sources(&source_settings(&self.settings, &items).ai_vless)
            {
                self.toast(error.to_string(), WARN);
                return;
            }
        }
        self.store_sources(items, onboarding, window, cx);
    }

    fn check_draft(&mut self, cx: &mut Context<Self>) {
        if self.sources.check.is_some() {
            return;
        }
        let value = self.sources.key.read(cx).value().trim().to_owned();
        if let Err(error) = Vless::validate_sources(&value) {
            self.sources.result = Some((error.to_string(), WARN));
            cx.notify();
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.sources.check = Some(rx);
        self.sources.result = None;
        let root = self.root.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::engine::check_source(&root, &value));
        });
        cx.notify();
    }

    pub(super) fn poll_source_check(&mut self, cx: &mut Context<Self>) {
        let Some(check) = self.sources.check.as_ref() else {
            return;
        };
        let key = self.sources.key.read(cx).value().trim().to_owned();
        let (message, color) = match check.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(Ok(ms)) => {
                self.sources.latency.insert(key.clone(), ms);
                (format!("Соединение установлено · {ms} мс"), OK)
            }
            _ => (
                "Не удалось подключиться. Проверьте ключ или выберите другой сервер.".to_owned(),
                WARN,
            ),
        };
        if color != OK {
            self.sources.latency.remove(&key);
        }
        self.sources.check = None;
        self.sources.result = Some((message, color));
        self.log(
            if color == OK {
                "[vless] Source check passed."
            } else {
                "[vless] Source check failed."
            }
            .into(),
        );
        cx.notify();
    }

    fn source_form(&self, onboarding: bool, cx: &mut Context<Self>) -> Div {
        let accent = self.accent();
        let locked = !onboarding && self.source_locked();
        let editing = self.sources.editing.is_some();
        let checking = self.sources.check.is_some();
        let submit = if onboarding {
            "Продолжить"
        } else if editing {
            "Сохранить"
        } else {
            "Добавить"
        };
        let input = |state: &Entity<InputState>, caption: &'static str| {
            Input::new(state)
                .aria_label(caption)
                .disabled(locked)
                .min_h(px(44.))
                .max_h(px(44.))
                .w_full()
                .text_size(px(14.))
                .rounded(px(10.))
                .border_color(c(BORDER))
                .bg(c(SURFACE_HOVER))
        };
        let paste = icon_button(
            "source-paste",
            "clipboard",
            "Вставить из буфера обмена",
            !locked,
            accent,
        )
        .size(px(44.))
        .on_click(cx.listener(move |this, _, window, cx| {
            if locked {
                return;
            }
            let Some(value) = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .filter(|v| !v.trim().is_empty())
            else {
                this.toast("В буфере обмена нет текста", WARN);
                return;
            };
            if value.trim().lines().count() > 1 {
                this.toast("Добавляйте по одному ключу или подписке", WARN);
                return;
            }
            this.sources.key.update(cx, |state, cx| {
                state.set_value(value.trim().to_owned(), window, cx)
            });
            this.sources.key_changed(window, cx);
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(label("tag", "Имя"))
                    .child(
                        input(&self.sources.name, "Имя")
                            .font_family(name_font(&self.sources.name.read(cx).value())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(label("key-round", "Ключ или подписка"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(input(&self.sources.key, "Ключ или подписка")),
                            )
                            .child(paste),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .when_some(self.sources.result.as_ref(), |s, (msg, color)| {
                        s.child(text(msg.clone(), 13., *color).flex_1().min_w_0())
                    })
                    .when(editing, |s| {
                        s.child(
                            button("cancel-source", "Отмена", false, true, accent)
                                .h(px(44.))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.sources.edit(None, window, cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        button(
                            "check-source",
                            if checking {
                                "Проверка…"
                            } else {
                                "Проверить"
                            },
                            false,
                            !locked && !checking,
                            accent,
                        )
                        .h(px(44.))
                        .min_w(px(124.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !locked {
                                this.check_draft(cx);
                            }
                        })),
                    )
                    .child(
                        button("save-source", submit, true, !locked, accent)
                            .h(px(44.))
                            .min_w(px(124.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.submit_source(onboarding, window, cx)
                            })),
                    ),
            )
    }

    pub(super) fn source_card(&self, cx: &mut Context<Self>) -> Div {
        let accent = self.accent();
        let locked = self.source_locked();
        let mut section = card().px(px(19.)).py(px(9.)).gap(px(4.))
            .child(div().flex().items_center().justify_between()
                .child(text("Мои серверы",17.,TEXT).font_weight(FontWeight::MEDIUM))
                .child(div().id("regional-domains").flex().items_center().gap_1().cursor_pointer().soft_hover(6.)
                    .child(text("Список доменов",13.,ACCENT)).child(icon("chevron-right",16.,accent))
                    .on_click(cx.listener(|this,_,_,cx|{this.list_tab=2;this.page=Page::Lists;cx.notify()}))))
            .child(text("Для DeepL и других сервисов с ограничениями по IP. Сначала используется основной сервер.",13., MUTED))
            .when(locked, |s| s.child(text("Чтобы изменить список, отключите туннель и дождитесь завершения операции.", 13., MUTED)));
        let mut rows = div().flex().flex_col().gap(px(3.));
        for (i, (name, key)) in self.sources.items.iter().enumerate() {
            let expanded = self.sources.editing == Some(i);
            let kind = if key.starts_with("vless://") {
                "VLESS"
            } else {
                "Подписка"
            };
            rows = rows.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(icon(
                        if key.starts_with("vless://") {
                            "server"
                        } else {
                            "link"
                        },
                        18.,
                        c(MUTED),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        text(name.clone(), 14., TEXT)
                                            .font_family(name_font(name))
                                            .font_weight(FontWeight::MEDIUM)
                                            .min_w_0()
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .text_ellipsis(),
                                    )
                                    .when(i == 0, |s| {
                                        s.child(
                                            text("Основной", 11., ACCENT)
                                                .px_2()
                                                .rounded(px(6.))
                                                .bg(accent.opacity(0.09)),
                                        )
                                    }),
                            )
                            .child(text(kind, 12., MUTED)),
                    )
                    .when_some(self.sources.latency.get(key), |s, ms| {
                        s.child(text(format!("{ms} мс"), 13., OK).font_family(MONO))
                    })
                    .when(i != 0, |s| {
                        s.child(
                            button(
                                ("prefer-source", i),
                                "Сделать основным",
                                false,
                                !locked,
                                accent,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    if this.source_locked() {
                                        return;
                                    }
                                    let mut items = this.sources.items.clone();
                                    let preferred = items.remove(i);
                                    items.insert(0, preferred);
                                    this.store_sources(items, false, window, cx);
                                },
                            )),
                        )
                    })
                    .child(
                        icon_button(
                            ("edit-source", i),
                            if expanded { "chevron-up" } else { "pencil" },
                            if expanded {
                                "Свернуть"
                            } else {
                                "Изменить или проверить"
                            },
                            !locked,
                            accent,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if this.source_locked() {
                                    return;
                                }
                                this.sources.edit((!expanded).then_some(i), window, cx);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        icon_button(
                            ("remove-source", i),
                            "trash",
                            "Удалить источник",
                            !locked,
                            accent,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if this.source_locked() {
                                    return;
                                }
                                let mut items = this.sources.items.clone();
                                items.remove(i);
                                this.store_sources(items, false, window, cx);
                            },
                        )),
                    ),
            );
            if expanded {
                rows = rows.child(
                    div()
                        .flex_none()
                        .my_1()
                        .p_3()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(c(BORDER))
                        .bg(c(BACKGROUND).opacity(0.45))
                        .child(self.source_form(false, cx)),
                );
            }
        }
        if !self.sources.items.is_empty() {
            section = section.child(rows);
        }
        div().flex().flex_col().gap(px(11.)).child(section).when(
            self.sources.editing.is_none(),
            |s| {
                s.child(
                    card()
                        .px(px(19.))
                        .py(px(10.))
                        .gap_1()
                        .child(text("Добавить источник", 16., TEXT).font_weight(FontWeight::MEDIUM))
                        .child(self.source_form(false, cx)),
                )
            },
        )
    }

    pub(super) fn onboarding(&self, cx: &mut Context<Self>) -> Div {
        card().w(px(518.)).rounded(px(22.)).p(px(22.)).gap_4()
            .child(div().flex().gap_2().items_center().child(icon("globe",21.,self.accent()))
                .child(text("Перед первым подключением", 20., TEXT).font_weight(FontWeight::MEDIUM)))
            .child(text("WARP помогает обходить сетевые блокировки. Если сам сервис ограничивает доступ по стране, понадобится сервер VLESS в подходящем регионе.", 14., TEXT))
            .child(text("Ключ или подписку можно добавить и изменить позже в настройках. Чтобы продолжить без ключа, оставьте поле пустым.", 13., MUTED))
            .child(self.source_form(true,cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{saved_sources, source_settings, Settings};
    #[test]
    fn source_names_and_priority_survive_save() {
        let items = vec![
            (
                "🇩🇪 FRA | 10G 🚀 Второй".into(),
                "https://example.org/b".into(),
            ),
            ("Первый".into(), "https://example.org/a".into()),
        ];
        assert_eq!(
            saved_sources(&source_settings(&Settings::default(), &items)),
            items
        );
    }
}

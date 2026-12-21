use super::*;
use lists::{search_box, tool_button};

pub(super) struct Chooser {
    pub(super) test_result: Option<(usize, Option<u64>)>,
    pub(super) index: usize,
    pub(super) endpoint: usize,
    pub(super) custom: bool,
    pub(super) addresses: bool,
    query: Entity<InputState>,
    stats: std::collections::BTreeMap<usize, features::Stat>,
}
impl Chooser {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Main>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Поиск по профилям"));
        cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        Self {
            test_result: None,
            index: 0,
            endpoint: 0,
            custom: false,
            addresses: false,
            query,
            stats: Default::default(),
        }
    }
}
impl Main {
    pub(super) fn reload_results(&mut self) {
        self.results = load_results(&self.root);
        if let Some((index, ms)) = self.chooser.test_result {
            self.results.insert(index, ms);
        }
        self.chooser.stats = features::stats(&self.root);
    }
    pub(super) fn open_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chooser.index = self.settings.strategy;
        self.chooser.custom = self.settings.custom;
        self.chooser.endpoint = self.catalog.endpoint_index(&self.settings.endpoint);
        self.chooser.addresses = false;
        self.chooser
            .query
            .update(cx, |v, cx| v.set_value("", window, cx));
        self.custom_args.update(cx, |v, cx| {
            v.set_value(self.settings.custom_args.clone(), window, cx)
        });
        self.reload_results();
        self.modal = Some(Modal::Profiles);
        cx.notify();
    }
    fn draft_settings(&self, cx: &App) -> Settings {
        let mut settings = self.settings.clone();
        settings.strategy = self.chooser.index;
        settings.endpoint = self.catalog.endpoints[self.chooser.endpoint].clone();
        settings.custom = self.chooser.custom;
        settings.custom_args = self.custom_args.read(cx).value().to_string();
        settings
    }
    fn profile_rows(&self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let q = self.chooser.query.read(cx).value().trim().to_lowercase();
        let mut list = div().flex().flex_col().gap(px(2.));
        let mut count = 0;
        for (i, p) in self.catalog.profiles.iter().enumerate() {
            if !p.name.to_lowercase().contains(&q) {
                continue;
            }
            count += 1;
            let selected = self.chooser.index == i;
            let stats = self.chooser.stats.get(&i);
            let record = stats
                .map(|v| format!("{} / {}", v.successes, v.attempts))
                .unwrap_or_else(|| "—".into());
            let (latency, color) = match self.results.get(&i) {
                Some(Some(ms)) => (format!("{ms} мс"), OK),
                Some(None) => ("Нет ответа".to_string(), ERROR),
                None => match stats.filter(|s| s.successes > 0) {
                    Some(s) => (format!("~{} мс", s.total_ms / s.successes), MUTED),
                    None => ("—".into(), MUTED),
                },
            };
            let accent = self.accent();
            list = list.child(
                div()
                    .id(("profile-row", i))
                    .flex()
                    .items_center()
                    .h(px(if self.narrow { 36. } else { 43. }))
                    .px_3()
                    .gap_3()
                    .border_1()
                    .border_color(if selected {
                        accent.opacity(0.35)
                    } else {
                        transparent_black()
                    })
                    .rounded(px(9.))
                    .when(selected, |s| s.bg(accent.opacity(0.07)))
                    .when(enabled, |s| s.cursor_pointer().soft_hover(8.))
                    .child(
                        div()
                            .size(px(15.))
                            .border_1()
                            .rounded_full()
                            .border_color(if selected {
                                accent
                            } else {
                                c(MUTED).opacity(0.6)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |s| s.child(dot(accent, 7.))),
                    )
                    .child(
                        text(p.name.clone(), 14., TEXT)
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis(),
                    )
                    .child(
                        text(record, 12., MUTED)
                            .font_family(MONO)
                            .w(px(90.))
                            .text_right(),
                    )
                    .child(text(latency, 13., color).w(px(94.)).text_right())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if enabled {
                            this.chooser.index = i;
                            cx.notify()
                        }
                    })),
            );
        }
        list.when(count == 0, |s| {
            s.child(text("Профили не найдены", 14., MUTED).p_4())
        })
    }
    pub(super) fn profiles(&self, cx: &mut Context<Self>) -> Div {
        let accent = self.accent();
        let ready = !self.busy && !self.running && !self.locked();
        let custom = self.chooser.custom;
        let testing = self.busy && matches!(self.pending, Some("test" | "pick"));
        let testable = ready
            && !self.preview
            && (!custom || !self.custom_args.read(cx).value().trim().is_empty());
        let pick = ready && !self.preview && !custom;
        let apply = ready && (!custom || !self.custom_args.read(cx).value().trim().is_empty());
        let height = (self.viewport_height - 48.).min(626.);
        let header = div()
            .flex()
            .items_center()
            .gap_3()
            .child(icon("layout-grid", 22., accent))
            .child(
                text("Профили WARP", 21., TEXT)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1(),
            )
            .child(
                tool_button("close-profiles", "x", "", true, accent)
                    .px_0()
                    .size(px(32.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify()
                    })),
            );
        let endpoint = button("address", "", false, ready, accent)
            .flex_1()
            .h(px(40.))
            .gap_2()
            .px_3()
            .child(icon("server", 16., c(MUTED)))
            .child(
                text(
                    self.catalog.endpoints[self.chooser.endpoint].clone(),
                    13.,
                    TEXT,
                )
                .font_family(MONO)
                .flex_1(),
            )
            .child(icon(
                if self.chooser.addresses {
                    "chevron-up"
                } else {
                    "chevron-down"
                },
                16.,
                c(MUTED),
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                if ready {
                    this.chooser.addresses = !this.chooser.addresses;
                    cx.notify()
                }
            }));
        let controls = div()
            .flex()
            .items_center()
            .gap_3()
            .child(text("Адрес WARP", 14., MUTED))
            .child(endpoint)
            .child(
                tool_button(
                    "test",
                    if testing { "circle-stop" } else { "activity" },
                    if testing {
                        "Остановить"
                    } else {
                        "Тест профиля"
                    },
                    testing || testable,
                    accent,
                )
                .h(px(40.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if testing {
                        this.action(Command::Stop, "Останавливаю…")
                    } else if testable {
                        this.chooser.addresses = false;
                        this.action(Command::Test(this.draft_settings(cx)), "Проверяю профиль…")
                    }
                    cx.notify()
                })),
            );
        let mut tabs = div().flex().gap_4().border_b_1().border_color(c(BORDER));
        for (own, title) in [
            (false, format!("Профили   {}", self.catalog.len())),
            (true, "Свои аргументы winws".into()),
        ] {
            let active = own == custom;
            tabs = tabs.child(
                div()
                    .id(("profile-tab", own as usize))
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .px_1()
                    .border_b_2()
                    .border_color(if active { accent } else { transparent_black() })
                    .cursor_pointer()
                    .soft_hover(6.)
                    .child(
                        text(title, 14., if active { TEXT } else { MUTED })
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if ready {
                            this.chooser.addresses = false;
                            this.chooser.custom = own;
                            cx.notify()
                        }
                    })),
            );
        }
        let content = if self.chooser.addresses {
            let mut list = div().flex().flex_col().gap_1();
            for (i, address) in self.catalog.endpoints.iter().enumerate() {
                let active = i == self.chooser.endpoint;
                list = list.child(
                    div()
                        .id(("endpoint", i))
                        .h(px(36.))
                        .px_3()
                        .flex()
                        .gap_2()
                        .items_center()
                        .rounded(px(9.))
                        .cursor_pointer()
                        .soft_hover(9.)
                        .when(active, |s| s.bg(accent.opacity(0.08)))
                        .child(text(address.clone(), 14., TEXT).font_family(MONO).flex_1())
                        .when(active, |s| s.child(icon("check", 16., accent)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.chooser.endpoint = i;
                            this.chooser.addresses = false;
                            cx.notify()
                        })),
                );
            }
            div().flex_1().min_h_0().child(
                div()
                    .id("address-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .child(list),
            )
        } else if custom {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(text("Аргументы winws для своего профиля", 14., MUTED))
                .child(
                    div().flex_1().min_h_0().child(
                        Textarea::new(&self.custom_args)
                            .h(relative(1.))
                            .font_family(MONO)
                            .disabled(!ready),
                    ),
                )
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(search_box(&self.chooser.query, "Поиск по профилям"))
                .child(
                    div()
                        .flex()
                        .px_3()
                        .gap_3()
                        .child(text("Название", 12., MUTED).flex_1())
                        .child(text("Успешно", 12., MUTED).w(px(90.)).text_right())
                        .child(text("Задержка", 12., MUTED).w(px(94.)).text_right()),
                )
                .child(
                    div()
                        .id("profiles-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(self.profile_rows(ready, cx)),
                )
        };
        let hint = if self.busy {
            self.status.clone()
        } else if self.running {
            "Чтобы изменить профиль, отключите WARP.".into()
        } else if self.preview {
            "Проверки недоступны в предпросмотре".into()
        } else if self.chooser.addresses {
            "Выберите адрес из списка".into()
        } else {
            "Проверка идёт без TUN. Автоподбор сохраняет результат сразу.".into()
        };
        let note = div()
            .flex()
            .items_center()
            .gap_2()
            .child(icon("info", 16., c(MUTED)))
            .child(
                text(hint, 13., MUTED)
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .when(self.running && !self.busy && !self.preview, |s| {
                s.child(
                    button("stop-profile", "Отключиться", false, true, accent).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.action(Command::Stop, "Отключаю…");
                            cx.notify()
                        }),
                    ),
                )
            });
        let mut actions = div()
            .flex()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(c(BORDER))
            .pt_3();
        for (best, glyph, title) in [
            (false, "wand-sparkles", "Автоподбор"),
            (true, "trophy", "Выбрать лучший"),
        ] {
            actions = actions.child(
                tool_button(("profile-pick", best as usize), glyph, title, pick, accent).on_click(
                    cx.listener(move |this, _, window, cx| {
                        if pick {
                            this.chooser.addresses = false;
                            this.chooser
                                .query
                                .update(cx, |q, cx| q.set_value("", window, cx));
                            let mut settings = this.draft_settings(cx);
                            settings.custom_args.clone_from(&this.settings.custom_args);
                            let command = if best {
                                Command::Best(settings)
                            } else {
                                Command::Auto(settings)
                            };
                            this.action(command, "Подбираю профиль WARP…");
                            cx.notify();
                        }
                    }),
                ),
            );
        }
        actions = actions.child(div().flex_1()).child(
            button("apply-profile", "", true, apply, accent)
                .gap_2()
                .child(icon("check", 16., c(if apply { ON_ACCENT } else { MUTED })))
                .child("Применить")
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !apply {
                        return;
                    }
                    let mut next = this.draft_settings(cx);
                    next.first_pick_offset = None;
                    match next.save(&this.root) {
                        Ok(()) => {
                            this.settings = next;
                            this.modal = None;
                        }
                        Err(e) => this.toast(format!("Не удалось сохранить профиль: {e}"), ERROR),
                    }
                    cx.notify()
                })),
        );
        card()
            .w(px(658.))
            .h(px(height))
            .rounded(px(22.))
            .gap(px(if self.narrow { 10. } else { 15. }))
            .p(px(if self.narrow { 16. } else { 23. }))
            .child(header)
            .child(controls)
            .child(tabs)
            .child(content)
            .child(note)
            .child(actions)
    }
}

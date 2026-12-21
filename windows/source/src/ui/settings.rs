use super::*;
use lists::tool_button;

impl Main {
    fn switch_row(
        &self,
        id: &'static str,
        title: &'static str,
        hint: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        apply: fn(&mut Main, bool),
    ) -> Div {
        let enabled = !(self.locked() || self.preview && id == "autostart");
        let glyph = match id {
            "autostart" => "power",
            "tray" => "panel-left",
            "renat" => "sparkles",
            _ => "refresh-cw",
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .min_h(px(if self.narrow { 54. } else { 60. }))
            .when(!matches!(id, "autostart" | "check-updates"), |s| {
                s.border_t_1().border_color(c(BORDER))
            })
            .child(icon(glyph, 19., c(MUTED)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(text(title, 14., TEXT).font_weight(FontWeight::MEDIUM))
                    .when(!hint.is_empty(), |s| s.child(text(hint, 13., MUTED))),
            )
            .child(toggle(id, on, enabled, self.accent()).on_click(cx.listener(
                move |this, _, _, cx| {
                    if enabled {
                        apply(this, !on);
                        cx.notify()
                    }
                },
            )))
    }

    fn theme_picker(&self, cx: &mut Context<Self>) -> Div {
        let mut choices = div().flex().gap_3();
        for (i, (key, label, glyph)) in [
            ("system", "Как в системе", "monitor"),
            ("light", "Светлая", "sun"),
            ("dark", "Тёмная", "moon"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.settings.theme == key;
            let accent = self.accent();
            let sample = div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .h(px(if self.narrow { 42. } else { 56. }))
                .rounded(px(7.))
                .overflow_hidden()
                .bg(match i {
                    0 => linear_gradient(
                        110.,
                        linear_color_stop(rgb(0xfafafa), 0.498),
                        linear_color_stop(rgb(0x282828), 0.502),
                    ),
                    1 => rgb(0xfafafa).into(),
                    _ => rgb(0x282828).into(),
                })
                .child(home::waves(0.35, 0.0, accent, 0.85))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(0.13))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_col()
                        .gap(px(5.))
                        .bg(if i == 2 { rgb(0x333333) } else { rgb(0xe4e4e3) })
                        .children((0..3).map(move |k| {
                            div().size(px(7.)).rounded(px(2.)).bg(if k == 0 {
                                accent
                            } else {
                                c(MUTED).opacity(0.65)
                            })
                        })),
                )
                .child(
                    div()
                        .ml(relative(0.13))
                        .size(px(26.))
                        .rounded_full()
                        .bg(accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("power", 14., c(ON_ACCENT))),
                );
            choices = choices.child(
                div()
                    .id(("theme", i))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .p_2()
                    .rounded(px(12.))
                    .bg(if active {
                        accent.opacity(0.055)
                    } else {
                        c(BACKGROUND).opacity(0.65)
                    })
                    .border_1()
                    .border_color(if active { accent } else { c(BORDER) })
                    .cursor_pointer()
                    .soft_hover(11.)
                    .child(sample)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_1()
                            .child(icon(glyph, 16., c(MUTED)))
                            .child(
                                text(label, 13., TEXT)
                                    .font_weight(FontWeight::MEDIUM)
                                    .flex_1(),
                            )
                            .child(
                                div()
                                    .size(px(15.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(if active {
                                        accent
                                    } else {
                                        c(MUTED).opacity(0.5)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(active, |s| s.child(dot(accent, 7.))),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settings.theme = key.into();
                        this.save_settings();
                        this.sync_theme(window, cx);
                        cx.notify()
                    })),
            );
        }
        card()
            .px(px(20.))
            .py(px(14.))
            .gap(px(10.))
            .child(text("Оформление", 17., TEXT).font_weight(FontWeight::MEDIUM))
            .child(choices)
    }

    fn general(&self, cx: &mut Context<Self>) -> Div {
        let general = card()
            .px(px(20.))
            .py_0()
            .gap_0()
            .child(self.switch_row(
                "autostart",
                if cfg!(windows) {
                    "Запускать вместе с Windows"
                } else {
                    "Запускать при входе в систему"
                },
                "Сворачивать в трей и подключаться автоматически",
                self.settings.autostart,
                cx,
                |this, value| match platform::set_autostart(value, &this.root) {
                    Ok(()) => {
                        this.settings.autostart = value;
                        this.save_settings();
                    }
                    Err(_) => {
                        this.log("[app] Failed to change startup settings.".into());
                        this.toast("Не удалось изменить автозапуск", ERROR);
                    }
                },
            ))
            .child(self.switch_row(
                "tray",
                "Сворачивать в трей при закрытии",
                "Крестик скроет окно, а соединение останется активным",
                self.settings.close_to_tray,
                cx,
                |this, value| {
                    this.settings.close_to_tray = value;
                    this.save_settings();
                },
            ))
            .child(self.switch_row(
                "auto-switch",
                "Автоматически переключать профиль",
                "Если WARP не отвечает, выбрать другой профиль и подключиться заново",
                self.settings.auto_switch,
                cx,
                |this, value| {
                    this.settings.auto_switch = value;
                    this.save_settings();
                },
            ))
            .child(self.switch_row(
                "renat",
                "РЕНАТ",
                "",
                self.settings.renat,
                cx,
                |this, value| {
                    this.settings.renat = value;
                    this.save_settings();
                },
            ));

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.theme_picker(cx))
            .child(general)
    }

    fn transfers(&self, cx: &mut Context<Self>) -> Div {
        let accent = self.accent();
        let files_locked = self.busy || self.running || self.locked();
        let checking = self.update_rx.is_some();
        let updates = card()
            .py(px(12.))
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(text("Обновления", 17., TEXT).font_weight(FontWeight::MEDIUM))
                    .child(
                        text(
                            format!("v{}", update::VERSION.trim_start_matches('v')),
                            12.,
                            ACCENT,
                        )
                        .px_2()
                        .py_1()
                        .rounded(px(7.))
                        .bg(accent.opacity(0.08)),
                    ),
            )
            .child(self.switch_row(
                "check-updates",
                "Проверять обновления при запуске",
                "Сообщать о выходе новой версии WARP Unblock",
                self.settings.check_updates,
                cx,
                |this, value| {
                    this.settings.check_updates = value;
                    this.save_settings();
                },
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        tool_button("check", "refresh-cw", "Проверить сейчас", !checking, accent)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !checking {
                                    this.check_updates(true);
                                    cx.notify();
                                }
                            })),
                    )
                    .when_some(self.pending_update.clone(), |s, release| {
                        s.child(
                            button(
                                "install",
                                format!("Установить {}", release.tag),
                                true,
                                !checking,
                                accent,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.modal = Some(Modal::Update(release.clone()));
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        button("releases", "Релизы на GitHub", false, true, accent).on_click(
                            |_, _, _| {
                                let _ = platform::open_url(
                                    "https://github.com/kwlnd/warp-unblock/releases",
                                );
                            },
                        ),
                    ),
            )
            .when(!self.update_message.is_empty(), |s| {
                s.child(text(self.update_message.clone(), 13., MUTED))
            });

        let mut backup = card()
            .py(px(12.))
            .gap_1()
            .child(text("Перенос настроек", 17., TEXT).font_weight(FontWeight::MEDIUM));
        for (id, glyph, title, desc, action) in [
            (
                "export",
                "file-down",
                "Резервная копия",
                "Настройки, списки доменов и ключи подключения",
                "Экспортировать",
            ),
            (
                "import",
                "file-up",
                "Восстановление",
                "Загрузить настройки из резервной копии",
                "Импортировать",
            ),
            (
                "qr",
                "qr-code",
                "Профиль для телефона",
                "Перенести подключение WARP через QR-код",
                "Показать QR",
            ),
        ] {
            let button = why(
                button(id, action, false, !files_locked, accent),
                files_locked.then_some("Отключите соединение и дождитесь окончания операции"),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if files_locked {
                    return;
                }
                let root = this.root.clone();
                match id {
                    "export" => {
                        let settings = this.connect_settings();
                        this.task(move || features::export_backup(&root, settings))
                    }
                    "import" => this.task(move || features::import_backup(&root)),
                    _ => match features::qr(&root) {
                        Ok(code) => this.modal = Some(Modal::Qr(code)),
                        Err(e) => this.toast(format!("Ошибка: {e:#}"), ERROR),
                    },
                }
                cx.notify()
            }));
            backup = backup.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_h(px(53.))
                    .when(id != "export", |s| s.border_t_1().border_color(c(BORDER)))
                    .child(icon(glyph, 20., c(MUTED)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(text(title, 14., TEXT).font_weight(FontWeight::MEDIUM))
                            .child(text(desc, 13., MUTED)),
                    )
                    .child(button),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(updates)
            .child(
                backup.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .mt_2()
                        .child(icon("lock", 16., c(MUTED)))
                        .child(text(
                            "Не публикуйте копию и QR-код. В них есть приватные ключи.",
                            13.,
                            MUTED,
                        )),
                ),
            )
            .when(!self.task_message.is_empty(), |s| {
                s.child(text(self.task_message.clone(), 13., MUTED))
            })
    }

    pub(super) fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let mut tabs = div()
            .flex()
            .flex_none()
            .gap(px(2.))
            .p(px(3.))
            .rounded(px(12.))
            .bg(c(BACKGROUND))
            .border_1()
            .border_color(c(BORDER));
        for (i, (glyph, name)) in [
            ("settings-2", "Общие"),
            ("globe", "Региональные ограничения"),
            ("archive", "Данные и обновления"),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(
                segment(("set-tab", i), glyph, name, self.settings_tab == i).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.settings_tab = i;
                        cx.notify()
                    },
                )),
            )
        }
        let content = match self.settings_tab {
            1 => self.source_card(cx),
            2 => self.transfers(cx),
            _ => self.general(cx),
        };
        let log = div()
            .id("journal-link")
            .flex()
            .flex_none()
            .items_center()
            .px(px(20.))
            .h(px(54.))
            .gap_3()
            .bg(tile_fill())
            .rounded(px(14.))
            .border_1()
            .border_color(c(BORDER))
            .cursor_pointer()
            .soft_hover(13.)
            .child(icon("file-clock", 20., c(MUTED)))
            .child(
                text("Журнал событий", 14., TEXT)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1(),
            )
            .child(text("События приложения и лог mihomo", 13., MUTED))
            .child(icon("chevron-right", 17., c(MUTED)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.page = Page::Journal;
                this.journal.refresh(&this.root, window, cx);
                cx.notify()
            }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(if self.narrow { 10. } else { 13. }))
            .px(px(if self.narrow { 16. } else { 27. }))
            .py(px(if self.narrow { 12. } else { 20. }))
            .child(
                text("Настройки", 26., TEXT)
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(px(34.))
                    .flex_none(),
            )
            .child(div().flex().flex_none().child(tabs))
            .child(
                div()
                    .id(("settings-scroll", self.settings_tab))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .child(log)
    }
}

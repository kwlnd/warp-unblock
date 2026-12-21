use super::*;

pub(super) fn segment(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: &'static str,
    selected: bool,
) -> Stateful<Div> {
    let ink = if selected { TEXT } else { MUTED };
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px(px(15.))
        .h(px(35.))
        .cursor_pointer()
        .rounded(px(9.))
        .border_1()
        .border_color(transparent_black())
        .when(selected, |s| {
            s.bg(if light() {
                c(SURFACE)
            } else {
                rgb(0x30302f).into()
            })
            .border_color(c(BORDER))
        })
        .soft_hover(8.)
        .when(!glyph.is_empty(), |s| s.child(icon(glyph, 17., c(ink))))
        .child(
            text(label, 13., ink)
                .whitespace_nowrap()
                .font_weight(FontWeight::MEDIUM),
        )
}

fn version() -> String {
    format!(
        "v{}{}",
        update::VERSION.trim_start_matches('v'),
        if option_env!("WARP_VERSION").is_none() {
            " dev"
        } else {
            ""
        }
    )
}

impl Main {
    pub(super) fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let control = |id: &'static str, glyph: &str, area: WindowControlArea, close: bool| {
            div()
                .id(id)
                .size(px(32.))
                .rounded(px(9.))
                .flex()
                .justify_center()
                .items_center()
                .window_control_area(area)
                .map(|s| {
                    if close {
                        s.tinted_hover(px(9.), c(ERROR).opacity(0.27))
                    } else {
                        s.soft_hover(9.)
                    }
                })
                .child(icon(
                    glyph,
                    if glyph == "square" { 13. } else { 16. },
                    c(MUTED),
                ))
        };
        let drag = |id: &'static str| {
            div()
                .id(id)
                .h_full()
                .flex()
                .items_center()
                .window_control_area(WindowControlArea::Drag)
                .map(linux_drag)
        };
        div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(if self.narrow { 40. } else { 46. }))
            .bg(c(SIDEBAR))
            .border_b_1()
            .border_color(c(BORDER))
            .child(
                drag("brand")
                    .pl(px(24.))
                    .pr(px(12.))
                    .gap_2()
                    .child(match self.renat_photo() {
                        Some(path) => img(path)
                            .size(px(25.))
                            .rounded_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element(),
                        None => icon("warp-mark", 26., self.accent()).into_any_element(),
                    })
                    .child(text("WARP Unblock", 15., TEXT).font_weight(FontWeight::MEDIUM)),
            )
            .child(
                div()
                    .id("about")
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(25.))
                    .px_2()
                    .rounded(px(7.))
                    .bg(c(SURFACE_HOVER))
                    .border_1()
                    .border_color(c(BORDER))
                    .soft_hover(6.)
                    .cursor_pointer()
                    .child(icon("info", 13., c(MUTED)))
                    .child(text(version(), 12., MUTED).font_weight(FontWeight::MEDIUM))
                    .when(self.pending_update.is_some(), |s| {
                        s.child(dot(self.accent(), 6.))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.modal = Some(Modal::About);
                        cx.notify()
                    })),
            )
            .child(drag("drag").flex_1())
            .child(linux_buttons(
                control("min", "minus", WindowControlArea::Min, false),
                control(
                    "max",
                    if window.is_maximized() {
                        "copy"
                    } else {
                        "square"
                    },
                    WindowControlArea::Max,
                    false,
                ),
                control("close", "x", WindowControlArea::Close, true),
                cx,
            ))
    }

    pub(super) fn about(&self, cx: &mut Context<Self>) -> AnyElement {
        let update = self.pending_update.clone();
        let body = card()
            .absolute()
            .top(px(50.))
            .left(px(146.))
            .w(px(300.))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icon("warp-mark", 32., self.accent()))
                    .child(
                        div()
                            .flex_1()
                            .child(text("WARP Unblock", 16., TEXT).font_weight(FontWeight::MEDIUM))
                            .child(text(
                                format!(
                                    "{} · {} {}",
                                    version(),
                                    if cfg!(windows) { "Windows" } else { "Linux" },
                                    std::env::consts::ARCH
                                ),
                                12.,
                                MUTED,
                            )),
                    ),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(c(BORDER))
                    .pt_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(text("Обновления", 13., MUTED))
                    .child(
                        button(
                            "version-settings",
                            if update.is_some() {
                                "Обновить"
                            } else {
                                "Настройки"
                            },
                            false,
                            true,
                            self.accent(),
                        )
                        .gap_1()
                        .child(icon("chevron-right", 15., c(MUTED)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(release) = update.clone() {
                                this.modal = Some(Modal::Update(release))
                            } else {
                                this.modal = None;
                                this.page = Page::Settings;
                                this.settings_tab = 2
                            }
                            cx.notify();
                        })),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(div().absolute().inset_0().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify()
                }),
            ))
            .child(body.occlude())
            .into_any_element()
    }

    pub(super) fn dock(&self, cx: &mut Context<Self>) -> Div {
        let active = if self.page == Page::Journal {
            Page::Settings
        } else {
            self.page
        };
        let index = PAGES
            .iter()
            .position(|(page, ..)| *page == active)
            .unwrap_or_default();
        let mut row = div()
            .relative()
            .flex()
            .w(px(608.))
            .h(px(44.))
            .items_center()
            .child(motion::dock_indicator(index));
        for (page, label, glyph) in PAGES {
            let selected = active == page;
            row = row.child(
                div().flex_1().flex().justify_center().child(
                    div()
                        .id(SharedString::from(format!("nav-{page:?}")))
                        .w(px(180.))
                        .h(px(44.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .cursor_pointer()
                        .rounded(px(12.))
                        .when(!selected, |s| s.soft_hover(12.))
                        .child(icon(
                            glyph,
                            20.,
                            if selected { self.accent() } else { c(MUTED) },
                        ))
                        .child(
                            text(label, 14., if selected { TEXT } else { MUTED })
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.page = page;
                            cx.notify()
                        })),
                ),
            );
        }
        div()
            .w_full()
            .h(px(if self.narrow { 54. } else { 66. }))
            .flex_none()
            .bg(c(SIDEBAR))
            .border_t_1()
            .border_color(c(BORDER))
            .flex()
            .items_center()
            .justify_center()
            .child(row)
    }
}

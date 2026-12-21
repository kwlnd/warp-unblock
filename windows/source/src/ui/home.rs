use super::*;

#[derive(Default)]
pub(super) struct WaveMotion {
    phase: f32,
    pub(super) active: f32,
    surge: f32,
    fault: f32,
}

impl WaveMotion {
    pub(super) fn advance(
        &mut self,
        dt: f32,
        busy: bool,
        running: bool,
        healthy: bool,
        animate: bool,
    ) {
        // Follow the current value even if a connection is cancelled mid-transition.
        let ease = |value: &mut f32, target: bool| {
            let target = u8::from(target) as f32;
            *value += (target - *value) * (1. - (-7. * dt).exp());
            if !animate || (*value - target).abs() < 0.002 {
                *value = target;
            }
        };
        ease(&mut self.active, busy || running);
        ease(&mut self.surge, busy);
        ease(&mut self.fault, running && !busy && !healthy);
        if animate {
            self.phase += dt * (0.76 * self.active + 3.44 * self.surge);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::WaveMotion;

    #[test]
    fn waves_settle_without_resetting_phase() {
        let mut wave = WaveMotion::default();
        wave.advance(0.033, true, false, false, true);
        assert!(wave.surge > 0. && wave.surge < 1.);
        let surge = wave.surge;
        wave.advance(0.033, false, true, true, true);
        assert!(wave.surge > 0. && wave.surge < surge);
        let phase = wave.phase;
        for _ in 0..40 {
            wave.advance(0.033, false, false, false, true);
        }
        assert!(wave.phase > phase);
        let stopped = wave.phase;
        wave.advance(0.033, false, false, false, true);
        assert_eq!(wave.phase, stopped);
        wave.advance(0.033, true, false, false, false);
        assert_eq!(wave.phase, stopped);
        assert_eq!(wave.surge, 1.);
    }
}

// Keep the continuous phase when the handshake settles. The idle scene has
// fixed geometry. A separate path per ribbon gives it a soft luminous center.
pub(super) fn waves(phase: f32, surge: f32, ink: Hsla, intensity: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = bounds.size.width.as_f32();
            let height = bounds.size.height.as_f32();
            let mini = height < 85.;
            let lines = if mini { 14 } else { 48 };
            let steps = if mini { 40 } else { 128 };
            for j in 0..lines {
                let t = j as f32 / (lines - 1) as f32;
                let alpha = (0.045 + 0.32 * (std::f32::consts::PI * t).sin().powi(2)) * intensity;
                let mut path = PathBuilder::stroke(px(if mini { 0.65 } else { 0.85 }));
                for n in 0..=steps {
                    let u = n as f32 / steps as f32;
                    let f = 2. * u - 1.;
                    let d = f.abs();
                    let shift = if f < 0. { phase } else { -phase };
                    let roll = (7.6 * u + t * 2.7 + 0.3 + shift).sin() * 43.
                        + (13. * u - t * 2.7 - 1.4 + shift * 1.12).sin() * 19.
                        + (19. * u + t * 4.1 + shift * 0.78).sin() * 9.;
                    let ripple = (16. * d - 1.38 * phase + t * 4.1).sin() * 20.
                        + (23. * d - phase * 1.75 - t * 3.4).sin() * 12.;
                    let y = ((t - 0.5) * (112. + surge * 30.) + roll + surge * ripple)
                        * (0.67 + 0.33 * d * d);
                    let pt = bounds.origin
                        + point(px(width * u), px(height * (0.5 + 0.44 * (y / 110.).tanh())));
                    if n == 0 {
                        path.move_to(pt)
                    } else {
                        path.line_to(pt)
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, ink.opacity(alpha))
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

impl Main {
    fn power_control(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let blocked = self.power_blocked();
        let lit = if self.settings.renat {
            1.
        } else {
            self.wave.active - self.wave.fault
        };
        let size = if self.narrow { 100. } else { 144. };
        let accent = self.accent();
        let (idle_top, idle_bottom): (Hsla, Hsla) = if light() {
            (c(SURFACE), c(SURFACE_HOVER))
        } else {
            (rgb(0x40403f).into(), rgb(0x222222).into())
        };
        let (top, bottom) = if self.settings.renat {
            (accent, rainbow(0.15))
        } else {
            (
                idle_top.blend(Hsla::from(rgb(0xffbf7c)).alpha(lit)),
                idle_bottom.blend(Hsla::from(rgb(0xf78635)).alpha(lit)),
            )
        };
        let glyph = accent
            .blend(c(ERROR).alpha(self.wave.fault))
            .blend(c(ON_ACCENT).alpha(lit));
        let btn = div()
            .id("power")
            .size(px(size))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(linear_gradient(
                150.,
                linear_color_stop(top, 0.),
                linear_color_stop(bottom, 1.),
            ))
            .shadow(vec![
                BoxShadow::new(
                    px(0.),
                    px(7.),
                    hsla(0., 0., 0., if light() { 0.08 } else { 0.33 }),
                )
                .blur_radius(px(23.)),
                BoxShadow::new(px(0.), px(0.), accent.opacity(0.22 * lit)).blur_radius(px(42.)),
            ])
            .when_some(self.renat_photo(), |s, path| {
                s.child(
                    img(path)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover)
                        .opacity(0.75),
                )
            })
            .when(blocked.is_none(), |s| {
                s.cursor_pointer()
                    .tinted_hover(px(size * 0.5), hsla(0., 0., 1., 0.105))
            })
            .child(icon("power", size * 0.375, glyph))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.power_blocked().is_some() {
                    return;
                }
                if this.running || this.busy {
                    this.action(Command::Stop, "Отключаю…")
                } else {
                    let settings = this.connect_settings();
                    this.action(Command::Start(settings), "Подключаю…")
                }
                cx.notify()
            }));
        why(btn, blocked)
    }

    fn service_panel(&self, cx: &mut Context<Self>) -> Div {
        let enabled = self.healthy() && !self.busy && !self.preview && self.services_rx.is_none();
        let subtitle = if self.services_rx.is_some() {
            "Проверяем доступность по HTTPS…".to_string()
        } else if !self.healthy() {
            "Проверка HTTPS станет доступна после подключения".into()
        } else if let Some(at) = self.services_checked {
            format!(
                "HTTPS через WARP · проверено {} с назад",
                at.elapsed().as_secs()
            )
        } else {
            "HTTPS через WARP · голос и видео проверяются отдельно".into()
        };
        let check =
            lists::tool_button("services", "rotate-cw", "Проверить", enabled, self.accent())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !enabled {
                        return;
                    }
                    this.services.clear();
                    let (tx, rx) = mpsc::channel();
                    this.services_rx = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(features::check_services());
                    });
                    cx.notify()
                }));
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text("Проверка сервисов", 17., TEXT).font_weight(FontWeight::MEDIUM))
                    .child(
                        text(subtitle, 13., MUTED)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis(),
                    ),
            )
            .child(why(
                check,
                (!enabled).then_some(if self.services_rx.is_some() {
                    "Проверка уже идёт"
                } else {
                    "Сначала подключитесь"
                }),
            ));
        let mut services = div()
            .flex()
            .pt(px(if self.narrow { 9. } else { 16. }))
            .border_t_1()
            .border_color(c(BORDER));
        for (i, (name, glyph)) in [
            ("Discord", "service-discord"),
            ("YouTube", "service-youtube"),
            ("Telegram", "service-telegram"),
            ("Meta", "service-meta"),
        ]
        .into_iter()
        .enumerate()
        {
            let result = self
                .services
                .iter()
                .find(|s| self.healthy() && !self.busy && s.name == name);
            let (detail, mark) = match result {
                Some(s) if s.ok => (s.detail.clone(), OK),
                Some(_) => ("Нет ответа".to_string(), ERROR),
                None if self.services_rx.is_some() => ("Проверка…".to_string(), WARN),
                None => ("Нет данных".to_string(), MUTED),
            };
            let tile = div()
                .id(("service", i))
                .flex()
                .items_center()
                .gap(px(if self.narrow { 8. } else { 12. }))
                .flex_1()
                .min_w_0()
                .when(i != 0, |s| {
                    s.pl(px(if self.narrow { 10. } else { 22. }))
                        .border_l_1()
                        .border_color(c(BORDER))
                })
                .child(
                    div()
                        .size(px(if self.narrow { 34. } else { 38. }))
                        .rounded(px(11.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(c(SURFACE_HOVER))
                        .border_1()
                        .border_color(c(BORDER))
                        .child(icon(glyph, 22., c(TEXT))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(px(2.))
                        .child(text(name, 14., TEXT).font_weight(FontWeight::MEDIUM))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(dot(c(mark), 6.))
                                .child(text(detail, 13., MUTED)),
                        ),
                );
            services = services.child(tile.when_some(result.filter(|s| !s.ok), |s, r| {
                let detail = r.detail.clone();
                s.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(detail.clone()).build(window, cx)
                })
            }));
        }
        card()
            .flex_none()
            .rounded(px(18.))
            .px(px(if self.narrow { 16. } else { 24. }))
            .py(px(if self.narrow { 11. } else { 17. }))
            .gap(px(if self.narrow { 9. } else { 16. }))
            .child(header)
            .child(services)
    }

    fn profile_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ping = if self.healthy() {
            self.checks[2]
                .0
                .rsplit('·')
                .next()
                .unwrap_or("—")
                .trim()
                .to_owned()
        } else {
            "—".into()
        };
        let name = if self.settings.custom {
            "Свои аргументы winws".to_owned()
        } else {
            self.catalog.profiles[self.settings.strategy].name.clone()
        };
        div()
            .id("profile-summary")
            .w_full()
            .h(px(if self.narrow { 60. } else { 80. }))
            .flex_none()
            .flex()
            .items_center()
            .gap_4()
            .px(px(24.))
            .rounded_b(px(18.))
            .bg(c(TEXT).opacity(0.035))
            .border_t_1()
            .border_color(c(BORDER))
            .cursor_pointer()
            .tinted_hover(
                Corners {
                    bottom_left: px(18.),
                    bottom_right: px(18.),
                    ..Default::default()
                },
                c(TEXT).opacity(if light() { 0.065 } else { 0.075 }),
            )
            .child(icon("layout-grid", 22., c(MUTED)))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(3.))
                    .child(text("Профиль WARP", 13., MUTED))
                    .child(
                        text(name, 16., TEXT)
                            .font_weight(FontWeight::MEDIUM)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(
                        "signal",
                        19.,
                        c(if self.healthy() { OK } else { MUTED }),
                    ))
                    .child(text("Пинг", 13., MUTED))
                    .child(text(ping, 15., TEXT).font_weight(FontWeight::MEDIUM)),
            )
            .child(
                div()
                    .size(px(32.))
                    .rounded(px(9.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(c(BORDER))
                    .bg(c(SURFACE_HOVER))
                    .child(icon("chevrons-up-down", 17., c(MUTED))),
            )
            .on_click(cx.listener(|this, _, window, cx| this.open_profiles(window, cx)))
    }
    pub(super) fn home(&self, cx: &mut Context<Self>) -> Div {
        let ink = c(MUTED)
            .blend(self.accent().alpha(self.wave.active))
            .blend(c(ERROR).alpha(self.wave.fault));
        let tight = self.narrow;
        let focus = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap(px(if tight { 4. } else { 8. }))
            .when(!self.settings.renat, |s| {
                s.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top_0()
                        .h(relative(0.76))
                        .child(waves(
                            self.wave.phase,
                            self.wave.surge,
                            ink,
                            0.65 + 0.35 * self.wave.active + 0.15 * self.wave.surge,
                        )),
                )
            })
            .child(self.power_control(cx))
            .child(
                text(self.title(), if tight { 22. } else { 29. }, TEXT)
                    .mt(px(if tight { 4. } else { 14. }))
                    .line_height(px(if tight { 26. } else { 36. }))
                    .max_w(relative(0.94))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::MEDIUM),
            );
        let mut detail = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .h(px(if tight { 24. } else { 30. }))
            .gap_1()
            .flex_none();
        if self.busy {
            let (hint, progress) = if let Some((n, total, failed)) = self.batch {
                (
                    format!("Проверено {n} из {total} · без ответа {failed}"),
                    n as f32 / total.max(1) as f32,
                )
            } else if let Some((n, total, label)) = &self.stage {
                (label.clone(), *n as f32 / (*total).max(1) as f32)
            } else {
                ("Нажмите, чтобы отменить".into(), 0.)
            };
            detail =
                detail
                    .child(text(hint, 13., MUTED))
                    .child(
                        div()
                            .w(px(250.))
                            .child(progress_bar(progress, 4., self.accent())),
                    )
        } else if self.healthy() {
            let s = self
                .connected_since
                .map(|at| at.elapsed().as_secs())
                .unwrap_or_default();
            detail = detail.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("timer", 16., c(MUTED)))
                    .child(
                        text(
                            format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
                            15.,
                            MUTED,
                        )
                        .font_family(MONO),
                    ),
            )
        } else {
            let hint = if self.running {
                "Нажмите, чтобы отключиться"
            } else if self.settings.renat {
                "Нажмите, чтобы могать"
            } else {
                "Нажмите, чтобы подключиться"
            };
            detail = detail.child(text(hint, 14., MUTED));
        }
        let hero = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(if tight { 235. } else { 312. }))
            .rounded(px(19.))
            .overflow_hidden()
            .bg(tile_fill())
            .border_1()
            .border_color(c(BORDER))
            .child(focus.child(detail))
            .child(self.profile_strip(cx));
        let mut checks = div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(30.))
            .flex_none()
            .h(px(if tight { 24. } else { 33. }));
        for (i, (name, glyph)) in [
            ("Компоненты", "package"),
            ("Профиль WARP", "badge-check"),
            ("Туннель", "shield-check"),
        ]
        .into_iter()
        .enumerate()
        {
            let (detail, ok) = &self.checks[i];
            let detail = detail.clone();
            checks = checks.child(
                div()
                    .id(("status", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(
                        if i == 2 && !*ok {
                            "circle-dashed"
                        } else {
                            glyph
                        },
                        17.,
                        c(if *ok {
                            OK
                        } else if self.running && !self.busy {
                            ERROR
                        } else {
                            MUTED
                        }),
                    ))
                    .child(text(name, 13., MUTED))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(detail.clone()).build(window, cx)
                    }),
            );
        }
        let mut body = div()
            .flex()
            .flex_col()
            .min_h_full()
            .px(px(if tight { 16. } else { 27. }))
            .py(px(if tight { 10. } else { 20. }))
            .gap(px(if tight { 10. } else { 16. }))
            .child(hero);
        if let Some(warning) = &self.vless_warning {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .p_2()
                    .gap_2()
                    .bg(c(WARN).opacity(0.10))
                    .rounded(px(9.))
                    .child(icon("triangle-alert", 17., c(WARN)))
                    .child(text(warning.clone(), 13., TEXT).flex_1()),
            )
        }
        div().size_full().child(
            div()
                .id("home-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(body.child(self.service_panel(cx)).child(checks)),
        )
    }
}

//! Animate the paint layer only. Hit areas and text metrics stay fixed.
use super::*;
use gpui_kit::base::{transition, Transition};

fn curve(ms: u64, overshoot: f32) -> Transition {
    Transition::new(Duration::from_millis(ms)).ease(move |t| {
        let u = t - 1.;
        1. + u * u * ((overshoot + 1.) * u + overshoot)
    })
}

// Use the same hit-testing as GPUI's native hover. The overlay never
// captures mouse events, so the parent keeps its normal click and tooltip.
fn pointer(id: &ElementId, hit: Hitbox, window: &mut Window, cx: &mut App) -> (bool, bool) {
    let hovered = !window.last_input_was_touch() && hit.is_hovered(window);
    let pressed = window.use_keyed_state(id.clone(), cx, |_, _| false);
    if !window.is_window_active() && *pressed.read(cx) {
        pressed.update(cx, |value, _| *value = false);
    }
    let down = *pressed.read(cx) && hit.is_hovered(window);
    let view = window.current_view();
    let hit_id = hit.id;
    window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && hovered != hit_id.is_hovered(window) {
            cx.notify(view);
        }
    });
    let press = pressed.clone();
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && e.button == MouseButton::Left
            && hit_id.is_hovered(window)
        {
            press.update(cx, |value, cx| {
                *value = true;
                cx.notify();
            });
        }
    });
    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && e.button == MouseButton::Left && *pressed.read(cx) {
            pressed.update(cx, |value, cx| {
                *value = false;
                cx.notify();
            });
        }
    });
    (hovered, down)
}

fn hitbox(bounds: Bounds<Pixels>, window: &mut Window, _: &mut App) -> Option<Hitbox> {
    bounds
        .intersects(&window.content_mask().bounds)
        .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal))
}

fn hover_amount(id: &ElementId, over: bool, window: &mut Window, cx: &mut App) -> f32 {
    transition(
        (id.clone(), "hover"),
        u8::from(over) as f32,
        curve(if over { 150 } else { 190 }, 0.),
        window,
        cx,
    )
}

// A single rounded fill sits between the control surface and its content.
// Its opacity changes on hover; its geometry and the text never move.
pub(super) trait HoverFeedback {
    fn soft_hover(self, radius: f32) -> Self;
    fn tinted_hover(self, radius: impl Into<Corners<Pixels>>, tint: Hsla) -> Self;
}

impl HoverFeedback for Stateful<Div> {
    fn soft_hover(self, radius: f32) -> Self {
        self.tinted_hover(
            px(radius),
            c(TEXT).opacity(if light() { 0.065 } else { 0.075 }),
        )
    }

    fn tinted_hover(mut self, radius: impl Into<Corners<Pixels>>, tint: Hsla) -> Self {
        let radius = radius.into();
        let id = self
            .interactivity()
            .element_id
            .clone()
            .expect("stateful control id");
        self.relative().child(
            canvas(hitbox, move |bounds, hit, window, cx| {
                let Some(hit) = hit else { return };
                let (over, pressed) = pointer(&id, hit, window, cx);
                let hover = hover_amount(&id, over, window, cx);
                let press = transition(
                    (id, "press"),
                    u8::from(pressed) as f32,
                    curve(if pressed { 65 } else { 140 }, 0.),
                    window,
                    cx,
                );
                if hover > 0.001 || press > 0.001 {
                    let alpha = tint.a * hover * (1. - press) + 0.13 * press;
                    let color = tint.blend(hsla(0., 0., 0., press)).alpha(alpha);
                    window.paint_quad(fill(bounds, color).corner_radii(radius));
                }
            })
            .absolute()
            .inset_0(),
        )
    }
}

pub(super) fn toggle(
    id: impl Into<ElementId>,
    on: bool,
    enabled: bool,
    accent: Hsla,
) -> Stateful<Div> {
    let id = id.into();
    let track = div()
        .id(id.clone())
        .relative()
        .w(px(40.))
        .h(px(24.))
        .flex_none()
        .child(
            canvas(hitbox, move |bounds, hit, window, cx| {
                let Some(hit) = hit else { return };
                let (over, pressed) = if enabled {
                    pointer(&id, hit, window, cx)
                } else {
                    (false, false)
                };
                let position = transition(
                    (id.clone(), "position"),
                    u8::from(on) as f32,
                    curve(420, 2.6),
                    window,
                    cx,
                );
                let squeeze = transition(
                    (id.clone(), "press"),
                    u8::from(pressed && !cx.reduce_motion()) as f32,
                    curve(190, 0.8),
                    window,
                    cx,
                );
                let hover = hover_amount(&id, over, window, cx);
                let k = position.clamp(0., 1.);
                let track = c(SURFACE_HOVER)
                    .blend(accent.opacity(k))
                    .blend(c(TEXT).opacity(hover * 0.085));
                let edge = c(BORDER)
                    .blend(c(TEXT).opacity(hover * 0.14))
                    .blend(accent.opacity(k));
                window.paint_quad(quad(
                    bounds,
                    px(12.),
                    track,
                    px(1.),
                    edge,
                    BorderStyle::default(),
                ));
                let size = size(
                    px(16.) * (1. + 0.3 * squeeze),
                    px(16.) * (1. - 0.2 * squeeze),
                );
                let center = bounds.center() + point(px(16.) * (position - 0.5), px(0.));
                let knob = Bounds::centered_at(center, size);
                let color = c(MUTED).blend(c(ON_ACCENT).opacity(k));
                window.paint_quad(fill(knob, color).corner_radii(size.height * 0.5));
            })
            .absolute()
            .inset_0(),
        );
    if enabled {
        track.cursor_pointer()
    } else {
        track.opacity(0.45)
    }
}

pub(super) fn dock_indicator(index: usize) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let t = transition("dock-selection", index as f32, curve(260, 0.), window, cx);
            let slot = bounds.size.width / 3.;
            let rect = Bounds::new(
                bounds.origin + point(slot * t + (slot - px(180.)) * 0.5, px(0.)),
                size(px(180.), bounds.size.height),
            );
            window.paint_quad(quad(
                rect,
                px(12.),
                linear_gradient(
                    125.,
                    linear_color_stop(c(SURFACE_HOVER), 0.),
                    linear_color_stop(c(SURFACE), 1.),
                ),
                px(1.),
                c(BORDER).opacity(0.75),
                BorderStyle::default(),
            ));
        },
    )
    .absolute()
    .inset_0()
}

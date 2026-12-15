//! Pointer navigation in the document viewport. Keep the toolbar and Find
//! outside this handler so text entry and toolbar clicks work as usual.
use super::*;
use gpui::{
    CursorStyle, MouseMoveEvent, Pixels, Point, ScrollDelta, ScrollEvent, prelude::FluentBuilder,
};

#[derive(Default)]
pub(super) struct Navigation {
    observing: bool,
    space: bool,
    grab: Option<Point<Pixels>>,
}

impl PdfView {
    // Center small pages. A negative margin would make the left edge
    // of an oversized page unreachable even at scroll offset zero.
    pub(super) fn page_margin(&self, width: f32) -> f32 {
        ((f32::from(self.scroll.bounds().size.width) - width) * 0.5).max(0.0)
    }

    pub(super) fn set_space(&mut self, held: bool, cx: &mut Context<Self>) {
        if held != self.nav.space {
            self.nav.space = held;
            self.nav.grab = None;
            cx.notify();
        }
    }

    pub(super) fn viewport(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        if !self.nav.observing {
            self.nav.observing = true;
            cx.on_blur(&self.focus, window, |this, _, cx| this.set_space(false, cx))
                .detach();
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.set_space(false, cx);
                }
            })
            .detach();
        }

        // Recompute fit and centering once the split's new bounds are known.
        let previous = self.scroll.bounds().size;
        let id = cx.entity_id();
        div()
            .on_paint(move |bounds, window, _| {
                if bounds.size != previous {
                    window.on_next_frame(move |_, cx| cx.notify(id));
                }
            })
            .id("pdf-scroll")
            .size_full()
            // Track bounds and clamp offsets, but handle wheel input here so
            // Ctrl+wheel never also moves the document by a line.
            .overflow_hidden()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(Self::wheel))
            .when(self.nav.space, |view| {
                view.cursor(if self.nav.grab.is_some() {
                    CursorStyle::ClosedHand
                } else {
                    CursorStyle::OpenHand
                })
                .capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if ev.button == MouseButton::Left {
                        this.nav.grab = Some(ev.position - this.scroll.offset());
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if let Some(grab) = this.nav.grab {
                        this.scroll.set_offset(ev.position - grab);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::end_pan))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_pan))
            })
    }

    fn end_pan(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.nav.grab.take().is_some() {
            cx.notify();
        }
    }

    fn wheel(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let offset = self.scroll.offset();
        if !ev.modifiers.control {
            self.scroll
                .set_offset(offset + ev.delta.pixel_delta(window.line_height()));
            cx.notify();
            return;
        }
        // A newly opened mod can leave focus on its containing window.
        // Let zoom lead straight into Space+drag without taking input from
        // a terminal or editor that has keyboard focus.
        if self.focus.within_focused(window, cx) && !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let steps = match ev.delta {
            ScrollDelta::Lines(d) => d.y.clamp(-1.0, 1.0),
            ScrollDelta::Pixels(d) => f32::from(d.y) / 100.0,
        };
        let zoom = (self.zoom * ZOOM_STEP.powf(steps)).clamp(MIN_ZOOM, MAX_ZOOM);
        if (zoom - self.zoom).abs() < 0.001 || self.dims.is_empty() {
            return;
        }

        // Only pages scale. The gap between pages and the padding stay fixed.
        let bounds = self.scroll.bounds();
        let cursor = ev.position - bounds.origin;
        let old_width = self.page_width();
        let x = f32::from(cursor.x - offset.x) - self.page_margin(old_width);
        let y = f32::from(cursor.y - offset.y);
        let page = current_page(&self.dims, old_width, y);
        let local_y = y - page_top_y(&self.dims, old_width, page);
        self.set_zoom(zoom, cx);
        let width = self.page_width();
        let ratio = width / old_width;
        let top = page_top_y(&self.dims, width, page);
        self.scroll.set_offset(point(
            cursor.x - px(self.page_margin(width) + x * ratio),
            cursor.y - px(top + local_y * ratio),
        ));
    }
}

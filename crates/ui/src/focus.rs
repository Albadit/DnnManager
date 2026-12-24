//! Moving through the window with the keyboard alone: Tab / Shift+Tab go from control to control, Enter or Space press
//! the one with the focus, a ring shows which one that is, and a dialog or menu that is open keeps the focus inside it.
//!
//! GPUI 0.2.2 has the parts but uses none of them by itself: a div with `tab_index` is a tab stop, `focus_next` /
//! `focus_prev` walk the tab stops in the order they were painted (wrapping at the ends), and a focused element with
//! `on_click` is clicked when Enter or Space comes up (`div.rs`, the `KeyUpEvent` listener under `is_focused`). This
//! module binds the keys, gives every control the same tab stop and ring ([`focusable`]), and keeps track of the
//! layers that hold the focus ([`trap`]); the workspace handles [`FocusNext`] / [`FocusPrevious`] with [`move_focus`]
//! and calls [`begin_frame`] as it draws.
//!
//! The ring shows only while the keyboard is being used - from a Tab or a key press on a control until the next mouse
//! press - as in Windows and the browsers. A mouse press clicks a control without moving the focus to it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, Bounds, ClickEvent, Div, ElementId, FocusHandle, Global, InteractiveElement, KeyBinding, NoAction,
    ParentElement, Pixels, Point, ScrollHandle, Stateful, WeakFocusHandle, Window, actions, canvas, point, prelude::*,
};

use crate::px;
use crate::theme::Theme;

actions!(focus, [FocusNext, FocusPrevious, RevealFocused]);

/// The key context of a control with the focus ([`focusable`]): deeper than any page's or dialog's, so Enter and
/// Space press the control and nothing else.
pub const CONTROL_CONTEXT: &str = "Control";

/// Tab and Shift+Tab everywhere; Enter and Space left to the focused control. A binding wins over the key handlers
/// below it, so a view that needs Tab itself (the terminal) binds it to `NoAction` in its own context.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
        // GPUI clicks the focused control as Enter or Space comes up. `NoAction` here keeps the key down from also
        // running a shallower binding - the projects table's Enter (open the row), the guide's Enter (Next).
        KeyBinding::new("enter", NoAction, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", NoAction, Some(CONTROL_CONTEXT)),
    ]);
}

/// Whether the focus was last moved with the keyboard - the ring shows while it was.
#[derive(Default)]
struct KeyboardFocus(bool);

impl Global for KeyboardFocus {}

/// Whether focus rings show: the keyboard moved the focus last, not a mouse press.
pub fn keyboard_focus(cx: &App) -> bool {
    cx.try_global::<KeyboardFocus>().is_some_and(|k| k.0)
}

/// Starts or ends showing focus rings (a Tab starts it, a mouse press ends it), drawing the window again when it
/// changes so every ring appears or goes.
pub fn set_keyboard_focus(on: bool, window: &mut Window, cx: &mut App) {
    if keyboard_focus(cx) != on {
        cx.set_global(KeyboardFocus(on));
        window.refresh();
    }
}

/// A control the keyboard can reach: a tab stop (in the order it is drawn), pressed by Enter or Space through its
/// `on_click`, with the focus ring while the keyboard is in use - its 1 px border in the focus colour. For a control
/// with a border of its own (a button, a check box); [`focusable_bare`] for one without.
pub fn focusable(element: Stateful<Div>, cx: &App) -> Stateful<Div> {
    focusable_ring(element, Theme::get(cx).colors.focus_border, cx)
}

/// [`focusable`] with the ring in `ring` - a filled button's on-accent colour, which shows against the accent fill.
///
/// The ring is the border, not a shadow spread past the control: GPUI 0.2.2's Windows shadow shader integrates the
/// shadow over its blur, so one with no blur (a crisp ring) draws nothing (`shaders.hlsl`, `shadow_fragment`).
pub fn focusable_ring(element: Stateful<Div>, ring: gpui::Hsla, cx: &App) -> Stateful<Div> {
    tab_stop(element, cx).when(keyboard_focus(cx), |d| d.focus(move |s| s.border_color(ring)))
}

/// [`focusable`] for a control drawn without a border or background (an icon button, a tab, a link, a menu row): it
/// gets a transparent 1 px border - call this before setting a border of its own - and, while focused, the focus
/// colour on it and the hover fill inside.
pub fn focusable_bare(element: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let c = Theme::get(cx).colors;
    let (ring, fill) = (c.focus_border, c.hover_bg);
    tab_stop(element, cx)
        .border_1()
        .border_color(gpui::transparent_black())
        .when(keyboard_focus(cx), |d| d.focus(move |s| s.border_color(ring).bg(fill)))
}

fn tab_stop(element: Stateful<Div>, cx: &App) -> Stateful<Div> {
    revealed(element, cx)
        .tab_index(0)
        .key_context(CONTROL_CONTEXT)
        // A mouse press clicks it but leaves the focus where it was (GPUI would move it here: its focusing listener
        // runs after this one and skips a press whose default is prevented) - the projects table keeps the arrow keys
        // when a row's check box is clicked, a field keeps its caret when a button beside it is.
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
        // Pressed from the keyboard: the rings stay on.
        .on_click(|e: &ClickEvent, window, cx| {
            if e.is_keyboard() {
                set_keyboard_focus(true, window, cx);
            }
        })
}

/// Put once in the window: notes what has the focus in each frame drawn, for [`after_frame`]; and a mouse press anywhere ends the keyboard's rings. Listened for in the capture phase, before
/// any element can stop it, and without a hitbox, so a popup over everything doesn't hide the press from it.
pub fn watch_mouse() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, cx| {
            let focused = window.focused(cx).map(|f| f.downgrade());
            LAYERS.with(|l| l.borrow_mut().drawn = focused);
            window.on_mouse_event(|_: &gpui::MouseDownEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    set_keyboard_focus(false, window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

// --- Layers that hold the focus: dialogs, prompts, menus, Settings ---

/// The layers drawn last and those the last check saw, and where each one gives the focus back when it closes.
#[derive(Default)]
struct Layers {
    /// Painted in the last frame, bottom to top.
    painted: Vec<FocusHandle>,
    /// What the last check ([`after_frame`]) saw painted - not the frame before: GPUI may draw twice before the
    /// check runs, and a menu shut in the first of them would never be seen to close.
    checked: Vec<FocusHandle>,
    /// Each open layer's way back: the control that had the focus before it opened.
    back: Vec<(FocusHandle, WeakFocusHandle)>,
    /// What had the focus at the last check - for a layer that takes the focus itself as it opens (Settings its
    /// search), the way back to what had it before.
    last: Option<WeakFocusHandle>,
    /// What had the focus as the last frame was drawn ([`watch_mouse`]) - see [`after_frame`].
    drawn: Option<WeakFocusHandle>,
    /// The window's own focus (the workspace's), where the focus goes when it has nowhere else.
    root: Option<FocusHandle>,
    /// Whether this frame's check ([`after_frame`]) is waiting to run.
    checking: bool,
}

thread_local! {
    static LAYERS: RefCell<Layers> = RefCell::new(Layers::default());
    /// The inert regions drawn in the last frame ([`inert`]).
    static INERT: RefCell<Vec<FocusHandle>> = const { RefCell::new(Vec::new()) };
}

/// Makes `element` inert while it is drawn - a page that can't be used now: Tab and Shift+Tab pass over its controls,
/// and the focus leaves it if it was inside. (The mouse is the caller's: an occluding layer over it.)
pub fn inert<E: InteractiveElement + ParentElement>(element: E, handle: &FocusHandle) -> E {
    let marked = handle.clone();
    element
        .track_focus(handle)
        .child(canvas(|_, _, _| {}, move |_, _, _, _| INERT.with(|r| r.borrow_mut().push(marked))).absolute().size_0())
}

/// Whether the focus is inside an inert region.
fn in_inert(window: &Window, cx: &App) -> bool {
    INERT.with(|r| r.borrow().iter().any(|h| h.contains_focused(window, cx)))
}

/// Makes `element` a layer that holds the focus while it is drawn - a dialog, a prompt, a menu: Tab and Shift+Tab go
/// round its controls only, the focus moves into it when it opens (onto its first control while the keyboard is in
/// use, unless it took the focus itself), and back to where it was when it closes. The topmost layer drawn wins. Its
/// children are added after this, so what is drawn in the layer knows it is ([`layer_drawn`]).
pub fn trap<E: InteractiveElement + ParentElement>(element: E, handle: &FocusHandle) -> E {
    let marked = handle.clone();
    element.track_focus(handle).child(
        // Painted with the layer - after what is under it, a menu's after everything - so the order is the screen's.
        canvas(|_, _, _| {}, move |_, _, _, _| LAYERS.with(|l| l.borrow_mut().painted.push(marked)))
            .absolute()
            .size_0(),
    )
}

/// The layer being drawn into, while the window is painted: [`trap`] notes each before its children.
pub(crate) fn layer_drawn() -> Option<WeakFocusHandle> {
    LAYERS.with(|l| l.borrow().painted.last().map(|f| f.downgrade()))
}

/// Whether a layer lies over what was drawn in `layer` (None: in the window itself).
pub(crate) fn covered(layer: Option<&WeakFocusHandle>) -> bool {
    LAYERS.with(|l| l.borrow().checked.last() != layer.and_then(|w| w.upgrade()).as_ref())
}

/// Called as the window is drawn, before the layers are: starts this frame's list, and checks it once it is on
/// screen - a layer that opened takes the focus, one that closed gives it back. `root` is the window's own focus.
pub fn begin_frame(root: &FocusHandle, window: &mut Window) {
    let schedule = LAYERS.with(|l| {
        let mut l = l.borrow_mut();
        l.painted.clear();
        INERT.with(|r| r.borrow_mut().clear());
        l.root = Some(root.clone());
        !std::mem::replace(&mut l.checking, true)
    });
    if schedule {
        // At the start of the next frame the one drawn now is GPUI's rendered frame: its tab stops and focus tree.
        window.on_next_frame(after_frame);
    }
}

/// The layers on screen against those the last check saw: one that closed gives the focus back, one that opened
/// takes it.
fn after_frame(window: &mut Window, cx: &mut App) {
    let focused = window.focused(cx);
    // Focused since that frame was drawn: what a click opens - the palette's box - isn't in it yet and would look
    // stranded, its focus taken away before it is ever seen. The focus made the window draw again; that frame's own
    // check does the work.
    if focused.is_some()
        && LAYERS.with(|l| {
            let mut l = l.borrow_mut();
            let moved = l.drawn.as_ref().and_then(|w| w.upgrade()) != focused;
            if moved {
                l.checking = false;
            }
            moved
        })
    {
        return;
    }
    let (opened, closed, root) = LAYERS.with(|l| {
        let mut l = l.borrow_mut();
        l.checking = false;
        let opened: Vec<FocusHandle> = l.painted.iter().filter(|h| !l.checked.contains(h)).cloned().collect();
        let closed: Vec<FocusHandle> = l.checked.iter().filter(|h| !l.painted.contains(h)).cloned().collect();
        l.checked = l.painted.clone();
        (opened, closed, l.root.clone())
    });
    // Whether the focus is on nothing that is drawn: its element gone (GPUI keeps a removed element's handle a frame
    // longer, so `focused` isn't None yet - but the window's tree no longer holds it), or on the window itself.
    let stranded = match (&focused, &root) {
        (None, _) => true,
        (Some(f), Some(root)) => f == root || !root.contains_focused(window, cx),
        (Some(_), None) => false,
    };
    // Closed: back to the control that opened it, when the focus was left stranded - while the keyboard is in use.
    // The mouse leaves it where it is.
    let mut returned = None;
    for layer in &closed {
        let back = LAYERS.with(|l| {
            let mut l = l.borrow_mut();
            let at = l.back.iter().position(|(h, _)| h == layer)?;
            l.back.remove(at).1.upgrade()
        });
        if let Some(back) = back {
            if (stranded || focused.as_ref() == Some(layer)) && keyboard_focus(cx) {
                window.focus(&back);
            }
            // Handed on to a layer opening as this one shuts (a menu item that opened Settings).
            returned = Some(back);
        }
    }
    // Opened: the focus goes into it - onto its first control while the keyboard is in use. Its way back: that of a
    // layer that closed just now (a menu whose item opened this), else what had the focus - still, or at the last
    // check when the layer took it itself.
    let last = LAYERS.with(|l| l.borrow().last.as_ref().and_then(|w| w.upgrade()));
    for layer in &opened {
        let inside = layer.contains_focused(window, cx);
        let current = (!inside && !stranded).then(|| focused.clone()).flatten();
        let back = returned.clone().or(current).or(last.clone());
        if let Some(back) = back.filter(|b| b != layer) {
            LAYERS.with(|l| l.borrow_mut().back.push((layer.clone(), back.downgrade())));
        }
        // Not away from one drawn over it that opened with it (the palette, pressed as Settings opens).
        let over = opened.iter().skip_while(|l| *l != layer).any(|l| l.contains_focused(window, cx));
        if !inside && !over {
            window.focus(layer);
            if keyboard_focus(cx) {
                move_focus(true, window, cx);
            }
        }
    }
    // Nothing drawn has the focus - its element gone - or it is in a region gone inert: the keys go to the window
    // again (GPUI would send them nowhere, and Tab would start again from the top).
    if let Some(root) = root.as_ref()
        && (!root.contains_focused(window, cx) || in_inert(window, cx))
    {
        window.focus(root);
    }
    // Where the focus is now, for the next layer to open - not while one is opening (it has the focus already).
    if opened.is_empty() {
        let now = window.focused(cx).filter(|f| Some(f) != root.as_ref()).map(|f| f.downgrade());
        LAYERS.with(|l| l.borrow_mut().last = now);
    }
}

thread_local! {
    /// Where the control with the focus is in the window, while [`RevealFocused`] goes up from it.
    static REVEALED: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// Lets the scroll areas around `element` bring it into view when Tab moves the focus to it: [`RevealFocused`] starts
/// at the focused element, which says where it is. [`focusable`] does it; for an element with a focus handle of its own.
/// Nothing is added while the keyboard isn't in use.
pub fn revealed<E: InteractiveElement + ParentElement + Styled>(element: E, cx: &App) -> E {
    if !keyboard_focus(cx) {
        return element;
    }
    let place = Rc::new(Cell::new(Bounds::default()));
    let measured = place.clone();
    element.child(canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {}).absolute().inset_0()).on_action(
        move |_: &RevealFocused, _, cx| {
            REVEALED.set(Some(place.get()));
            cx.propagate();
        },
    )
}

/// How far what is in `view` has to move for the focused control to be seen, for an element that scrolls by itself;
/// zero when it is. It is taken as moved from then on, for the areas further out.
pub fn reveal_in(view: Bounds<Pixels>) -> Point<Pixels> {
    let Some(at) = REVEALED.get() else { return Point::default() };
    // The start wins when the control is larger than the view.
    let along = |start: Pixels, end: Pixels, first: Pixels, last: Pixels| {
        let room = px(8.0);
        if start - room < first {
            first - start + room
        } else if end + room > last {
            (last - end - room).max(first - start + room)
        } else {
            px(0.0)
        }
    };
    let by = point(
        along(at.left(), at.right(), view.left(), view.right()),
        along(at.top(), at.bottom(), view.top(), view.bottom()),
    );
    REVEALED.set(Some(Bounds { origin: at.origin + by, ..at }));
    by
}

/// `element`, scrolled by `handle`, with the control Tab moves to kept in view.
pub fn reveals(element: Stateful<Div>, handle: &ScrollHandle) -> Stateful<Div> {
    let scroll = handle.clone();
    element.track_scroll(handle).on_action(move |_: &RevealFocused, window, cx| {
        let (by, old, max) = (reveal_in(scroll.bounds()), scroll.offset(), scroll.max_offset());
        let offset = point((old.x + by.x).clamp(-max.width, px(0.0)), (old.y + by.y).clamp(-max.height, px(0.0)));
        if offset != old {
            scroll.set_offset(offset);
            window.refresh();
        }
        cx.propagate();
    })
}

/// `content` scrolling up and down, with the control Tab moves to kept in view. For an area without a scroll handle of
/// its own; [`reveals`] for one with.
#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    content: Div,
}

pub fn scroll_area(id: impl Into<ElementId>, content: Div) -> ScrollArea {
    ScrollArea { id: id.into(), content }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window.use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::new()).read(cx).clone();
        reveals(self.content.id(self.id).overflow_y_scroll(), &handle)
    }
}

/// Tab (`forward`) or Shift+Tab: the next or previous control - inside the topmost layer while one is open, round the
/// whole window otherwise - with the rings on.
pub fn move_focus(forward: bool, window: &mut Window, cx: &mut App) {
    set_keyboard_focus(true, window, cx);
    // Once the frame with the focus in its new place is drawn: the callbacks run before their frame's draw.
    window.on_next_frame(|window, _| {
        window.on_next_frame(|window, cx| window.dispatch_action(Box::new(RevealFocused), cx));
    });
    let layer = LAYERS.with(|l| l.borrow().painted.last().cloned());
    let mut first: Option<FocusHandle> = None;
    // GPUI walks every tab stop of the window; past the ones outside the layer until one inside it (or round once).
    for _ in 0..10_000 {
        if forward {
            window.focus_next();
        } else {
            window.focus_prev();
        }
        let now = window.focused(cx);
        // A control of the open layer (or of the window), not in an inert region.
        if layer.as_ref().is_none_or(|l| l.contains_focused(window, cx)) && !in_inert(window, cx) {
            return;
        }
        if now.is_none() || now == first {
            // No control to go to: the layer itself, or the window.
            let fallback = layer.clone().or_else(|| LAYERS.with(|l| l.borrow().root.clone()));
            if let Some(fallback) = fallback {
                window.focus(&fallback);
            }
            return;
        }
        if first.is_none() {
            first = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use dnnm_application::settings::{Density, ThemeChoice};
    use gpui::{Context, Render, TestAppContext, VisualTestContext, div};

    use super::*;

    /// A window with one layer that can be open, holding one field.
    struct Page {
        root: FocusHandle,
        layer: FocusHandle,
        field: FocusHandle,
        open: bool,
        /// Of a control in the window, and of one in the layer.
        anchors: [crate::Anchor; 2],
    }

    impl Render for Page {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            begin_frame(&self.root, window);
            let layer = self.open.then(|| {
                trap(div(), &self.layer).child(div().track_focus(&self.field).child(self.anchors[1].measure()))
            });
            div().track_focus(&self.root).child(watch_mouse()).child(self.anchors[0].measure()).children(layer)
        }
    }

    fn open_page(cx: &mut TestAppContext) -> (gpui::Entity<Page>, &mut VisualTestContext) {
        let (page, cx) = cx.add_window_view(|window, cx| {
            let (root, layer, field) = (cx.focus_handle(), cx.focus_handle(), cx.focus_handle());
            window.focus(&root);
            Page { root, layer, field, open: false, anchors: Default::default() }
        });
        cx.run_until_parked();
        (page, cx)
    }

    /// What a click that opens the layer does: the field takes the focus before it is drawn.
    fn open_layer(page: &gpui::Entity<Page>, window: &mut Window, cx: &mut App) {
        page.update(cx, |p, cx| {
            p.open = true;
            window.focus(&p.field);
            cx.notify();
        });
    }

    /// Twenty 40 px controls in a 200 px high area.
    struct Scrolled(FocusHandle, ScrollHandle);

    impl Render for Scrolled {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            begin_frame(&self.0, window);
            let controls = (0..20usize).map(|i| focusable_bare(div().id(i), cx).flex_none().h(gpui::px(40.0)));
            div().track_focus(&self.0).child(
                reveals(div().id("area"), &self.1)
                    .flex()
                    .flex_col()
                    .h(gpui::px(200.0))
                    .overflow_y_scroll()
                    .children(controls),
            )
        }
    }

    #[gpui::test]
    fn tab_scrolls_to_the_control_it_moves_to(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::new(ThemeChoice::Dark, gpui::WindowAppearance::Dark, 13, Density::Default))
        });
        let (page, cx) = cx.add_window_view(|_, cx| Scrolled(cx.focus_handle(), ScrollHandle::new()));
        let scroll = page.read_with(cx, |p, _| p.1.clone());
        let mut tab = |forward| {
            cx.update(|window, cx| move_focus(forward, window, cx));
            cx.run_until_parked();
            // What the window does with its next frame; the test window has none.
            cx.update(|window, cx| window.dispatch_action(Box::new(RevealFocused), cx));
            cx.run_until_parked();
            f32::from(scroll.offset().y)
        };
        assert_eq!(tab(true), 0.0, "the first control is in view");
        let after_ten = (0..9).map(|_| tab(true)).last().unwrap();
        assert_eq!(after_ten, -207.0, "the tenth control, 400 px down less its border, and the 8 px under it");
        assert_eq!(tab(false), -207.0, "still in view: nothing moves");
        assert_eq!((0..8).map(|_| tab(false)).last(), Some(0.0), "back at the first");
        assert_eq!(tab(false), -600.0, "round to the last one, at the very end");
    }

    #[gpui::test]
    fn a_field_focused_as_its_layer_opens_keeps_the_focus(cx: &mut TestAppContext) {
        let (page, cx) = open_page(cx);
        let field = page.read_with(cx, |p, _| p.field.clone());
        cx.update(|window, cx| {
            open_layer(&page, window, cx);
            // The check of the frame before, still waiting when the click came.
            after_frame(window, cx);
            assert_eq!(window.focused(cx), Some(field.clone()));
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            after_frame(window, cx);
            assert_eq!(window.focused(cx), Some(field));
        });
    }

    #[gpui::test]
    fn the_focus_goes_to_the_window_when_its_layer_closes(cx: &mut TestAppContext) {
        let (page, cx) = open_page(cx);
        cx.update(|window, cx| open_layer(&page, window, cx));
        cx.run_until_parked();
        cx.update(|window, cx| {
            after_frame(window, cx);
            page.update(cx, |p, cx| {
                p.open = false;
                cx.notify();
            });
        });
        cx.run_until_parked();
        let root = page.read_with(cx, |p, _| p.root.clone());
        cx.update(|window, cx| {
            after_frame(window, cx);
            assert_eq!(window.focused(cx), Some(root));
        });
    }

    #[gpui::test]
    fn a_layer_that_takes_no_focus_is_given_it(cx: &mut TestAppContext) {
        let (page, cx) = open_page(cx);
        page.update(cx, |p, cx| {
            p.open = true;
            cx.notify();
        });
        cx.run_until_parked();
        let layer = page.read_with(cx, |p, _| p.layer.clone());
        cx.update(|window, cx| {
            after_frame(window, cx);
            assert_eq!(window.focused(cx), Some(layer));
        });
    }

    #[gpui::test]
    fn a_control_under_an_open_layer_is_covered_and_one_in_it_isnt(cx: &mut TestAppContext) {
        let (page, cx) = open_page(cx);
        let covered = |cx: &VisualTestContext| page.read_with(cx, |p, _| p.anchors.clone().map(|a| a.is_covered()));
        cx.update(after_frame);
        assert!(!covered(cx)[0]);
        cx.update(|window, cx| open_layer(&page, window, cx));
        cx.run_until_parked();
        cx.update(after_frame);
        assert_eq!(covered(cx), [true, false]);
    }

    #[gpui::test]
    fn of_two_layers_opened_at_once_the_one_with_the_focus_keeps_it(cx: &mut TestAppContext) {
        struct Two(Vec<FocusHandle>);
        impl Render for Two {
            fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                begin_frame(&self.0[0], window);
                let over = trap(div(), &self.0[2]).child(div().track_focus(&self.0[3]));
                div().track_focus(&self.0[0]).child(watch_mouse()).child(trap(div(), &self.0[1])).child(over)
            }
        }
        let (view, cx) = cx.add_window_view(|window, cx| {
            let handles: Vec<_> = (0..4).map(|_| cx.focus_handle()).collect();
            window.focus(&handles[3]);
            Two(handles)
        });
        cx.run_until_parked();
        let field = view.read_with(cx, |v, _| v.0[3].clone());
        cx.update(|window, cx| {
            after_frame(window, cx);
            assert_eq!(window.focused(cx), Some(field));
        });
    }
}

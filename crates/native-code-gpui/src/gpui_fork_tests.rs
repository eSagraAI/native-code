//! Behaviour the app needs from the GPUI fork. The vendored crate leaves out
//! what its own test suite needs to build, so these run with the app's.
use gpui::{
    Context, MouseButton, MouseDownEvent, PlatformInput, Render, Role, TestAppContext, Window, div,
    point, prelude::*, px, size,
};
use std::{cell::Cell, rc::Rc};

struct Repeated;

impl Render for Repeated {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let row = || div().id("row").role(Role::Note).size(px(10.));
        div()
            .id("list")
            .role(Role::Group)
            .child(row())
            .child(row())
            .child(row())
    }
}

#[gpui::test]
fn a_repeated_element_id_is_reported_once_instead_of_closing_the_app(cx: &mut TestAppContext) {
    let (_, visual) = cx.add_window_view(|window, _| {
        window.activate_a11y();
        Repeated
    });
    for _ in 0..3 {
        visual.refresh().unwrap();
        visual.run_until_parked();
    }
    let repeated = visual.update(|window, _| window.repeated_element_ids());
    assert_eq!(repeated.len(), 1, "{repeated:?}");
    assert!(repeated[0].ends_with("list.row"), "{repeated:?}");
}

#[gpui::test]
fn a_window_notice_sent_while_the_app_updates_is_applied_afterwards(cx: &mut TestAppContext) {
    let (_, visual) = cx.add_window_view(|_, _| Repeated);
    let handle = visual.window_handle();
    let bounds = size(px(640.), px(480.));
    visual.simulate_window_resize_during_update(handle, bounds);
    visual.run_until_parked();
    assert_eq!(visual.update(|window, _| window.viewport_size()), bounds);
}

struct Clickable(Rc<Cell<usize>>);

impl Render for Clickable {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.0.clone();
        div()
            .id("clickable")
            .size_full()
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                clicks.set(clicks.get() + 1);
            })
    }
}

#[gpui::test]
fn input_sent_while_the_app_updates_is_delivered_afterwards(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let (_, visual) = cx.add_window_view(|_, _| Clickable(clicks.clone()));
    visual.refresh().unwrap();
    let handle = visual.window_handle();
    visual.simulate_input_during_update(
        handle,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(10.), px(10.)),
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        }),
    );
    assert_eq!(clicks.get(), 0, "the input waits while the app is borrowed");
    visual.run_until_parked();
    assert_eq!(
        clicks.get(),
        1,
        "a re-entrant platform event is delivered once the update ends"
    );
}

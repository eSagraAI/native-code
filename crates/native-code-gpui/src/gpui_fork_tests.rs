//! Behaviour the app needs from the GPUI fork. The vendored crate leaves out
//! what its own test suite needs to build, so these run with the app's.
use gpui::{Context, Render, Role, TestAppContext, Window, div, prelude::*, px, size};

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

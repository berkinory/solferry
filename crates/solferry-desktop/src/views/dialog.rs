use std::borrow::Cow;

use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    AnyElement, BoxShadow, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, black, div, point, px,
};
use iroh::EndpointId;
use rust_i18n::t;

use super::button::Button;
use super::main_view::MainView;
use super::ui;
use crate::service::Command;
use crate::shell;
use crate::tokens::{RADIUS_CARD, SPACE_LG, SPACE_SM, SPACE_XS};

const WIDTH: f32 = 292.0;

pub enum Dialog {
    Forget { id: EndpointId, name: String },
    Block { key: u64, peer: EndpointId, name: String },
}

struct Copy {
    title: Cow<'static, str>,
    body: Cow<'static, str>,
    action: Cow<'static, str>,
}

fn copy(dialog: &Dialog) -> Copy {
    match dialog {
        Dialog::Forget { name, .. } => Copy {
            title: t!("dialog.forget.title", name = name),
            body: t!("dialog.forget.body"),
            action: t!("dialog.forget.action"),
        },
        Dialog::Block { name, .. } => Copy {
            title: t!("dialog.block.title", name = name),
            body: t!("dialog.block.body"),
            action: t!("dialog.block.action"),
        },
    }
}

fn confirm(view: &mut MainView, cx: &mut Context<MainView>) {
    match view.dialog.take() {
        Some(Dialog::Forget { id, .. }) => {
            view.expanded = None;
            MainView::command(Command::Forget(id), cx);
        }
        Some(Dialog::Block { key, peer, name }) => {
            shell::settle_offer(key, Command::BlockOffer { offer: key, peer, name }, cx);
        }
        None => {}
    }
    cx.notify();
}

pub fn render(dialog: &Dialog, cx: &mut Context<MainView>) -> AnyElement {
    let text = copy(dialog);
    let theme = cx.theme();
    let sheet = div()
        .id("dialog")
        .flex()
        .flex_col()
        .gap(px(SPACE_XS))
        .w(px(WIDTH))
        .max_w_full()
        .p(px(SPACE_LG))
        .rounded(px(RADIUS_CARD))
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .shadow(vec![
            BoxShadow {
                color: black().opacity(0.06),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: black().opacity(0.18),
                offset: point(px(0.), px(10.)),
                blur_radius: px(27.),
                spread_radius: px(0.),
                inset: false,
            },
        ])
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(ui::text(text.title).font_weight(FontWeight::MEDIUM))
        .child(ui::muted(text.body, cx))
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(SPACE_SM))
                .pt(px(SPACE_LG))
                .child(Button::new("dialog-cancel").sm().label(t!("dialog.cancel")).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.dialog = None;
                        cx.notify();
                    }),
                ))
                .child(
                    Button::new("dialog-confirm")
                        .danger()
                        .sm()
                        .label(text.action)
                        .on_click(cx.listener(|view, _, _, cx| confirm(view, cx))),
                ),
        );
    div()
        .id("dialog-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(SPACE_LG))
        .bg(black().opacity(0.4))
        .occlude()
        .on_click(cx.listener(|view, _, _, cx| {
            view.dialog = None;
            cx.notify();
        }))
        .child(sheet)
        .into_any_element()
}

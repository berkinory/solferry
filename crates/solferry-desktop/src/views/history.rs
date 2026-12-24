use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px, relative, rgb, uniform_list,
};
use rust_i18n::t;
use solferry_core::{Direction, PastTransfer};

use super::button::Button;
use super::main_view::MainView;
use super::toast::RECONNECTING;
use super::ui;
use crate::assets::{Glyph, icon};
use crate::format;
use crate::service::Command;
use crate::shell::Shell;
use crate::state::{AppState, Phase, Tone, Transfer};
use crate::theme::{color, palette};
use crate::tokens::{RADIUS_CONTROL, RADIUS_FIELD, SPACE_MD, SPACE_SM, SPACE_XS, TYPE_LABEL};

fn empty(cx: &Context<MainView>) -> AnyElement {
    let core = div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(50.))
        .rounded(px(RADIUS_FIELD))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(icon(Glyph::History, 23.).text_color(cx.theme().muted_foreground));
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(SPACE_SM))
        .h_full()
        .child(core)
        .child(ui::text(t!("history.empty.title")).pt(px(SPACE_XS)).font_weight(FontWeight::MEDIUM))
        .child(ui::muted(t!("history.empty.body"), cx).text_center())
        .into_any_element()
}

/// Only the rows in view are drawn, so a long history scrolls as lightly as a short one.
/// Transfers still running come first, so what is happening now shows here too.
pub fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let (running, past) = {
        let state = view.state.read(cx);
        (state.transfers.iter().filter(|item| item.running()).count(), state.history.len())
    };
    if running + past == 0 {
        return empty(cx);
    }
    let clear = (past > 0).then(|| {
        Button::new("clear-history")
            .ghost()
            .xs()
            .label(t!("history.clear"))
            .on_click(cx.listener(|_, _, _, cx| MainView::command(Command::ClearHistory, cx)))
            .into_any_element()
    });
    let state = view.state.clone();
    let rows = uniform_list("history-rows", running + past, move |range, _, cx| {
        let read = state.read(cx);
        let live: Vec<&Transfer> = read.transfers.iter().filter(|item| item.running()).collect();
        // The well spaced its rows with a gap, which a list has no room for.
        range
            .filter_map(|index| {
                let row = match live.get(index) {
                    Some(transfer) => live_row(transfer, cx),
                    None => row(index, read.history.get(index - live.len())?, &state, cx),
                };
                Some(div().pb(px(SPACE_XS)).child(row))
            })
            .collect()
    })
    .size_full()
    .py(px(SPACE_SM));
    ui::card(Glyph::History, &t!("history.title"), clear, cx)
        .h_full()
        .child(ui::well(cx).flex_1().min_h_0().py_0().child(rows))
        .into_any_element()
}

/// Laid out like a finished row, so the list keeps one height, with progress along its foot.
fn live_row(transfer: &Transfer, cx: &App) -> AnyElement {
    let id = transfer.id;
    let glyph =
        if transfer.direction == Direction::Sending { Glyph::Upload } else { Glyph::Download };
    let muted = cx.theme().muted_foreground;
    let (status, tone) = match transfer.phase {
        Phase::Waiting => (t!("pill.waiting", name = transfer.peer).into_owned(), muted),
        Phase::Reconnecting => {
            (t!("pill.reconnecting", name = transfer.peer).into_owned(), rgb(RECONNECTING).into())
        }
        _ => (transfer.peer.clone(), muted),
    };
    let fraction = transfer.fraction();
    let percent = (!matches!(transfer.phase, Phase::Waiting)).then(|| {
        div()
            .flex_none()
            .text_size(px(TYPE_LABEL))
            .text_color(tone)
            .child(t!("format.percent", value = format::whole(f64::from(fraction) * 100.)))
    });
    let title = div()
        .flex()
        .items_center()
        .gap(px(SPACE_SM))
        .child(ui::text(transfer.title.clone()).flex_1().min_w_0().truncate())
        .children(percent);
    let detail =
        div().text_size(px(TYPE_LABEL)).text_color(tone).min_w_0().truncate().child(status);
    let hover = cx.theme().accent;
    let cancel = div()
        .id(SharedString::from(format!("history-cancel-{id}")))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(23.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(icon(Glyph::Cancel, 10.).text_color(muted))
        .on_click(move |_, _, cx| cx.global::<Shell>().service.send(Command::Cancel(id)));
    let fill =
        if matches!(transfer.phase, Phase::Reconnecting) { tone } else { cx.theme().foreground };
    let bar = div()
        .absolute()
        .left(px(6.))
        .right(px(6.))
        .bottom_0()
        .h(px(2.))
        .rounded_full()
        .bg(cx.theme().secondary)
        .child(div().h_full().w(relative(fraction)).rounded_full().bg(fill));
    div()
        .relative()
        .flex()
        .items_center()
        .gap(px(SPACE_MD))
        .p(px(6.))
        .rounded(px(RADIUS_CONTROL))
        .child(ui::tile(glyph, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .text_color(cx.theme().foreground)
                .child(title)
                .child(detail),
        )
        .child(cancel)
        .child(bar)
        .into_any_element()
}

fn row(index: usize, past: &PastTransfer, state: &Entity<AppState>, cx: &App) -> AnyElement {
    let glyph = if past.direction == Direction::Sending { Glyph::Upload } else { Glyph::Download };
    let outcome =
        if past.completed { format::bytes(past.bytes) } else { t!("history.failed").into_owned() };
    let tone = if past.completed { cx.theme().muted_foreground } else { color(palette(cx).danger) };
    let title = div()
        .flex()
        .items_center()
        .gap(px(SPACE_SM))
        .child(ui::text(past.label.clone()).flex_1().min_w_0().truncate())
        .child(div().flex_none().text_size(px(TYPE_LABEL)).text_color(tone).child(outcome));
    let muted = cx.theme().muted_foreground;
    let detail = div()
        .flex()
        .items_center()
        .gap(px(SPACE_XS))
        .text_size(px(TYPE_LABEL))
        .text_color(muted)
        .child(icon(ui::platform_glyph(past.platform), 10.).text_color(muted))
        .child(div().flex_1().min_w_0().truncate().child(past.peer_name.clone()))
        .child(ui::caption(format::ago(past.finished_ms), cx).flex_none());
    let body = div()
        .id(("history-row", index))
        .flex()
        .items_center()
        .gap(px(SPACE_MD))
        .p(px(6.))
        .rounded(px(RADIUS_CONTROL))
        .child(ui::tile(glyph, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .text_color(cx.theme().foreground)
                .child(title)
                .child(detail),
        );
    let Some(path) = past.path.clone().filter(|_| past.completed) else {
        return body.into_any_element();
    };
    let (state, hover) = (state.clone(), cx.theme().accent);
    body.cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(move |_, _, cx| {
            // Checked on click rather than while drawing, so scrolling never touches the disk.
            if path.exists() {
                cx.reveal_path(&path);
            } else {
                state.update(cx, |state, cx| {
                    state.toast(Tone::Error, t!("history.missing"), None);
                    cx.notify();
                });
            }
        })
        .into_any_element()
}

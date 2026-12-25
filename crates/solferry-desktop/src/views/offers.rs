use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    AnyElement, Context, Div, IntoElement, ObjectFit, ParentElement, SharedString, Styled,
    StyledImage, div, img, px,
};
use rust_i18n::t;

use super::button::Button;
use super::dialog::Dialog;
use super::main_view::MainView;
use super::ui;
use crate::assets::{Glyph, file_glyph, icon};
use crate::format;
use crate::service::Command;
use crate::shell;
use crate::state::{Offer, Picture};
use crate::theme::{color, palette};
use crate::tokens::{RADIUS_FLOOR, SPACE_SM, SPACE_XS};

/// A card asking for a decision, marked by a primary frame and icon.
fn ask(glyph: Glyph, title: &str, cx: &Context<MainView>) -> Div {
    let primary = color(palette(cx).primary);
    ui::titled(ui::header(glyph, title.to_owned(), primary, cx), None, cx)
        .border_color(primary.opacity(0.55))
}

fn actions() -> Div {
    div().flex().gap(px(SPACE_XS)).pt(px(SPACE_XS))
}

/// A single picture is drawn in its own shape at this height, within these widths.
const PICTURE_HEIGHT: f32 = 64.;
const PICTURE_ASPECT: (f32, f32) = (3. / 4., 16. / 9.);
const THUMB_SIZE: f32 = 31.;

/// What's coming: a row per file or folder with its picture or icon, and how many more there are.
/// A lone picture gets a larger preview in its own shape.
fn contents(offer: &Offer, cx: &Context<MainView>) -> Div {
    let summary = &offer.summary;
    if let ([item], [Some(picture)]) = (&summary.items[..], &offer.previews[..])
        && summary.more_items == 0
    {
        let width = PICTURE_HEIGHT * picture.aspect.clamp(PICTURE_ASPECT.0, PICTURE_ASPECT.1);
        return row(
            img(picture.image.clone())
                .flex_none()
                .w(px(width))
                .h(px(PICTURE_HEIGHT))
                .rounded(px(RADIUS_FLOOR))
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            &item.name,
        );
    }
    let more = (summary.more_items > 0).then(|| {
        ui::muted(t!("offers.more", count = summary.more_items), cx).pl(px(THUMB_SIZE + SPACE_SM))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(SPACE_XS))
        .children(summary.items.iter().zip(&offer.previews).map(|(item, picture)| {
            row(thumb(item.is_dir, &item.name, picture.as_ref(), cx), &item.name)
        }))
        .children(more)
}

fn row(picture: AnyElement, name: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(SPACE_SM))
        .child(picture)
        .child(ui::text(name.to_owned()).flex_1().min_w_0().truncate())
}

fn thumb(
    is_dir: bool,
    name: &str,
    picture: Option<&Picture>,
    cx: &Context<MainView>,
) -> AnyElement {
    if let Some(picture) = picture {
        return img(picture.image.clone())
            .flex_none()
            .size(px(THUMB_SIZE))
            .rounded(px(RADIUS_FLOOR))
            .object_fit(ObjectFit::Cover)
            .into_any_element();
    }
    let glyph = if is_dir { Glyph::Folder } else { file_glyph(name) };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(THUMB_SIZE))
        .child(icon(glyph, 18.).text_color(cx.theme().muted_foreground))
        .into_any_element()
}

pub fn card(offer: &Offer, cx: &Context<MainView>) -> AnyElement {
    let summary = &offer.summary;
    let key = offer.key;
    let files = match summary.files {
        1 => t!("offers.files.one"),
        count => t!("offers.files.other", count = count),
    };
    let detail = format!("{files}, {}", format::bytes(summary.bytes));
    let contents = contents(offer, cx);
    let (peer, name) = (summary.peer, summary.peer_name.clone());
    let block = (!summary.paired).then(|| {
        Button::new(SharedString::from(format!("block-{key}")))
            .danger()
            .sm()
            .label(t!("offers.block"))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.dialog = Some(Dialog::Block { key, peer, name: name.clone() });
                cx.notify();
            }))
    });
    let always = summary.paired.then(|| {
        Button::new(SharedString::from(format!("always-{key}")))
            .sm()
            .label(t!("offers.always"))
            .tooltip(t!("offers.always_tooltip", name = summary.peer_name))
            .on_click(cx.listener(move |_, _, _, cx| {
                shell::settle_offer(key, Command::AcceptAlways(key), cx);
            }))
    });
    ask(Glyph::Download, &t!("offers.title"), cx)
        .child(
            ui::padded_well(cx)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(ui::device_tile(summary.platform, true, cx))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    ui::text(t!("offers.wants_to_send", name = summary.peer_name))
                                        .truncate(),
                                )
                                .child(ui::caption(detail, cx)),
                        ),
                )
                .child(contents)
                .child(
                    actions()
                        .child(
                            Button::new(SharedString::from(format!("accept-{key}")))
                                .primary()
                                .sm()
                                .icon(Glyph::Check)
                                .label(t!("offers.accept"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let answer = Command::Answer { offer: key, accept: true };
                                    shell::settle_offer(key, answer, cx);
                                })),
                        )
                        .children(always)
                        .child(
                            Button::new(SharedString::from(format!("decline-{key}")))
                                .warning()
                                .sm()
                                .label(t!("offers.decline"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let answer = Command::Answer { offer: key, accept: false };
                                    shell::settle_offer(key, answer, cx);
                                })),
                        )
                        .children(block),
                ),
        )
        .into_any_element()
}

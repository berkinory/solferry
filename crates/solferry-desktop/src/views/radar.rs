use std::f32::consts::TAU;
use std::time::Duration;

use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Context, Div, FontWeight, Hsla, IntoElement,
    ParentElement, Styled, Svg, TimedTransformation, Transformation, div, px, size,
};
use rust_i18n::t;

use super::button::Button;
use super::main_view::{MainView, Page};
use super::ui;
use crate::assets::{Glyph, icon};
use crate::theme::{color, palette};
use crate::tokens::{RADIUS_FIELD, SPACE_XS};

const SIZE: f32 = 103.0;
const CORE: f32 = 33.0;
const ORBITS: [f32; 2] = [60.0, 95.0];
const PULSE: Duration = Duration::from_millis(2800);
/// Nine pulses and seven breaths of the ghosts, after which the radar is back where it started.
/// One clock draws them all, where one each would add up to more frames than `MAX_FPS`.
const CYCLE: Duration = PULSE.saturating_mul(9);
const PULSES: f32 = 9.0;
const BREATHS: f32 = 7.0;
const TILE: f32 = 31.0;
/// Slow enough motion that more frames wouldn't show.
const MAX_FPS: f32 = 20.0;
/// The disc icon and the disc in it. The gap around it keeps the edge whole at every scale.
const DISC_ICON: f32 = 23.0;
const DISC: f32 = 20.0;

/// The kinds of device that could turn up, resting on the orbit where they would appear.
const GHOSTS: [(Glyph, f32, f32, f32); 4] = [
    (Glyph::Apple, -44.0, -27.0, 0.0),
    (Glyph::Windows, 44.0, -20.0, 0.25),
    (Glyph::Android, -35.0, 38.0, 0.5),
    (Glyph::Linux, 41.0, 34.0, 0.75),
];

fn centered(area: f32, size: f32) -> Div {
    let inset = (area - size) / 2.0;
    div().absolute().left(px(inset)).top(px(inset)).size(px(size)).rounded_full()
}

/// A ring leaving the center and fading on its way out.
fn pulse(progress: f32, tone: Hsla) -> Div {
    centered(SIZE, CORE + (SIZE - CORE) * progress)
        .border_1()
        .border_color(tone)
        .opacity(0.7 * (1.0 - progress))
}

/// The same kind of ring, moved by the window without drawing the view again, for the line that
/// stays up as long as nobody new is around. Only SVGs can move that way, and scaling an outline
/// would thin it, so a second disc in the well's color covers all but the edge of the first.
fn ripple(area: f32, from: f32, tone: Hsla, well: Hsla) -> [Svg; 2] {
    let inset = px((area - DISC_ICON) / 2.0);
    let disc = |border: f32, tone: Hsla, alpha: [f32; 2]| {
        let pose = |across: f32, alpha: f32| {
            let scale = (across - 2.0 * border) / DISC;
            Transformation::scale(size(scale, scale)).with_alpha(alpha)
        };
        icon(Glyph::Disc, DISC_ICON)
            .absolute()
            .top(inset)
            .left(inset)
            .text_color(tone)
            .with_timed_transformation(
                TimedTransformation::new(PULSE)
                    .from(pose(from, alpha[0]))
                    .to(pose(area, alpha[1]))
                    .with_max_fps(MAX_FPS),
            )
    };
    [disc(0.0, tone, [0.7, 0.0]), disc(1.0, well, [1.0, 1.0])]
}

fn radar(cx: &Context<MainView>) -> Div {
    let palette = palette(cx);
    let primary = color(palette.primary);
    let core = centered(SIZE, CORE)
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS_FIELD))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(icon(Glyph::Nearby, 17.).text_color(cx.theme().muted_foreground));
    let line = cx.theme().border;
    let (fill, tone) = (cx.theme().secondary, cx.theme().muted_foreground);
    div()
        .relative()
        .size(px(SIZE))
        .children(ORBITS.map(|orbit| centered(SIZE, orbit).border_1().border_color(line)))
        .child(div().absolute().inset_0().with_animation(
            "radar",
            Animation::new(CYCLE).repeat().with_max_fps(MAX_FPS),
            move |sky, delta| {
                sky.children(
                    [0.0, 0.5].map(|phase| pulse((delta * PULSES + phase).fract(), primary)),
                )
                .children(GHOSTS.map(|(glyph, x, y, phase)| {
                    let breath = (TAU * (delta * BREATHS + phase)).sin();
                    ui::tinted_tile(glyph, fill, tone)
                        .absolute()
                        .left(px((SIZE - TILE) / 2.0 + x))
                        .top(px((SIZE - TILE) / 2.0 + y))
                        .opacity(0.75f32.mul_add(breath * 0.5 + 0.5, 0.25))
                }))
            },
        ))
        .child(core)
}

pub fn use_code(cx: &Context<MainView>) -> AnyElement {
    Button::new("use-code")
        .ghost()
        .xs()
        .icon(Glyph::Qr)
        .label(t!("radar.use_code"))
        .on_click(cx.listener(|view, _, window, cx| view.open_page(Page::Pair, window, cx)))
        .into_any_element()
}

/// What the nearby card holds for someone with no devices yet.
pub fn searching(cx: &Context<MainView>) -> Div {
    ui::well(cx)
        .items_center()
        .gap(px(SPACE_XS))
        .py(px(10.))
        .child(radar(cx))
        .child(ui::text(t!("radar.looking")).pt(px(SPACE_XS)).font_weight(FontWeight::MEDIUM))
        .child(ui::muted(t!("radar.hint"), cx).text_center().max_w(px(275.)))
}

/// One quiet line for when nothing new is around but the search is still on. The dot's icon is as
/// large as the ring gets, because GPUI layers a moving SVG by where it starts: whatever floats
/// over this row has to clear the icon, and so the ring too.
pub fn scanning(cx: &App) -> AnyElement {
    let palette = palette(cx);
    let primary = color(palette.primary);
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .p(px(6.))
        .child(
            div()
                .relative()
                .flex_none()
                .size(px(TILE))
                .children(ripple(TILE, 8.0, primary, color(palette.well)))
                .child(icon(Glyph::Dot, TILE).absolute().inset_0().text_color(primary)),
        )
        .child(ui::muted(t!("radar.scanning"), cx))
        .into_any_element()
}

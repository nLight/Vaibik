use gpui_kit::base::{Scrollbar, ScrollbarMode, ScrollbarThumbStyle};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::{InteractiveElement, StatefulInteractiveElement};
use gpui_kit::*;

use crate::dictation::{self, Command, LogEvent, Snapshot};
use crate::i18n::{t, tf};
use crate::motion::{blend_shadows, mix, mix_c, Motion, FADE_MS, LED_MS, PRESS_MS, PTT_PRESS_MS};
use crate::{audio, hid, Universal};

pub(crate) const ALU_0: u32 = 0xf5f4f0;
pub(crate) const ALU_1: u32 = 0xe6e5e0;
pub(crate) const ALU_2: u32 = 0xd9d8d2;
pub(crate) const ALU_3: u32 = 0xcbcac3;
pub(crate) const ALU_EDGE: u32 = 0xb7b6ae;
pub(crate) const ALU_LINE: u32 = 0xc2c1ba;
pub(crate) const INK: u32 = 0x1b1c1e;
pub(crate) const INK_SOFT: u32 = 0x55575c;
pub(crate) const INK_FAINT: u32 = 0x8d8f94;

pub(crate) const OLED_0: u32 = 0x08090b;
pub(crate) const OLED_1: u32 = 0x101216;
pub(crate) const OLED_2: u32 = 0x1a1d23;
pub(crate) const OLED_LINE: u32 = 0x262a32;
pub(crate) const OLED_INK: u32 = 0xeef1f4;
pub(crate) const OLED_DIM: u32 = 0x8a919c;
pub(crate) const OLED_FAINT: u32 = 0x565d68;

pub(crate) const SIGNAL: u32 = 0xff4d00;
pub(crate) const SIGNAL_HOT: u32 = 0xff6a26;
pub(crate) const SIGNAL_DEEP: u32 = 0xcf3a00;
pub(crate) const GREEN: u32 = 0x2fd67b;
pub(crate) const GREEN_DEEP: u32 = 0x14ae5c;
pub(crate) const RED: u32 = 0xff3b30;
pub(crate) const AMBER: u32 = 0xffb000;
pub(crate) const BLUE: u32 = 0x2d7ff9;

// `ui-monospace` in the web UI. "SF Mono" is not a public family name, so CoreText
// silently fell back to Helvetica for every mono label.
pub(crate) const MONO: &str = ".AppleSystemUIFontMonospaced";

/// Traffic lights sit inside the faceplate toolbar, as in the web UI.
pub const TOOLBAR_HEIGHT: f32 = 58.0;

// Line icons, same 24×24 artwork as desktop/ui/src/icons.js.
pub(crate) const MIC_ICON: &str = r#"<rect x="9" y="3" width="6" height="12" rx="3"/><path d="M5 10v2a7 7 0 0 0 14 0v-2m-7 9v3m-3 0h6"/>"#;
pub(crate) const COPY_ICON: &str = r#"<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>"#;
pub(crate) const SOUND_ICON: &str = r#"<path d="M11 5 6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13"/>"#;
pub(crate) const MUTE_ICON: &str = r#"<path d="M11 5 6 9H3v6h3l5 4z"/><path d="m16 9 5 6m0-6-5 6"/>"#;
pub(crate) const GEAR_ICON: &str = r#"<path d="M9.5 3h5l.6 2.6 2.3 1.3 2.6-.8 2.5 4.3-2 1.8v2.6l2 1.8-2.5 4.3-2.6-.8-2.3 1.3-.6 2.6h-5l-.6-2.6-2.3-1.3-2.6.8-2.5-4.3 2-1.8v-2.6l-2-1.8 2.5-4.3 2.6.8 2.3-1.3z" transform="translate(2 1) scale(.83)"/><circle cx="12" cy="12.2" r="2.8"/>"#;
pub(crate) const BACK_ICON: &str = r#"<path d="M20 12H4m6-6-6 6 6 6"/>"#;

pub(crate) fn stop(color: u32, at: f32) -> LinearColorStop {
    linear_color_stop(rgba(color), at)
}

pub(crate) fn grad(angle: f32, from: u32, to: u32) -> Background {
    linear_gradient(angle, linear_color_stop(rgb(from), 0.0), linear_color_stop(rgb(to), 1.0))
}

// CSS `box-shadow` values. CSS blur is twice the gaussian sigma that gpui's blur_radius
// takes, so halve it here; otherwise every shadow comes out twice as diffuse and faint.
pub(crate) fn shadow(color: u32, x: f32, y: f32, blur: f32, spread: f32, inset: bool) -> BoxShadow {
    shadow_c(rgba(color).into(), x, y, blur, spread, inset)
}

pub(crate) fn shadow_c(color: Hsla, x: f32, y: f32, blur: f32, spread: f32, inset: bool) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(x), px(y)),
        blur_radius: px(blur / 2.0),
        spread_radius: px(spread),
        inset,
    }
}

pub(crate) fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// Opaque 0xRRGGBB as 0xRRGGBBAA, for the transition helpers.
pub(crate) const fn opaque(color: u32) -> u32 {
    color << 8 | 0xff
}

// CSS `filter: brightness(f)` for a key's resting colors.
pub(crate) fn bright(color: u32, factor: f32) -> u32 {
    let channel = |shift: u32| (((color >> shift) & 0xff) as f32 * factor).round().clamp(0.0, 255.0) as u32;
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

pub(crate) fn ptt_face(brightness: f32) -> Background {
    radial_gradient(
        (0.32, 0.26),
        (1.2, 1.2),
        &[
            stop(bright(SIGNAL_HOT, brightness) << 8 | 0xff, 0.0),
            stop(bright(SIGNAL, brightness) << 8 | 0xff, 0.46),
            stop(bright(SIGNAL_DEEP, brightness) << 8 | 0xff, 1.0),
        ],
    )
}

pub(crate) fn key_face(brightness: f32) -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgb(bright(ALU_0, brightness)), 0.0),
        linear_color_stop(rgb(bright(ALU_2, brightness)), 1.0),
    )
}

// gpui has no letter-spacing; caps labels get their tracking as inter-character gap.
pub(crate) fn tracked(text: &str, tracking: f32) -> Div {
    let mut row = div().flex().items_center().gap(px(tracking)).whitespace_nowrap();
    for ch in text.chars() {
        row = row.child(div().flex_none().child(ch.to_string()));
    }
    row
}

// Stroked line icon like `svg.icon` in the web UI (round caps and joins). gpui renders the
// SVG as a coverage mask and tints it with `text_color`, so the stroke color is irrelevant.
pub(crate) fn icon_svg(body: &str, size: f32, stroke_width: f32) -> Svg {
    let doc = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"#000\" \
         stroke-width=\"{stroke_width}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{body}</svg>"
    );
    svg().data(doc.as_bytes()).flex_none().size(px(size))
}

// OLED status LED: recessed in a dark bezel ring, glowing in its own color.
pub(crate) fn led(color: Hsla, size: f32, glow: Hsla) -> Div {
    let ring = shadow(0x00000059, 0.0, 0.0, 0.0, 2.0, false);
    div()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .bg(color)
        .shadow(vec![ring, shadow_c(glow, 0.0, 0.0, 9.0, 0.0, false)])
}

// Indicator dot without the bezel ring (sound key, device pill, settings rows). A
// transparent glow means unlit.
pub(crate) fn dot(color: Hsla, size: f32, glow: Hsla, blur: f32) -> Div {
    let dot = div().flex_none().size(px(size)).rounded_full().bg(color);
    if glow.a > 0.002 {
        dot.shadow(vec![shadow_c(glow, 0.0, 0.0, blur, 0.0, false)])
    } else {
        dot
    }
}

// `.led { transition: background .15s, box-shadow .15s }`: an LED eases between states.
pub(crate) fn led_colors(motion: &mut Motion, key: &str, color: u32, glow: u32) -> (Hsla, Hsla) {
    (
        motion.color(key, color, LED_MS),
        motion.color(&format!("{key}:glow"), glow, LED_MS),
    )
}

// The web UI's `.led.red` / `.ptt-round.recording` pulse.
pub(crate) fn pulsing<E: IntoElement + 'static>(id: &'static str, element: E, period: f32, on: bool) -> AnyElement
where
    E: Styled,
{
    if !on {
        return element.into_any_element();
    }
    element
        .with_animation(
            id,
            Animation::new(std::time::Duration::from_secs_f32(period)).repeat(),
            |element, delta| {
                let phase = (delta * std::f32::consts::TAU).cos() * 0.5 + 0.5;
                element.opacity(0.55 + 0.45 * phase)
            },
        )
        .into_any_element()
}

// Transmitter battery: a small cell glyph plus "≈ 82 %", "USB" or "—" without fresh data.
pub(crate) fn battery_pill(battery: Option<hid::Battery>) -> impl IntoElement {
    let percent = battery.and_then(|battery| battery.percent);
    let usb = battery.map(|battery| battery.usb_power).unwrap_or(false);
    let (label, fill, color) = match (usb, percent) {
        (true, _) => ("USB".to_string(), 100.0, GREEN),
        (false, Some(percent)) => (
            format!("≈ {percent}%"),
            f32::from(percent),
            if percent <= 15 { RED } else if percent <= 30 { AMBER } else { OLED_INK },
        ),
        (false, None) => ("—".to_string(), 0.0, OLED_FAINT),
    };
    let cell = div()
        .flex()
        .items_center()
        .child(
            div()
                .w(px(26.0))
                .h(px(12.0))
                .p(px(2.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(rgb(OLED_FAINT))
                .child(div().h_full().w(relative(fill / 100.0)).rounded(px(1.0)).bg(rgb(color))),
        )
        .child(div().w(px(2.5)).h(px(4.0)).rounded_r(px(1.0)).bg(rgb(OLED_FAINT)));
    div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .child(cell)
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(14.0))
                .font_family(MONO)
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap()
                .text_color(rgb(match percent {
                    Some(percent) if !usb && percent <= 15 => RED,
                    Some(_) => OLED_DIM,
                    None if usb => OLED_DIM,
                    None => OLED_FAINT,
                }))
                .child(label),
        )
}

pub fn render(snap: &Snapshot, window: &mut Window, this: &mut Universal, cx: &mut Context<Universal>) -> impl IntoElement {
    if this.draft.is_none() {
        let state = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(t("Здесь появится текст диктовки…"))
        });
        this.draft = Some(state);
    }
    if snap.transcript != this.last_transcript {
        this.last_transcript = snap.transcript.clone();
        if let Some(draft) = &this.draft {
            let text = snap.transcript.clone();
            draft.update(cx, |state, cx| state.set_value(text, window, cx));
        }
    }

    this.motion.begin_frame(cx.reduce_motion());
    let toolbar = toolbar(snap, this, cx);
    let body = if this.settings { crate::pages::settings(snap, this, window, cx) } else { overview(snap, this, cx) };
    if this.motion.end_frame() {
        window.request_animation_frame();
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        // body { background: radial-gradient(120% 90% at 50% -10%, #f1f0ec 0%, alu-1 46%, alu-2 100%) }
        .bg(radial_gradient(
            (0.5, -0.1),
            (1.2, 0.9),
            &[stop(0xf1f0ecff, 0.0), stop(ALU_1 << 8 | 0xff, 0.46), stop(ALU_2 << 8 | 0xff, 1.0)],
        ))
        .text_color(rgb(INK))
        .child(toolbar)
        .child(body)
}

pub(crate) fn key_cap() -> Vec<BoxShadow> {
    vec![shadow(0xffffffb3, 0.0, 1.0, 0.0, 0.0, true), shadow(0x14120c29, 0.0, 1.0, 2.0, 0.0, false)]
}

// `.icon-btn:active` / `.secondary:active`: the key sinks a pixel into the chassis.
pub(crate) fn key_pressed() -> Vec<BoxShadow> {
    vec![shadow(0x14120c33, 0.0, 1.0, 2.0, 0.0, true)]
}

// Vertical scroll area with the web UI's custom scrollbar (`::-webkit-scrollbar`: 10px,
// a 4px rounded thumb inset 3px; alu-3 → alu-edge on the chassis, oled-line → #3a4049 on
// the OLED; darker on hover). The thumb only appears when the content overflows.
//
// `max_height` caps an auto-height list; without it the area fills its flex parent, and
// `min_h(0)` lets it shrink below its content (flex items default to `min-height: auto`,
// which made the settings page grow past the window instead of scrolling). With `gutter`,
// content that overflows gives the thumb its own 10px lane, as a classic WebKit scrollbar
// does, instead of having it drawn over the rows' right edge.
pub(crate) fn scroll_area(
    id: &'static str,
    handle: &ScrollHandle,
    oled: bool,
    max_height: Option<f32>,
    gutter: bool,
    content: impl IntoElement,
) -> Div {
    let overflows = handle.max_offset().y > px(0.0);
    let content = div().when(gutter && overflows, |content| content.pr(px(10.0))).child(content);
    let (thumb, thumb_hover) = if oled {
        (grad(180.0, OLED_LINE, 0x3a4049), grad(180.0, 0x3a4049, 0x4a515c))
    } else {
        (grad(180.0, ALU_3, ALU_EDGE), grad(180.0, ALU_EDGE, 0xa5a49c))
    };
    let thumb_style = move |background: Background| {
        move |style: ScrollbarThumbStyle| style.bg(background).width(px(4.0)).inset(px(3.0)).radius(px(2.0))
    };
    let area = div().id(id).overflow_y_scroll().track_scroll(handle).child(content);
    let area = match max_height {
        Some(height) => area.max_h(px(height)),
        None => area.flex_1().min_h(px(0.0)),
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .min_h(px(0.0))
        .child(area)
        .child(
            div().absolute().inset_0().child(
                Scrollbar::vertical(handle)
                    .id(SharedString::from(format!("{id}-bar")))
                    .mode(ScrollbarMode::Always)
                    .viewport_from_layout()
                    .styles(|styles| {
                        styles
                            .track(|track| track.bg(rgba(0x00000000).into()))
                            .thumb(thumb_style(thumb))
                            .thumb_hover(thumb_style(thumb_hover))
                            .thumb_active(thumb_style(thumb_hover))
                    }),
            ),
        )
}

/// A control's hover and press, eased like the web UI's transitions (0 = rest, 1 = full).
#[derive(Clone, Copy, Default)]
pub(crate) struct Feel {
    pub(crate) hover: f32,
    /// Position change (`transform`), the faster of the two press curves.
    pub(crate) press: f32,
    /// Shadow, color and brightness change on press.
    pub(crate) press_fx: f32,
}

pub(crate) fn feel(motion: &mut Motion, id: &SharedString, press_ms: u64) -> Feel {
    motion.observe(id);
    let (hovered, pressed) = (motion.hovered(id), motion.pressed(id));
    Feel {
        hover: motion.flag(&format!("{id}:hover"), hovered, FADE_MS),
        press: motion.flag(&format!("{id}:press"), pressed, press_ms),
        press_fx: motion.flag(&format!("{id}:press-fx"), pressed, FADE_MS),
    }
}

// gpui applies `.hover()` / `.active()` styles instantly, so tracked controls report
// hover and press to the view and style themselves from the eased values instead.
pub(crate) fn track_input(element: Stateful<Div>, id: SharedString, cx: &mut Context<Universal>) -> Stateful<Div> {
    let (hover_id, down_id, up_id, out_id) = (id.clone(), id.clone(), id.clone(), id);
    element
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            this.motion.set_hovered(hover_id.clone(), *hovered);
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                // Also keeps a press on a toolbar key from starting a window move.
                cx.stop_propagation();
                this.motion.set_pressed(Some(down_id.clone()));
                cx.notify();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                this.motion.release(&up_id);
                cx.notify();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                this.motion.release(&out_id);
                cx.notify();
            }),
        )
}

// Aluminum key from the toolbar (`.icon-btn`): on press it sinks a pixel (.06s) and
// trades its raised shadows for an inset one (.12s).
pub(crate) fn key_button(id: &'static str, motion: &mut Motion, cx: &mut Context<Universal>) -> (Stateful<Div>, Feel) {
    let id = SharedString::from(id);
    let feel = feel(motion, &id, PRESS_MS);
    let key = div()
        .id(id.clone())
        .relative()
        .top(px(feel.press))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(34.0))
        .rounded(px(9.0))
        .bg(key_face(1.0))
        .border_1()
        .border_color(rgb(ALU_EDGE))
        .shadow(blend_shadows(key_cap(), key_pressed(), feel.press_fx))
        .cursor_pointer();
    (track_input(key, id, cx), feel)
}

pub(crate) fn toolbar(snap: &Snapshot, this: &mut Universal, cx: &mut Context<Universal>) -> impl IntoElement {
    let brand_mark = div()
        .flex_none()
        .size(px(22.0))
        .rounded(px(6.0))
        .bg(grad(145.0, SIGNAL_HOT, SIGNAL_DEEP))
        .shadow(vec![
            shadow(0xffffff80, 0.0, 1.0, 1.0, 0.0, true),
            shadow(0x00000040, 0.0, -2.0, 3.0, 0.0, true),
            shadow(0x14120c4d, 0.0, 1.0, 2.0, 0.0, false),
        ])
        .flex()
        .items_center()
        .justify_center()
        .child(div().w(px(10.0)).h(px(4.0)).rounded(px(2.0)).bg(rgba(0xffffffeb)));

    let brand = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(brand_mark)
        .child(
            div()
                .text_size(px(16.0))
                .line_height(px(20.0))
                .font_weight(FontWeight::EXTRA_BOLD)
                .text_color(rgb(INK))
                .child(tracked("VIBEMIC", 2.24)),
        )
        .child(
            div()
                .text_size(px(10.0))
                .line_height(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .font_family(MONO)
                .text_color(rgb(INK_FAINT))
                .border_1()
                .border_color(rgb(ALU_LINE))
                .rounded(px(4.0))
                .px(px(5.0))
                .py(px(3.0))
                .bg(rgba(0xffffff59))
                .child(tracked("VM-01", 1.2)),
        );

    // `.icon-btn[aria-pressed="true"]` turns the speaker signal-deep; `#sound-toggle` muted
    // reads faint. Both outrank `.icon-btn:hover`, so this key keeps its color on hover.
    let sound_icon = this.motion.color("sound:icon", opaque(if snap.sound { SIGNAL_DEEP } else { INK_FAINT }), FADE_MS);
    let (dot_color, dot_glow) = (
        this.motion.color("sound:dot", opaque(if snap.sound { GREEN } else { ALU_EDGE }), FADE_MS),
        this.motion.color("sound:dot-glow", if snap.sound { opaque(GREEN) } else { 0 }, FADE_MS),
    );
    let (sound_btn, _) = key_button("sound", &mut this.motion, cx);
    let sound_btn = sound_btn
        .w(px(34.0))
        .on_click(cx.listener(|_, _, _, _| {
            let current = dictation::snapshot().sound;
            dictation::send(Command::SetSound(!current));
        }))
        .child(icon_svg(if snap.sound { SOUND_ICON } else { MUTE_ICON }, 17.0, 1.7).text_color(sound_icon))
        .child(div().absolute().top(px(5.0)).right(px(5.0)).child(dot(dot_color, 5.0, dot_glow, 5.0)));

    // `.icon-btn:hover { color: var(--ink) }`
    let (gear_btn, gear) = key_button("settings", &mut this.motion, cx);
    let gear_btn = gear_btn
        .w(px(34.0))
        .on_click(cx.listener(|this, _, _, _| {
            this.settings = !this.settings;
            if this.settings {
                this.mics = audio::input_names();
                this.apps = crate::apps::list();
            }
        }))
        .child(icon_svg(GEAR_ICON, 17.0, 1.7).text_color(mix(opaque(INK_SOFT), opaque(INK), gear.hover)));

    // The whole faceplate header is the window's drag handle (the native titlebar is
    // transparent and the traffic lights sit at its left edge).
    let mut bar = div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(TOOLBAR_HEIGHT))
        .pl(px(86.0))
        .pr(px(18.0))
        .gap(px(12.0))
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count == 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        })
        .child(brand)
        .child(div().flex_1())
        .child(sound_btn);

    if this.settings {
        // `.icon-btn.wide`: label and arrow share the key's ink-soft → ink hover color.
        let (back, feel) = key_button("back", &mut this.motion, cx);
        let ink = mix(opaque(INK_SOFT), opaque(INK), feel.hover);
        let back = back
            .px(px(12.0))
            .gap(px(6.0))
            .on_click(cx.listener(|this, _, _, _| this.settings = false))
            .child(icon_svg(BACK_ICON, 14.0, 1.7).text_color(ink))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(ink)
                    .child(t("Готово")),
            );
        bar = bar.child(back);
    } else {
        bar = bar.child(gear_btn);
    }
    bar
}

pub(crate) fn overview(snap: &Snapshot, this: &mut Universal, cx: &mut Context<Universal>) -> Div {
    let led_color = if snap.recording { RED } else if snap.busy { AMBER } else { GREEN };
    let led_glow = if snap.recording { 0xff3b30d9 } else if snap.busy { 0xffb000cc } else { 0x2fd67bcc };
    let status = t(if snap.recording {
        "ЗАПИСЬ"
    } else if snap.busy {
        "РАСПОЗНАВАНИЕ"
    } else {
        "ГОТОВ К ЗАПИСИ"
    });
    let has_text = !snap.insert_mode && !snap.transcript.trim().is_empty();
    let empty = if snap.insert_mode { snap.log.is_empty() } else { snap.transcript.trim().is_empty() };
    let last_was_backup = snap.log.last().is_some_and(|entry| matches!(&entry.event, LogEvent::Backup { .. }));

    let (device_label, device_led, device_glow) = match hid::device_name() {
        Some(name) if name.contains("(USB)") => ("VibeMic · USB".to_string(), GREEN, 0x2fd67bcc),
        Some(_) => (t("VibeMic · радио"), BLUE, 0x2d7ff9cc),
        None => (t("VibeMic не подключён"), OLED_FAINT, 0),
    };
    let live = device_glow != 0;
    let (device_led, device_glow) = led_colors(&mut this.motion, "device-led", opaque(device_led), device_glow);
    // `#device-pill { transition: color .12s }`
    let device_ink = this.motion.color("device-label", opaque(if live { OLED_INK } else { OLED_DIM }), FADE_MS);
    let device_pill = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(999.0))
        .px(px(11.0))
        .py(px(5.0))
        .bg(rgba(0xffffff0a))
        .border_1()
        .border_color(rgb(OLED_LINE))
        .child(dot(device_led, 7.0, device_glow, 7.0))
        .child(
            div()
                .text_size(px(11.5))
                .line_height(px(14.0))
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap()
                .text_color(device_ink)
                .child(device_label),
        );

    let battery = hid::device_name().map(|_| battery_pill(hid::battery()));

    let oled_status = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .min_h(px(26.0))
        .child({
            let (color, glow) = led_colors(&mut this.motion, "status-led", opaque(led_color), led_glow);
            pulsing("status-led", led(color, 9.0, glow), 1.0, snap.recording)
        })
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(12.0))
                .font_weight(FontWeight::BOLD)
                .font_family(MONO)
                .text_color(rgb(OLED_INK))
                .child(tracked(&status, 1.92)),
        )
        .child(div().flex_1())
        .children(battery)
        .child(device_pill);

    let hint = div()
        .mt(px(7.0))
        .min_h(px(16.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .text_color(rgb(OLED_DIM))
        .child(snap.status.clone());

    let draft = this.draft.as_ref().expect("draft initialized");
    let draft_screen = div()
        .flex_1()
        .min_h(px(0.0))
        .mt(px(12.0))
        .child(
            Textarea::new(draft)
                .w_full()
                .h_full()
                .appearance(false)
                .bordered(false)
                .text_size(px(17.0))
                .line_height(px(26.0))
                .text_color(rgb(OLED_INK)),
        );

    let ptt_rest = vec![
        shadow(0xffffff66, 0.0, 1.0, 0.0, 0.0, true),
        shadow(0x00000047, 0.0, -3.0, 6.0, 0.0, true),
        shadow(0x00000066, 0.0, 3.0, 7.0, 0.0, false),
    ];
    let ptt_recording = vec![
        shadow(0xff3b3052, 0.0, 0.0, 0.0, 3.0, false),
        shadow(0xff3b308c, 0.0, 0.0, 16.0, 0.0, false),
        shadow(0x00000047, 0.0, -3.0, 6.0, 0.0, true),
    ];
    let ptt_pressed = vec![shadow(0x00000073, 0.0, 2.0, 5.0, 0.0, true)];
    // .ptt-round: hover brightness(1.06); :active scale(.94) (.07s) + brightness(.92) and an
    // inset shadow (.12s); .recording swaps in the red halo (.12s).
    let ptt_id = SharedString::from("ptt");
    let ptt_feel = feel(&mut this.motion, &ptt_id, PTT_PRESS_MS);
    let recording = this.motion.flag("ptt:recording", snap.recording, FADE_MS);
    let brightness = lerp(lerp(1.0, 1.06, ptt_feel.hover), 0.92, ptt_feel.press_fx);
    let scale = 1.0 - 0.06 * ptt_feel.press;
    let ptt_shadows = blend_shadows(blend_shadows(ptt_rest, ptt_recording, recording), ptt_pressed, ptt_feel.press_fx);
    // The glyph carries `filter: drop-shadow(0 1px 1px rgba(0,0,0,.35))` in the web UI.
    // Its size is quantized so the press animation reuses a few rasterizations.
    let glyph = ((23.0 * scale) * 4.0).round() / 4.0;
    let mic_glyph = div()
        .relative()
        .size(px(glyph))
        .child(icon_svg(MIC_ICON, glyph, 1.9).absolute().top(px(1.0)).left_0().text_color(rgba(0x00000059)))
        .child(icon_svg(MIC_ICON, glyph, 1.9).absolute().top_0().left_0().text_color(rgb(0xffffff)));
    let ptt_face_el = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(54.0 * scale))
        .rounded_full()
        .bg(ptt_face(brightness))
        .border_1()
        .border_color(rgb(SIGNAL_DEEP))
        .shadow(ptt_shadows)
        .child(mic_glyph);
    // The hit area stays 54px while the face scales inside it, like a CSS transform.
    let ptt = div()
        .id(ptt_id.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(54.0))
        .mr(px(8.0))
        .cursor_pointer()
        .on_click(cx.listener(|_, _, _, _| dictation::send(Command::Toggle)))
        .child(ptt_face_el);
    let ptt = pulsing("ptt-pulse", track_input(ptt, ptt_id, cx), 1.1, snap.recording);

    let segmented = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .bg(rgb(OLED_2))
        .border_1()
        .border_color(rgb(OLED_LINE))
        .rounded(px(10.0))
        .p(px(3.0))
        .child(seg_button("seg-insert", t("Вставка"), snap.insert_mode, &mut this.motion, cx, |_, _, _, _| {
            dictation::send(Command::SetInsertMode(true))
        }))
        .child(seg_button("seg-buffer", t("Буфер"), !snap.insert_mode, &mut this.motion, cx, |_, _, _, _| {
            dictation::send(Command::SetInsertMode(false))
        }));

    // `.secondary.ghost`: hover lifts the wash and the ink, press sinks it a pixel.
    let copy_id = SharedString::from("copy");
    let copy = if has_text { feel(&mut this.motion, &copy_id, PRESS_MS) } else { Feel::default() };
    let copy_ink = mix(opaque(OLED_DIM), opaque(OLED_INK), copy.hover);
    let copy_btn = div()
        .id(copy_id.clone())
        .relative()
        .top(px(copy.press))
        .flex()
        .items_center()
        .gap(px(7.0))
        .rounded(px(9.0))
        .px(px(11.0))
        .py(px(7.0))
        .bg(mix_c(mix(0xffffff0b, 0xffffff14, copy.hover), rgba(0xffffff08).into(), copy.press_fx))
        .border_1()
        .border_color(rgb(OLED_LINE))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight::BOLD)
        .shadow(blend_shadows(
            vec![shadow(0xffffff0a, 0.0, 1.0, 0.0, 0.0, true)],
            vec![shadow(0x00000059, 0.0, 1.0, 2.0, 0.0, true)],
            copy.press_fx,
        ))
        .text_color(copy_ink)
        .opacity(if has_text { 1.0 } else { 0.38 })
        .child(icon_svg(COPY_ICON, 14.0, 1.7).text_color(copy_ink))
        .child(t("Копировать"));
    let copy_btn = if has_text {
        track_input(
            copy_btn.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                let text = this.draft_text(cx);
                dictation::send(Command::CopyText(text));
            })),
            copy_id,
            cx,
        )
    } else {
        copy_btn
    };

    let mut controls = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .border_t_1()
        .border_color(rgb(OLED_LINE))
        .mt(px(14.0))
        .pt(px(14.0))
        .child(ptt)
        .child(segmented);

    if !snap.insert_mode {
        controls = controls.child(copy_btn);
        if has_text {
            // `.primary`: hover brightness(1.06); press sinks a pixel with an inset shadow.
            let insert_id = SharedString::from("insert");
            let insert = feel(&mut this.motion, &insert_id, PRESS_MS);
            let glow = lerp(1.0, 1.06, insert.hover);
            let insert_btn = div()
                .id(insert_id.clone())
                .relative()
                .top(px(insert.press))
                .flex()
                .items_center()
                .gap(px(7.0))
                .rounded(px(9.0))
                .px(px(14.0))
                .py(px(7.0))
                .min_h(px(34.0))
                .bg(grad(150.0, bright(SIGNAL_HOT, glow), bright(SIGNAL_DEEP, glow)))
                .border_1()
                .border_color(rgb(SIGNAL_DEEP))
                .shadow(blend_shadows(
                    vec![
                        shadow(0xffffff59, 0.0, 1.0, 0.0, 0.0, true),
                        shadow(0x0000002e, 0.0, -2.0, 4.0, 0.0, true),
                        shadow(0x14120c3d, 0.0, 2.0, 4.0, 0.0, false),
                    ],
                    vec![shadow(0x00000047, 0.0, 1.0, 3.0, 0.0, true)],
                    insert.press_fx,
                ))
                .text_size(px(12.5))
                .line_height(px(16.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(0xffffff))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    let text = this.draft_text(cx);
                    dictation::send(Command::InsertText(text));
                }))
                .child(t("Вставить"));
            let insert_btn = track_input(insert_btn, insert_id, cx);
            controls = controls.child(insert_btn);
        }
    }

    let mut log_lines = div().flex().flex_col();
    for (index, entry) in snap.log.iter().rev().enumerate() {
        let (heading, label, copy) = match &entry.event {
            LogEvent::Transcript(text) => (None, text.clone(), Some(text)),
            LogEvent::Backup { app, result } => (
                Some(tf("Копия Parakeet · {0}", &[app])),
                match result { Ok(text) | Err(text) => text.clone() },
                result.as_ref().ok(),
            ),
            LogEvent::Submit(submit) => (
                None,
                tf("Ввод · {0} · {1}", &[&submit.app, &if submit.key == "cmdEnter" { "⌘Enter" } else { "Enter" }]),
                None,
            ),
        };
        let show_copy_icon = heading.is_some() && copy.is_some();
        let mut row = div()
            .id(format!("log-{index}"))
            .flex()
            .gap(px(8.0))
            .px(px(4.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .line_height(px(19.55))
                    .font_family(MONO)
                    .text_color(rgb(SIGNAL_HOT))
                    .child(format!("[{}]", entry.at)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.5))
                    .line_height(px(19.55))
                    .font_family(MONO)
                    .text_color(rgb(if copy.is_some() { OLED_INK } else { OLED_DIM }))
                    .when_some(heading, |line, heading| line.child(div().text_color(rgb(OLED_DIM)).child(heading)))
                    .child(label),
            )
            .when(show_copy_icon, |row| {
                row.child(div().flex_none().pt(px(2.0)).child(icon_svg(COPY_ICON, 14.0, 1.7).text_color(rgb(OLED_DIM))))
            });
        if let Some(text) = copy.cloned() {
            row = row
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff0f)))
                .on_click(cx.listener(move |_, _, _, _| {
                    dictation::send(Command::CopyText(text.clone()));
                }));
        }
        log_lines = log_lines.child(row);
    }
    let surface = if snap.insert_mode {
        scroll_area("session-log", &this.log_scroll, true, None, true, log_lines).flex_1().mt(px(12.0)).into_any()
    } else {
        draft_screen.into_any()
    };

    let oled = div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .rounded(px(18.0))
        .pt(px(16.0))
        .px(px(18.0))
        .pb(px(14.0))
        .bg(linear_gradient_stops(
            160.0,
            &[stop(OLED_1 << 8 | 0xff, 0.0), stop(OLED_0 << 8 | 0xff, 0.6), stop(0x050607ff, 1.0)],
        ))
        .border_1()
        .border_color(rgb(0x0c0d0f))
        .shadow(vec![
            shadow(0xffffff80, 0.0, 2.0, 3.0, 0.0, false),
            shadow(0x0f0d0a47, 0.0, 10.0, 24.0, 0.0, false),
            shadow(0x0f0d0a38, 0.0, 2.0, 6.0, 0.0, false),
            shadow(0x00000040, 0.0, -1.0, 2.0, 0.0, true),
        ])
        .text_color(rgb(OLED_INK))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .rounded(px(18.0))
                .bg(linear_gradient_stops(
                    115.0,
                    &[stop(0xffffff12, 0.0), stop(0xffffff05, 0.22), stop(0xffffff00, 0.4)],
                )),
        )
        .child(oled_status)
        .children((empty || (!snap.insert_mode && last_was_backup)).then_some(hint))
        .child(surface)
        .child(controls);

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .pt(px(2.0))
        .px(px(20.0))
        .pb(px(18.0))
        .child(oled)
}

pub(crate) fn card(title: &str, subtitle: &str, body: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .rounded(px(12.0))
        .bg(grad(160.0, ALU_0, ALU_1))
        .border_1()
        .border_color(rgb(ALU_EDGE))
        .shadow(vec![shadow(0xffffffbf, 0.0, 1.0, 0.0, 0.0, true), shadow(0x14120c1f, 0.0, 2.0, 6.0, 0.0, false)])
        .p(px(16.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(14.5))
                        .line_height(px(20.0))
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .text_color(rgb(INK))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(rgb(INK_SOFT))
                        .child(subtitle.to_string()),
                ),
        )
        .child(body)
}

// Selection eases the orange rim in and out (`selected` 0..1). The rim is an inset ring
// inside the border: an outer ring paints past the field, and the mic list (a scroll
// area that clips to its bounds) cut it off along the top and sides.
pub(crate) fn field_shell(selected: f32) -> Div {
    let shadows = blend_shadows(
        vec![],
        vec![shadow(0xff4d00ff, 0.0, 0.0, 0.0, 1.0, true)],
        selected,
    )
    .into_iter()
    .chain([shadow(0x14120c1a, 0.0, 1.0, 2.0, 0.0, true)])
    .collect::<Vec<_>>();
    div()
        .flex()
        .items_center()
        .gap(px(9.0))
        .min_h(px(36.0))
        .rounded(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .bg(grad(180.0, 0xfbfaf7, ALU_0))
        .border_1()
        .border_color(mix(opaque(ALU_EDGE), opaque(SIGNAL), selected))
        .shadow(shadows)
}

pub(crate) fn mic_option(
    id: impl Into<SharedString>,
    label: &str,
    selected: bool,
    motion: &mut Motion,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    let rim = motion.flag(&format!("{id}:selected"), selected, FADE_MS);
    let (color, glow) = led_colors(
        motion,
        &format!("{id}:dot"),
        opaque(if selected { SIGNAL_HOT } else { ALU_3 }),
        if selected { 0xff6a2699 } else { 0 },
    );
    field_shell(rim)
        .id(id)
        .cursor_pointer()
        .on_click(on_click)
        .child(dot(color, 7.0, glow, 6.0))
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(INK))
                .child(label.to_string()),
        )
}

pub(crate) fn toggle_row(
    id: impl Into<SharedString>,
    on: bool,
    motion: &mut Motion,
    label: &str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    let (color, glow) = led_colors(
        motion,
        &format!("{id}:dot"),
        opaque(if on { GREEN_DEEP } else { ALU_3 }),
        if on { 0x14ae5c80 } else { 0 },
    );
    field_shell(0.0)
        .id(id)
        .cursor_pointer()
        .on_click(on_click)
        .child(dot(color, 8.0, glow, 6.0))
        .child(
            div()
                .text_size(px(12.5))
                .line_height(px(18.0))
                .text_color(rgb(INK))
                .child(label.to_string()),
        )
}

// Hardware-tab language from the chassis (`.settings-nav button`): the selected tab is a
// raised aluminum cap; others wash white on hover. Background and ink ease over .12s.
pub(crate) fn tab_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
    motion: &mut Motion,
    cx: &mut Context<Universal>,
    on_click: impl Fn(&mut Universal, &ClickEvent, &mut Window, &mut Context<Universal>) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    let feel = feel(motion, &id, PRESS_MS);
    let cap = motion.flag(&format!("{id}:selected"), selected, FADE_MS);
    let wash = mix(0xffffff00, 0xffffff66, feel.hover);
    let ink = mix(opaque(INK_SOFT), opaque(INK), feel.hover);
    let button = div()
        .id(id.clone())
        .flex()
        .items_center()
        .justify_center()
        .min_h(px(32.0))
        .rounded(px(9.0))
        .px(px(14.0))
        .py(px(7.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(mix_c(wash, rgb(ALU_0).into(), cap), 0.0),
            linear_color_stop(mix_c(wash, rgb(ALU_2).into(), cap), 1.0),
        ))
        .border_1()
        .border_color(mix(ALU_EDGE << 8, opaque(ALU_EDGE), cap))
        .shadow(blend_shadows(vec![], key_cap(), cap))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight::BOLD)
        .text_color(mix_c(ink, rgb(INK).into(), cap))
        .cursor_pointer()
        .on_click(cx.listener(on_click))
        .child(label.into());
    track_input(button, id, cx)
}

// OLED segmented switch (Вставка / Буфер): the selected segment's darker cap and the
// ink ease over .12s; hover brightens an unselected label.
pub(crate) fn seg_button(
    id: &'static str,
    label: impl Into<SharedString>,
    selected: bool,
    motion: &mut Motion,
    cx: &mut Context<Universal>,
    on_click: impl Fn(&mut Universal, &ClickEvent, &mut Window, &mut Context<Universal>) + 'static,
) -> impl IntoElement {
    let id = SharedString::from(id);
    let feel = feel(motion, &id, PRESS_MS);
    let cap = motion.flag(&format!("{id}:selected"), selected, FADE_MS);
    let ink = mix(opaque(OLED_DIM), opaque(OLED_INK), feel.hover.max(cap));
    let button = div()
        .id(id.clone())
        .rounded(px(7.0))
        .px(px(10.0))
        .py(px(6.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(mix(0x2b313b00, 0x2b313bff, cap), 0.0),
            linear_color_stop(mix(0x20252d00, 0x20252dff, cap), 1.0),
        ))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
        .cursor_pointer()
        .on_click(cx.listener(on_click))
        .child(label.into());
    track_input(button, id, cx)
}

//! The settings pages behind the gear: General, Transcription and Hardware (the web
//! UI's `.settings-nav` sections). Hardware carries what used to need the Tauri
//! companion: USB flashing with pairing and backups, the button and sound check and the
//! PDM Probe.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::dictation::{self, Command, LinkStage, Snapshot};
use crate::faceplate::*;
use crate::i18n::{t, tf};
use crate::motion::{blend_shadows, Motion, PRESS_MS};
use crate::{audio, engine, firmware, hid, pdm, settings, Universal};

const ERROR_INK: u32 = 0xd2271d;
const VOLUME_SCAN_EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    General,
    Speech,
    Hardware,
}

/// A status line under a control: plain, success (green) or error (red).
#[derive(Clone, Debug)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

impl Notice {
    pub fn ok(text: impl Into<String>) -> Self {
        Self { text: text.into(), error: false }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self { text: text.into(), error: true }
    }
}

/// State of the Hardware page.
pub struct Hardware {
    pub volumes: Vec<firmware::Volume>,
    /// The chosen bootloader drive (its directory).
    pub volume: Option<String>,
    pub role: &'static str,
    pub flashing: bool,
    pub flash_notice: Option<Notice>,
    pub pair_input: Option<Entity<InputState>>,
    pub pair_notice: Option<Notice>,
    pub scanned: Option<Instant>,
    pub scanning: bool,
}

impl Default for Hardware {
    fn default() -> Self {
        Self {
            volumes: Vec::new(),
            volume: None,
            role: "transmitter",
            flashing: false,
            flash_notice: None,
            pair_input: None,
            pair_notice: None,
            scanned: None,
            scanning: false,
        }
    }
}

/// Called by the app's timer: keeps the bootloader drive list fresh on the Hardware page.
pub fn tick(this: &mut Universal, cx: &mut Context<Universal>) {
    let due = this.hardware.scanned.is_none_or(|at| at.elapsed() >= VOLUME_SCAN_EVERY);
    if this.settings && this.tab == Tab::Hardware && due && !this.hardware.flashing {
        scan_volumes(this, cx);
    }
}

fn scan_volumes(this: &mut Universal, cx: &mut Context<Universal>) {
    if this.hardware.scanning {
        return;
    }
    this.hardware.scanning = true;
    let task = cx.background_executor().spawn(async { firmware::find_bootloaders() });
    cx.spawn(async move |view, cx| {
        let volumes = task.await;
        let _ = view.update(cx, |this, cx| {
            let hardware = &mut this.hardware;
            hardware.scanning = false;
            hardware.scanned = Some(Instant::now());
            let still_there = hardware.volume.as_ref().is_some_and(|dir| volumes.iter().any(|v| &v.directory == dir));
            if !still_there {
                hardware.volume = (volumes.len() == 1).then(|| volumes[0].directory.clone());
            }
            if hardware.volumes != volumes {
                hardware.volumes = volumes;
                cx.notify();
            }
        });
    })
    .detach();
}

// ---- Shared pieces ----

fn text(size: f32, line: f32, color: u32, content: impl Into<SharedString>) -> Div {
    div().text_size(px(size)).line_height(px(line)).text_color(rgb(color)).child(content.into())
}

fn notice_line(notice: &Notice) -> Div {
    let color = if notice.error { ERROR_INK } else { GREEN_DEEP };
    text(11.5, 16.0, color, notice.text.clone())
}

fn hint(content: impl Into<SharedString>) -> Div {
    text(11.5, 16.0, INK_SOFT, content)
}

/// `.primary` (orange) and `.secondary` (aluminum) buttons with the web UI's hover and
/// press: brightness on hover, a one-pixel sink and an inset shadow on press.
fn action(
    id: impl Into<SharedString>,
    label: String,
    primary: bool,
    enabled: bool,
    motion: &mut Motion,
    cx: &mut Context<Universal>,
    on_click: impl Fn(&mut Universal, &ClickEvent, &mut Window, &mut Context<Universal>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let feel = feel(motion, &id, PRESS_MS);
    let (hover, press) = if enabled { (feel.hover, feel.press) } else { (0.0, 0.0) };
    let (background, border, ink, rest) = if primary {
        let lift = 1.0 + 0.06 * hover;
        (
            linear_gradient(
                150.0,
                linear_color_stop(rgb(bright(SIGNAL_HOT, lift)), 0.0),
                linear_color_stop(rgb(bright(SIGNAL_DEEP, lift)), 1.0),
            ),
            SIGNAL_DEEP,
            0xffffff,
            vec![
                shadow(0xffffff59, 0.0, 1.0, 0.0, 0.0, true),
                shadow(0x0000002e, 0.0, -2.0, 4.0, 0.0, true),
                shadow(0x14120c3d, 0.0, 2.0, 4.0, 0.0, false),
            ],
        )
    } else {
        (key_face(1.0 + 0.03 * hover), ALU_EDGE, INK, key_cap())
    };
    let shadows = if enabled { blend_shadows(rest, key_pressed(), feel.press_fx) } else { vec![] };
    let button = div()
        .id(id.clone())
        .relative()
        .top(px(press))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_h(px(32.0))
        .rounded(px(9.0))
        .px(px(14.0))
        .py(px(7.0))
        .bg(background)
        .border_1()
        .border_color(rgb(border))
        .shadow(shadows)
        .text_size(px(12.5))
        .line_height(px(16.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(ink))
        .whitespace_nowrap()
        .child(label);
    if enabled {
        track_input(button.cursor_pointer().on_click(cx.listener(on_click)), id, cx).into_any_element()
    } else {
        button.opacity(0.5).into_any_element()
    }
}

fn actions(children: Vec<AnyElement>) -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.0)).children(children)
}

/// `.pins`: label on the left, monospaced value on the right, hairlines between rows.
fn pins(rows: Vec<(String, String)>) -> Div {
    div().flex().flex_col().children(rows.into_iter().map(|(label, value)| {
        div()
            .flex()
            .justify_between()
            .gap(px(10.0))
            .border_t_1()
            .border_color(rgb(ALU_LINE))
            .py(px(6.0))
            .child(text(12.0, 16.0, INK_SOFT, label))
            .child(div().font_family(MONO).child(text(12.0, 16.0, INK, value)))
    }))
}

fn progress(fraction: f32) -> Div {
    div()
        .w_full()
        .h(px(8.0))
        .rounded(px(6.0))
        .bg(rgb(ALU_3))
        .shadow(vec![shadow(0x14120c26, 0.0, 1.0, 2.0, 0.0, true)])
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0.0, 1.0)))
                .rounded(px(6.0))
                .bg(grad(90.0, SIGNAL_HOT, SIGNAL)),
        )
}

/// `.tag`: a small monospaced label in a hairline frame.
fn tag(content: impl Into<SharedString>, color: u32) -> Div {
    div()
        .flex_none()
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(rgb(ALU_EDGE))
        .bg(rgba(0xffffff80))
        .font_family(MONO)
        .font_weight(FontWeight::BOLD)
        .child(text(9.5, 12.0, color, content))
}

fn play(wav: &Arc<Vec<u8>>) {
    let path = std::env::temp_dir().join(format!("vibemic-check-{}.wav", uuid::Uuid::new_v4()));
    if std::fs::write(&path, wav.as_slice()).is_ok() {
        std::thread::spawn(move || {
            let _ = std::process::Command::new("/usr/bin/afplay").arg(&path).status();
            let _ = std::fs::remove_file(&path);
        });
    }
}

fn save_wav(wav: Arc<Vec<u8>>, name: &'static str, cx: &mut Context<Universal>) {
    let directory = dirs_downloads();
    let chosen = cx.prompt_for_new_path(&directory, Some(name));
    cx.spawn(async move |_, _| {
        if let Ok(Ok(Some(path))) = chosen.await {
            let _ = settings::write_private(&path, &wav);
        }
    })
    .detach();
}

fn dirs_downloads() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into())).join("Downloads")
}

// ---- The page ----

pub fn settings(snap: &Snapshot, this: &mut Universal, window: &mut Window, cx: &mut Context<Universal>) -> Div {
    let nav = nav(this, cx);
    let page = match this.tab {
        Tab::General => general(snap, this, cx),
        Tab::Speech => speech(this, cx),
        Tab::Hardware => hardware(snap, this, window, cx),
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .child(nav)
        .child(scroll_area("settings-scroll", &this.settings_scroll, false, None, false, page).flex_1())
}

fn nav(this: &mut Universal, cx: &mut Context<Universal>) -> Div {
    let mut row = div().flex().flex_none().gap(px(6.0)).px(px(18.0)).pt(px(2.0)).pb(px(12.0));
    for (tab, label, id) in [
        (Tab::General, "Общие", "tab-general"),
        (Tab::Speech, "Распознавание", "tab-speech"),
        (Tab::Hardware, "Платы", "tab-hardware"),
    ] {
        row = row.child(tab_button(id, t(label), this.tab == tab, &mut this.motion, cx, move |this, _, _, cx| {
            if this.tab != tab {
                this.tab = tab;
                this.settings_scroll.set_offset(point(px(0.0), px(0.0)));
                if tab == Tab::Speech {
                    this.mics = audio::input_names();
                }
                if tab == Tab::Hardware {
                    scan_volumes(this, cx);
                }
            }
        }));
    }
    row
}

fn page(children: Vec<AnyElement>) -> Div {
    div().flex().flex_col().gap(px(12.0)).px(px(20.0)).pt(px(2.0)).pb(px(24.0)).children(children)
}

fn pair(left: impl IntoElement, right: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .gap(px(12.0))
        .child(div().flex_1().min_w(px(0.0)).child(left))
        .child(div().flex_1().min_w(px(0.0)).child(right))
        .into_any_element()
}

// ---- General ----

fn general(snap: &Snapshot, this: &mut Universal, cx: &mut Context<Universal>) -> Div {
    let native_body = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(toggle_row(
            "native-row",
            snap.native,
            &mut this.motion,
            &t(if snap.native { "Их встроенная диктовка" } else { "Запись VibeMic" }),
            cx.listener(|_, _, _, _| {
                let current = dictation::snapshot().native;
                dictation::send(Command::SetNative(!current));
            }),
        ))
        .when(snap.native, |body| {
            body.child(hint(t("Обновите прошивку подключённой платы. В Claude Desktop откройте Settings → Desktop app → Dictation shortcut и выберите Command+D.")))
        });
    let native_card = card(&t("Codex и Claude"), &t("Диктовка по кнопке передатчика."), native_body);

    let submit_card = submit_card(this, cx);

    let insert_card = card(
        &t("Место вставки"),
        &t("Куда попадает текст."),
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(tab_button("set-insert", t("Вставка"), snap.insert_mode, &mut this.motion, cx, |_, _, _, _| {
                dictation::send(Command::SetInsertMode(true))
            }))
            .child(tab_button("set-buffer", t("Буфер"), !snap.insert_mode, &mut this.motion, cx, |_, _, _, _| {
                dictation::send(Command::SetInsertMode(false))
            })),
    );
    let sound_card = card(
        &t("Звук"),
        &t("Сигналы записи."),
        toggle_row(
            "sound-row",
            snap.sound,
            &mut this.motion,
            &t(if snap.sound { "Звук включён" } else { "Звук выключен" }),
            cx.listener(|_, _, _, _| {
                let current = dictation::snapshot().sound;
                dictation::send(Command::SetSound(!current));
            }),
        ),
    );

    let english = crate::i18n::english();
    let language_card = card(
        &t("Язык интерфейса"),
        &t("Выберите язык интерфейса приложения. Parakeet определяет язык речи автоматически."),
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(tab_button("lang-ru", "Русский", !english, &mut this.motion, cx, |this, _, window, cx| {
                set_language(this, false, window, cx)
            }))
            .child(tab_button("lang-en", "English", english, &mut this.motion, cx, |this, _, window, cx| {
                set_language(this, true, window, cx)
            })),
    );

    let trusted = crate::insert::accessibility_trusted(false);
    let access_body = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(if trusted {
            notice_line(&Notice::ok(t("Доступ разрешён.")))
        } else {
            hint(t("Разрешите VibeMic доступ в System Settings → Privacy & Security → Accessibility."))
        })
        .when(!trusted, |body| {
            body.child(actions(vec![action("access", t("Доступ к окну"), false, true, &mut this.motion, cx, |_, _, _, _| {
                crate::insert::accessibility_trusted(true);
            })]))
        });
    let access_card = card(&t("Доступ к окну"), &t("Нужен, чтобы вставлять текст в поле под курсором и отправлять его."), access_body);

    let busy = snap.recording || snap.busy;
    let mut profile_body = div().flex().flex_col().gap(px(10.0)).child(actions(vec![
        action("profile-import", t("Импортировать профиль"), false, !busy, &mut this.motion, cx, |_, _, _, cx| {
            import_profile(cx)
        }),
        action("profile-export", t("Экспортировать профиль"), false, true, &mut this.motion, cx, |_, _, _, cx| {
            export_profile(cx)
        }),
    ]));
    if let Some(notice) = &this.profile_notice {
        profile_body = profile_body.child(notice_line(notice));
    }
    let profile_card = card(&t("Профиль VibeMic"), &t("В JSON сохраняются код радиопары и режим диктовки."), profile_body);

    page(vec![
        native_card.into_any_element(),
        access_card.into_any_element(),
        submit_card,
        pair(insert_card, sound_card),
        language_card.into_any_element(),
        profile_card.into_any_element(),
        div()
            .flex()
            .justify_center()
            .font_family(MONO)
            .child(text(11.0, 14.0, INK_FAINT, format!("VibeMic {}", env!("CARGO_PKG_VERSION"))))
            .into_any_element(),
    ])
}

fn set_language(this: &mut Universal, english: bool, window: &mut Window, cx: &mut Context<Universal>) {
    if crate::i18n::english() == english {
        return;
    }
    if settings::update(|settings| settings.ui_language = if english { "en" } else { "ru" }.into()).is_ok() {
        crate::i18n::set_english(english);
        dictation::reset_status();
        // Only the placeholder changes: the draft keeps any edits made to it.
        if let Some(draft) = &this.draft {
            draft.update(cx, |state, cx| state.set_placeholder(t("Здесь появится текст диктовки…"), window, cx));
        }
        cx.notify();
    }
}

fn import_profile(cx: &mut Context<Universal>) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(t("Импортировать профиль").into()),
    });
    cx.spawn(async move |view, cx| {
        let Ok(Ok(Some(paths))) = chosen.await else { return };
        let Some(path) = paths.into_iter().next() else { return };
        let outcome = settings::read_profile(&path).and_then(settings::apply_profile);
        let _ = view.update(cx, |this, cx| {
            this.profile_notice = Some(match outcome {
                Ok(saved) => {
                    dictation::send(Command::SetNative(saved.native()));
                    this.hardware.pair_input = None;
                    Notice::ok(t("Профиль импортирован."))
                }
                Err(error) => Notice::error(t(&error)),
            });
            cx.notify();
        });
    })
    .detach();
}

fn export_profile(cx: &mut Context<Universal>) {
    let chosen = cx.prompt_for_new_path(&dirs_downloads(), Some("VibeMic-profile.json"));
    cx.spawn(async move |view, cx| {
        let Ok(Ok(Some(path))) = chosen.await else { return };
        let outcome = settings::write_private(&path, settings::export_profile(&settings::get()).as_bytes());
        let _ = view.update(cx, |this, cx| {
            this.profile_notice = Some(match outcome {
                Ok(()) => Notice::ok(t("Профиль экспортирован.")),
                Err(error) => Notice::error(t(&error)),
            });
            cx.notify();
        });
    })
    .detach();
}

fn submit_card(this: &mut Universal, cx: &mut Context<Universal>) -> AnyElement {
    let registry = this.apps.clone();
    let default_key = registry.get("defaultKey").and_then(serde_json::Value::as_str).unwrap_or("enter");
    let mut body = div().flex().flex_col().gap(px(10.0));
    let mut default_seg = div().flex().items_center().gap(px(6.0));
    for (key, label) in [("enter", "Enter"), ("cmdEnter", "⌘Enter")] {
        default_seg = default_seg.child(tab_button(
            format!("submit-default-{key}"),
            label,
            default_key == key,
            &mut this.motion,
            cx,
            move |this, _, _, _| match crate::apps::set_default(key) {
                Ok(registry) => this.apps = registry,
                Err(error) => dictation::trace(error),
            },
        ));
    }
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().font_weight(FontWeight::BOLD).child(text(11.5, 14.0, INK_SOFT, t("ПО УМОЛЧАНИЮ"))))
            .child(default_seg),
    );
    let entries = registry.get("apps").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
    if entries.is_empty() {
        body = body.child(text(11.5, 16.0, INK_FAINT, t("Список заполняется приложениями, куда VibeMic вставлял текст.")));
    }
    for (index, app) in entries.iter().enumerate() {
        let bundle = app.get("bundleId").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
        let name = app
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.is_empty())
            .unwrap_or(&bundle)
            .to_string();
        let current = app.get("key").and_then(serde_json::Value::as_str).unwrap_or("default");
        let mut seg = div().flex().items_center().gap(px(6.0));
        for (key, label) in [("default", t("По умолчанию")), ("enter", "Enter".into()), ("cmdEnter", "⌘Enter".into())] {
            let bundle = bundle.clone();
            seg = seg.child(tab_button(
                format!("submit-{index}-{key}"),
                label,
                current == key,
                &mut this.motion,
                cx,
                move |this, _, _, _| match crate::apps::set_key(&bundle, key) {
                    Ok(registry) => this.apps = registry,
                    Err(error) => dictation::trace(error),
                },
            ));
        }
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_x_hidden()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::MEDIUM)
                        .child(text(13.0, 18.0, INK, name)),
                )
                .child(seg),
        );
    }
    card(&t("Кнопка ввода"), &t("Вторая кнопка передатчика отправляет сообщение в активном приложении."), body)
        .into_any_element()
}

// ---- Transcription ----

fn speech(this: &mut Universal, cx: &mut Context<Universal>) -> Div {
    let mut mic_buttons = div().flex().flex_col().gap(px(6.0)).child(mic_option(
        "mic-auto",
        &t("VibeMic автоматически (донгл)"),
        this.mic_choice.is_none(),
        &mut this.motion,
        cx.listener(|this, _, _, _| choose_mic(this, None)),
    ));
    for (index, name) in this.mics.clone().into_iter().enumerate() {
        let selected = this.mic_choice.as_deref() == Some(name.as_str());
        let label = name.clone();
        mic_buttons = mic_buttons.child(mic_option(
            format!("mic-{index}"),
            &label,
            selected,
            &mut this.motion,
            cx.listener(move |this, _, _, _| choose_mic(this, Some(name.clone()))),
        ));
    }
    let mic_list = scroll_area("mic-scroll", &this.mic_scroll, false, Some(160.0), true, mic_buttons);
    let mic_body = div().flex().flex_col().gap(px(10.0)).child(mic_list).child(actions(vec![action(
        "refresh-mics",
        t("Найти микрофоны"),
        false,
        true,
        &mut this.motion,
        cx,
        |this, _, _, _| this.mics = audio::input_names(),
    )]));
    let mic_card = card(&t("Микрофон"), &t("Источник записи для диктовки."), mic_body);

    page(vec![mic_card.into_any_element(), model_card(this, cx)])
}

fn choose_mic(this: &mut Universal, name: Option<String>) {
    this.mic_choice = name.clone();
    audio::set_preferred(name.clone());
    let _ = settings::update(|settings| settings.microphone = name.unwrap_or_default());
}

fn megabytes(bytes: u64) -> String {
    format!("{}", (bytes as f64 / 1_000_000.0).round() as u64)
}

fn model_card(this: &mut Universal, cx: &mut Context<Universal>) -> AnyElement {
    let state = engine::model_state();
    let (label, color) = if state.progress.is_some() {
        (t("ЗАГРУЗКА"), SIGNAL_DEEP)
    } else if state.installed {
        (t("УСТАНОВЛЕНА"), GREEN_DEEP)
    } else if state.damaged {
        (t("ПОВРЕЖДЕНА"), RED)
    } else {
        (t("714 МБ"), SIGNAL_DEEP)
    };
    let description = if state.damaged && state.progress.is_none() {
        t("Локальный файл не прошёл проверку. Скачайте проверенную копию.")
    } else {
        t("Локальное распознавание на 25 языках, включая русский и английский. Язык определяется автоматически.")
    };
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(div().flex().child(tag(label, color)))
        .child(hint(description));
    if let Some((received, total)) = state.progress {
        body = body
            .child(progress(received as f32 / total.max(1) as f32))
            .child(hint(tf("Загружено {0} из {1} МБ", &[&megabytes(received), &megabytes(total)])))
            .child(actions(vec![action("model-cancel", t("Отменить"), false, true, &mut this.motion, cx, |_, _, _, _| {
                engine::cancel_model()
            })]));
    } else if !state.installed {
        let label = if state.damaged { t("Скачать заново") } else { tf("Скачать · {0}", &[&t("714 МБ")]) };
        body = body.child(actions(vec![action("model-install", label, true, true, &mut this.motion, cx, |_, _, _, _| {
            engine::install_model()
        })]));
    }
    if let Some(error) = &state.error {
        body = body.child(notice_line(&Notice::error(t(error))));
    }
    card(&t("Модель Parakeet"), "NVIDIA Parakeet TDT v3", body).into_any_element()
}

// ---- Hardware ----

fn hardware(snap: &Snapshot, this: &mut Universal, window: &mut Window, cx: &mut Context<Universal>) -> Div {
    let connected = hid::device_name().is_some();
    let device = if !connected {
        t("VibeMic не подключён")
    } else if hid::wired() {
        t("Микрофон подключён по USB")
    } else {
        t("Донгл подключён")
    };
    let (led, glow) = if connected { (GREEN, 0x2fd67bcc) } else { (ALU_3, 0) };
    let connection = card(
        &t("Подключение"),
        &t("Прошейте две платы Pro Micro nRF52840 и подключите донгл."),
        div()
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(dot(rgb(led).into(), 8.0, rgba(glow).into(), 6.0))
            .child(text(12.5, 18.0, INK, device))
            .when(!connected, |row| row.child(hint(t("Подключите передатчик по USB или используйте донгл.")))),
    );

    page(vec![
        connection.into_any_element(),
        link_card(snap, this, connected, cx),
        firmware_card(snap, this, cx),
        pairing_card(this, window, cx),
        pdm_card(snap, this, cx),
    ])
}

fn link_card(snap: &Snapshot, this: &mut Universal, connected: bool, cx: &mut Context<Universal>) -> AnyElement {
    let link = snap.link.clone();
    let running = link.as_ref().is_some_and(|link| link.stage != LinkStage::Done);
    let can_start = connected && !snap.recording && !snap.busy && !pdm::running();
    let toggle = if running {
        action("link-toggle", t("Отменить"), false, true, &mut this.motion, cx, |_, _, _, _| {
            dictation::send(Command::LinkCheckCancel)
        })
    } else {
        action("link-toggle", t("Начать проверку"), false, can_start, &mut this.motion, cx, |_, _, _, _| {
            dictation::send(Command::LinkCheckStart)
        })
    };
    let mut body = div().flex().flex_col().gap(px(10.0)).child(actions(vec![toggle]));
    match &link {
        Some(link) => {
            body = body.child(match link.success {
                Some(success) => notice_line(&Notice { text: link.message.clone(), error: !success }),
                None => hint(link.message.clone()),
            });
        }
        None => {
            body = body.child(hint(t(if connected {
                "Нажмите «Начать проверку», затем говорите, удерживая PTT."
            } else {
                "Подключите микрофон по USB или подключите донгл."
            })));
        }
    }
    if let Some(release) = link.as_ref().and_then(|link| link.release) {
        body = body.child(pins(vec![
            (
                t("Минимальный сигнал"),
                release.weakest_dbm.map_or("—".into(), |dbm| tf("−{0} дБм", &[&dbm.unsigned_abs()])),
            ),
            (t("Тишина вместо пропусков"), tf("{0} мс", &[&release.silent_ms])),
            (t("Ошибки USB-аудио"), release.usb_errors.to_string()),
        ]));
    }
    if let Some(wav) = link.as_ref().and_then(|link| link.wav.clone()) {
        body = body.child(actions(vec![action("link-play", t("Прослушать"), false, true, &mut this.motion, cx, move |_, _, _, _| {
            play(&wav)
        })]));
    }
    card(&t("Проверка кнопки и звука"), &t("Запишите и прослушайте фразу с передатчика перед настройкой распознавания."), body)
        .into_any_element()
}

fn firmware_card(snap: &Snapshot, this: &mut Universal, cx: &mut Context<Universal>) -> AnyElement {
    let hardware = &this.hardware;
    let selected = hardware.volume.clone();
    let volume = hardware.volumes.iter().find(|volume| Some(&volume.directory) == selected.as_ref()).cloned();
    let busy = hardware.flashing || pdm::running() || snap.recording;

    let mut drives = div().flex().flex_col().gap(px(6.0));
    for (index, entry) in hardware.volumes.clone().into_iter().enumerate() {
        let name = std::path::Path::new(&entry.directory)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| entry.directory.clone());
        let directory = entry.directory.clone();
        drives = drives.child(mic_option(
            format!("drive-{index}"),
            &format!("{name} · {}", entry.model),
            selected.as_deref() == Some(entry.directory.as_str()),
            &mut this.motion,
            cx.listener(move |this, _, _, _| this.hardware.volume = Some(directory.clone())),
        ));
    }
    let volume_status = match &volume {
        Some(volume) => tf("Разметка S140 v{0} · приложение 0x{1}.", &[&volume.version, &format!("{:x}", volume.address)]),
        None if !this.hardware.volumes.is_empty() => t("Выберите диск загрузчика."),
        None => t("Диск ещё не найден. Введите плату в режим загрузчика и обновите список."),
    };

    let mut roles = div().flex().flex_col().gap(px(6.0));
    for role in firmware::ROLES {
        roles = roles.child(mic_option(
            format!("role-{role}"),
            &t(firmware::role_label(role)),
            this.hardware.role == role,
            &mut this.motion,
            cx.listener(move |this, _, _, _| this.hardware.role = role),
        ));
    }

    let flash_label = if this.hardware.flashing { t("Подготовка и запись…") } else { t("Прошить плату") };
    let can_flash = volume.is_some() && !busy;
    let buttons = actions(vec![
        action("fw-backups", t("Резервные копии"), false, true, &mut this.motion, cx, |_, _, _, cx| {
            let root = firmware::backup_root();
            let _ = std::fs::create_dir_all(&root);
            cx.open_with_system(&root);
        }),
        action("fw-choose", t("Указать диск"), false, !busy, &mut this.motion, cx, |_, _, _, cx| choose_volume(cx)),
        action("fw-refresh", t("Обновить"), false, !busy, &mut this.motion, cx, |this, _, _, cx| scan_volumes(this, cx)),
        action("fw-flash", flash_label, true, can_flash, &mut this.motion, cx, |this, _, window, cx| {
            confirm_flash(this, window, cx)
        }),
    ]);

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(div().font_weight(FontWeight::BOLD).child(text(11.5, 14.0, INK_SOFT, t("ДИСК ЗАГРУЗЧИКА"))))
        .when(!this.hardware.volumes.is_empty(), |body| body.child(drives))
        .child(hint(volume_status))
        .child(div().font_weight(FontWeight::BOLD).child(text(11.5, 14.0, INK_SOFT, t("РОЛЬ ПЛАТЫ"))))
        .child(roles);
    if this.hardware.role == "transmitter-v2-battery" {
        body = body.child(hint(t("Вариант nice!nano v2 измеряет батарею через VDDH. Для SuperMini и других клонов сначала проверьте схему питания. Обновите также донгл для передачи заряда по радио.")));
    }
    body = body.child(buttons);
    if let Some(notice) = &this.hardware.flash_notice {
        body = body.child(notice_line(notice));
    }
    card(&t("Прошивка по USB"), &t("Подключите одну плату и дважды быстро замкните RST и GND."), body).into_any_element()
}

fn choose_volume(cx: &mut Context<Universal>) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(t("Указать диск").into()),
    });
    cx.spawn(async move |view, cx| {
        let Ok(Ok(Some(paths))) = chosen.await else { return };
        let Some(path) = paths.into_iter().next() else { return };
        let inspected = firmware::inspect_bootloader(&path);
        let _ = view.update(cx, |this, cx| {
            match inspected {
                Ok(volume) => {
                    if !this.hardware.volumes.contains(&volume) {
                        this.hardware.volumes.push(volume.clone());
                    }
                    this.hardware.volume = Some(volume.directory);
                    this.hardware.flash_notice = None;
                }
                Err(error) => this.hardware.flash_notice = Some(Notice::error(t(&error))),
            }
            cx.notify();
        });
    })
    .detach();
}

fn confirm_flash(this: &mut Universal, window: &mut Window, cx: &mut Context<Universal>) {
    let Some(volume) = this
        .hardware
        .volumes
        .iter()
        .find(|volume| Some(&volume.directory) == this.hardware.volume.as_ref())
        .cloned()
    else {
        return;
    };
    let role = this.hardware.role;
    let label = t(firmware::role_label(role));
    let pair_code = settings::get().pair_code;
    let backup = if volume.has_current {
        t("Перед записью VibeMic сохранит резервную копию.")
    } else {
        t("На диске отсутствует CURRENT.UF2. Резервная копия недоступна.")
    };
    let address = if role == "mic-probe" {
        t("В режиме диагностики запись идёт по USB. После проверки выберите обычный передатчик.")
    } else if !pair_code.is_empty() {
        tf("В прошивку будет записан код пары {0}.", &[&pair_code])
    } else {
        t("В прошивке будет использован стендовый адрес.")
    };
    let detail = tf(
        "Приложение на плате {0} будет заменено. {1} {2} Во время записи оставьте кабель подключённым.",
        &[&volume.model, &address, &backup],
    );
    let answer = window.prompt(
        PromptLevel::Warning,
        &tf("Прошить как «{0}»?", &[&label]),
        Some(&detail),
        &[PromptButton::Ok(t("Записать UF2").into()), PromptButton::Cancel(t("Отмена").into())],
        cx,
    );
    cx.spawn(async move |view, cx| {
        if answer.await != Ok(0) {
            return;
        }
        let Ok(task) = view.update(cx, |this, cx| {
            this.hardware.flashing = true;
            this.hardware.flash_notice = None;
            cx.notify();
            let directory = volume.directory.clone();
            let identity = volume.identity.clone();
            cx.background_executor().spawn(async move {
                firmware::flash_firmware(
                    &directory,
                    role,
                    &firmware::resources(),
                    &identity,
                    &firmware::backup_root(),
                    &pair_code,
                )
            })
        }) else {
            return;
        };
        let outcome = task.await;
        let _ = view.update(cx, |this, cx| {
            this.hardware.flashing = false;
            this.hardware.flash_notice = Some(match outcome {
                Ok(result) => {
                    let saved = if result.backup_saved { t("Резервная копия сохранена. ") } else { String::new() };
                    Notice::ok(tf("{0}Образ «{1}» передан. Дождитесь перезагрузки платы.", &[&saved, &label]))
                }
                Err(error) => Notice::error(t(&error)),
            });
            this.hardware.scanned = None;
            cx.notify();
        });
    })
    .detach();
}

fn pairing_card(this: &mut Universal, window: &mut Window, cx: &mut Context<Universal>) -> AnyElement {
    let saved = settings::get().pair_code;
    let input = this
        .hardware
        .pair_input
        .get_or_insert_with(|| {
            let saved = saved.clone();
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(t("Например 8B27-3DE4"));
                state.set_value(saved, window, cx);
                state
            })
        })
        .clone();
    let typed = input.read(cx).value().trim().to_uppercase();
    let changed = typed != saved;
    let busy = this.hardware.flashing;

    let field = field_shell(0.0)
        .px(px(2.0))
        .font_family(MONO)
        .child(Input::new(&input).appearance(false).bordered(false).w_full().text_size(px(13.0)));
    let generate = action("pair-generate", t("Сгенерировать"), false, !busy, &mut this.motion, cx, |this, _, window, cx| {
        if let Some(input) = &this.hardware.pair_input {
            let code = firmware::generate_pair_code();
            input.update(cx, |state, cx| state.set_value(code, window, cx));
        }
    });
    let copy_code = saved.clone();
    let copy = action(
        "pair-copy",
        t("Скопировать код"),
        false,
        !saved.is_empty() && !changed && !busy,
        &mut this.motion,
        cx,
        move |this, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copy_code.clone()));
            this.hardware.pair_notice = Some(Notice::ok(t("Код скопирован.")));
        },
    );
    let save = action("pair-save", t("Сохранить код"), true, changed && !busy, &mut this.motion, cx, |this, _, window, cx| {
        let Some(input) = this.hardware.pair_input.clone() else { return };
        let value = input.read(cx).value().to_string();
        this.hardware.pair_notice = Some(match firmware::normalize_pair_code(&value) {
            Ok(code) => match settings::update(|settings| settings.pair_code = code.clone()) {
                Ok(_) => {
                    input.update(cx, |state, cx| state.set_value(code, window, cx));
                    Notice::ok(t("Настройка сохранена. Прошейте обе платы, чтобы применить её."))
                }
                Err(error) => Notice::error(t(&error)),
            },
            Err(error) => Notice::error(t(&error)),
        });
    });

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(text(12.0, 16.0, INK_SOFT, t("Действующий код")))
                .child(tag(if saved.is_empty() { t("Стендовый адрес") } else { saved.clone() }, SIGNAL_DEEP)),
        )
        .child(hint(t("Прошейте обе платы с одним кодом. На другом компьютере введите сохранённый код перед прошивкой. Пустое поле возвращает стендовый адрес.")))
        .child(field)
        .child(actions(vec![generate, copy, save]));
    if let Some(notice) = &this.hardware.pair_notice {
        body = body.child(notice_line(notice));
    }
    card(&t("Код радиопары"), &t("Код для следующей прошивки"), body).into_any_element()
}

fn pdm_card(snap: &Snapshot, this: &mut Universal, cx: &mut Context<Universal>) -> AnyElement {
    let stage = pdm::stage();
    let running = pdm::running();
    let blocked = snap.recording || snap.busy || this.hardware.flashing || dictation::link_active(snap.link.as_ref());
    let record = if running {
        let cancelling = stage == Some(pdm::Stage::Cancelling);
        action(
            "pdm-record",
            t(if cancelling { "Завершаем…" } else { "Отменить" }),
            true,
            !cancelling,
            &mut this.motion,
            cx,
            |_, _, _, _| pdm::cancel(),
        )
    } else {
        action("pdm-record", t("Записать 3 секунды"), true, !blocked, &mut this.motion, cx, |_, _, _, _| pdm::start())
    };
    let prepare = action("pdm-prepare", t("Выбрать PDM Probe"), false, !running && !blocked, &mut this.motion, cx, |this, _, _, _| {
        this.hardware.role = "mic-probe";
    });
    let restore = action(
        "pdm-restore",
        t("Выбрать обычный передатчик"),
        false,
        !running && !blocked,
        &mut this.motion,
        cx,
        |this, _, _, _| this.hardware.role = "transmitter",
    );
    let status = match &stage {
        None => hint(t("Подключите передатчик с прошивкой PDM Probe по USB.")),
        Some(pdm::Stage::Opening) => hint(t("Открываем USB-порт PDM Probe…")),
        Some(pdm::Stage::Recording) => hint(t("Записываем три секунды. Говорите в микрофон.")),
        Some(pdm::Stage::Receiving) => hint(t("Получаем запись с платы…")),
        Some(pdm::Stage::Cancelling) => hint(t("Отменяем проверку. Завершаем получение записи с платы…")),
        Some(pdm::Stage::Failed(error)) => notice_line(&Notice::error(t(error))),
        Some(pdm::Stage::Done { levels, .. }) => {
            let silent = levels.peak.is_none();
            notice_line(&Notice {
                text: t(if silent {
                    "В записи тишина. Проверьте питание и проводку PDM."
                } else if levels.clipped > 0 {
                    "Запись получена, но есть клиппинг. Уменьшите усиление или отодвиньте микрофон."
                } else {
                    "Запись получена. Прослушайте её и проверьте уровни."
                }),
                error: silent || levels.clipped > 0,
            })
        }
    };
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(hint(t("Подключите внешний микрофон к передатчику и прошейте PDM Probe. Запись трёх секунд поможет проверить питание, проводку и уровень звука.")))
        .child(actions(vec![prepare, record, restore]))
        .child(status);
    if let Some(pdm::Stage::Done { levels, wav }) = stage {
        let dbfs = |value: Option<f64>| value.map_or("−∞ dBFS".to_string(), |value| format!("{value:.1} dBFS"));
        body = body.child(pins(vec![
            (t("Пиковый уровень"), dbfs(levels.peak)),
            (t("RMS без DC"), dbfs(levels.rms)),
            (t("DC-смещение"), tf("{0} отсч.", &[&format!("{:.1}", levels.dc)])),
            (t("Отсчёты с клиппингом"), levels.clipped.to_string()),
        ]));
        let (play_wav, save) = (wav.clone(), wav);
        body = body.child(actions(vec![
            action("pdm-play", t("Прослушать"), false, true, &mut this.motion, cx, move |_, _, _, _| play(&play_wav)),
            action("pdm-save", t("Сохранить WAV"), false, true, &mut this.motion, cx, move |_, _, _, cx| {
                save_wav(save.clone(), "VibeMic-PDM.wav", cx)
            }),
        ]));
    }
    card(&t("Проверка PDM по USB"), &t("Диагностика микрофона передатчика."), body).into_any_element()
}

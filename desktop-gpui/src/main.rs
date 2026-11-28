mod approval;
mod apps;
mod audio;
mod dictation;
mod dock;
mod engine;
mod faceplate;
mod firmware;
mod hid;
mod hotkey;
mod i18n;
mod insert;
mod motion;
mod native;
mod pages;
mod pdm;
mod settings;
mod sound;

use std::time::Duration;

use gpui_kit::component::input::TextareaState;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

actions!(vibemic, [Quit]);

struct Universal {
    draft: Option<Entity<TextareaState>>,
    last_transcript: String,
    settings: bool,
    mics: Vec<String>,
    mic_choice: Option<String>,
    apps: serde_json::Value,
    motion: motion::Motion,
    settings_scroll: ScrollHandle,
    mic_scroll: ScrollHandle,
    log_scroll: ScrollHandle,
    tab: pages::Tab,
    hardware: pages::Hardware,
    profile_notice: Option<pages::Notice>,
}

impl Universal {
    fn draft_text(&self, cx: &App) -> String {
        self.draft
            .as_ref()
            .map(|draft| draft.read(cx).value().to_string())
            .unwrap_or_default()
    }
}

impl Render for Universal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = dictation::snapshot();
        faceplate::render(&snap, window, self, cx)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|arg| arg == "--selftest") {
        let path = args.get(pos + 1).expect("usage: vibemic-gpui --selftest <wav>");
        selftest(path);
        return;
    }
    if let Some(pos) = args.iter().position(|arg| arg == "--record-test") {
        let secs: f32 = args.get(pos + 1).and_then(|value| value.parse().ok()).unwrap_or(3.0);
        record_test(secs);
        return;
    }
    let application = gpui_kit::application();
    // Closing the window keeps VibeMic running for the hotkey and the transmitter;
    // clicking the Dock icon brings the window back.
    application.on_reopen(|cx| {
        if cx.windows().is_empty() {
            open_main_window(cx);
        }
    });
    application.run(|cx| {
        gpui_kit::init(cx);
        // gpui never reads the system setting itself; transitions and pulses honor it like
        // the web UI's `prefers-reduced-motion` block.
        cx.set_reduce_motion(system_reduce_motion());
        Theme::global_mut(cx).mode = ThemeMode::Dark;
        let saved = settings::get();
        i18n::set_english(saved.english());
        // The Tauri companion saved a web deviceId here; only a present input name counts.
        audio::set_preferred(Some(saved.microphone).filter(|mic| audio::input_names().contains(mic)));
        dictation::start();
        hotkey::install();
        hid::spawn();
        std::thread::spawn(|| {
            let _ = engine::ensure_server();
        });
        open_main_window(cx);
        // The Dock icon follows the microphone even while the window is closed or covered
        // (a covered window is not redrawn).
        cx.spawn(async move |cx| loop {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let _ = cx.update(|_| dock::sync());
        })
        .detach();
    });
}

fn open_main_window(cx: &mut App) {
    // The Tauri companion saved a web deviceId here; only a present input name counts.
    let microphone = Some(settings::get().microphone).filter(|mic| audio::input_names().contains(mic));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(140.0), px(140.0)),
            size: size(px(560.0), px(600.0)),
        })),
        // No system titlebar strip: the traffic lights sit centered in the faceplate
        // toolbar, and the toolbar drags the window.
        titlebar: Some(TitlebarOptions {
            title: Some("VibeMic".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.0), px((faceplate::TOOLBAR_HEIGHT - 16.0) / 2.0))),
        }),
        app_owns_titlebar_drag: true,
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |_, cx| {
        let entity = cx.new(|_| Universal {
            draft: None,
            last_transcript: String::new(),
            settings: false,
            mics: Vec::new(),
            mic_choice: microphone,
            apps: serde_json::json!({ "defaultKey": "enter", "apps": [] }),
            motion: motion::Motion::new(),
            settings_scroll: ScrollHandle::new(),
            mic_scroll: ScrollHandle::new(),
            log_scroll: ScrollHandle::new(),
            tab: pages::Tab::default(),
            hardware: pages::Hardware::default(),
            profile_notice: None,
        });
        let weak = entity.downgrade();
        cx.spawn(async move |cx| loop {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let updated = weak.update(cx, |this, cx| {
                pages::tick(this, cx);
                cx.notify();
            });
            if updated.is_err() {
                break;
            }
        })
        .detach();
        entity
    })
    .expect("failed to open window");
}

#[cfg(target_os = "macos")]
fn system_reduce_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(target_os = "macos"))]
fn system_reduce_motion() -> bool {
    false
}

fn selftest(path: &str) {
    let wav = std::fs::read(path).expect("read wav");
    match engine::transcribe(&wav) {
        Ok(text) => {
            println!("TRANSCRIPT: {text}");
            match insert::write_clipboard(&text) {
                Ok(()) => println!("CLIPBOARD: ok"),
                Err(error) => println!("CLIPBOARD ERR: {error}"),
            }
            let target = insert::frontmost_pid();
            match insert::insert(&text, target) {
                Ok(()) => println!("INSERT: ok"),
                Err(error) => println!("INSERT ERR: {error}"),
            }
        }
        Err(error) => println!("TRANSCRIBE ERR: {error}"),
    }
}

fn record_test(secs: f32) {
    match audio::Recorder::start() {
        Ok(recorder) => {
            std::thread::sleep(Duration::from_secs_f32(secs));
            match recorder.stop() {
                Ok(wav) => {
                    println!("WAV bytes: {}", wav.len());
                    let _ = std::fs::write("/tmp/vm_record.wav", &wav);
                    match engine::transcribe(&wav) {
                        Ok(text) => {
                            println!("TRANSCRIPT: {text}");
                            let _ = insert::write_clipboard(&text);
                        }
                        Err(error) => println!("TRANSCRIBE ERR: {error}"),
                    }
                }
                Err(error) => println!("RECORD ERR: {error}"),
            }
        }
        Err(error) => println!("MIC ERR: {error}"),
    }
}
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::i18n::{t, tf};
use crate::native::{self, Route, Shortcut};
use crate::{audio, engine, hid, insert, settings, sound};

pub enum Command {
    /// Keyboard F13 or the on-screen button: local recording only.
    Toggle,
    /// Transmitter button pressed (vendor HID report).
    PttDown,
    /// Transmitter button released; the byte is the firmware's end reason.
    PttUp(u8),
    /// The separate submit button was pressed (vendor HID report 5).
    Submit,
    CopyText(String),
    InsertText(String),
    SetInsertMode(bool),
    SetSound(bool),
    SetNative(bool),
    /// Arm the button and sound check: the next PTT press records a test phrase from
    /// the VibeMic input instead of dictating.
    LinkCheckStart,
    LinkCheckCancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkStage {
    /// Waiting for the PTT press.
    Ready,
    Recording,
    Done,
}

#[derive(Clone)]
pub struct LinkCheck {
    pub stage: LinkStage,
    /// Already in the interface language.
    pub message: String,
    /// Set once the check ends: whether press, release and audio all arrived.
    pub success: Option<bool>,
    pub release: Option<hid::Release>,
    pub wav: Option<Arc<Vec<u8>>>,
}

#[derive(Clone)]
pub struct SubmitEntry {
    pub app: String,
    pub key: String,
}

#[derive(Clone)]
pub struct LogEntry {
    pub at: String,
    pub event: LogEvent,
}

#[derive(Clone)]
pub enum LogEvent {
    Transcript(String),
    Backup { app: String, result: Result<String, String> },
    Submit(SubmitEntry),
}

#[derive(Clone)]
pub struct Snapshot {
    pub status: String,
    pub transcript: String,
    pub recording: bool,
    pub busy: bool,
    pub insert_mode: bool,
    pub sound: bool,
    pub native: bool,
    pub log: Vec<LogEntry>,
    pub link: Option<LinkCheck>,
}

struct Shared {
    status: String,
    transcript: String,
    recording: bool,
    insert_mode: bool,
    sound: bool,
    native: bool,
    log: Vec<LogEntry>,
    link: Option<LinkCheck>,
}

static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
static SENDER: OnceLock<Sender<Command>> = OnceLock::new();
static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
static PENDING_LOCAL: AtomicUsize = AtomicUsize::new(0);
static PENDING_BACKUP: AtomicUsize = AtomicUsize::new(0);

// Claude: if its button still looks idle after the ⌘D tap, press it once via
// Accessibility; if it is still idle after that, record locally instead.
const CLAUDE_RETRY_AFTER: Duration = Duration::from_millis(350);
const CLAUDE_ABANDON_AFTER: Duration = Duration::from_millis(600);
const END_HOST_TIMEOUT: u8 = 3;
const END_RADIO_TIMEOUT: u8 = 2;
// The check gives up when the press or the release does not arrive in time.
const LINK_PRESS_WAIT: Duration = Duration::from_secs(20);
const LINK_RELEASE_WAIT: Duration = Duration::from_secs(15);

fn shared() -> &'static Mutex<Shared> {
    SHARED.get_or_init(|| {
        let saved = settings::get();
        Mutex::new(Shared {
            status: initial_status(),
            transcript: String::new(),
            recording: false,
            insert_mode: saved.insert_mode,
            sound: saved.sound,
            native: saved.native(),
            log: Vec::new(),
            link: None,
        })
    })
}

/// No recording, local dictation or link check can interfere with the approval gesture.
/// A pending backup only updates VibeMic, so it leaves the gesture available.
pub fn idle() -> bool {
    let guard = shared().lock().unwrap();
    !guard.recording && !link_active(guard.link.as_ref()) && PENDING_LOCAL.load(Ordering::SeqCst) == 0
}

/// The button and sound check is waiting for, or recording, a press.
pub fn link_active(link: Option<&LinkCheck>) -> bool {
    link.is_some_and(|link| link.stage != LinkStage::Done)
}

fn set_link(link: Option<LinkCheck>) {
    shared().lock().unwrap().link = link;
}

fn link_message(stage: LinkStage, message: String, success: Option<bool>) -> LinkCheck {
    LinkCheck { stage, message, success, release: None, wav: None }
}

fn initial_status() -> String {
    if engine::model_installed() {
        t("Модель Parakeet установлена. Зажмите горячую клавишу или кнопку передатчика.")
    } else {
        t("Модель Parakeet не установлена.")
    }
}

/// The idle hint again, in the interface language (after a language switch).
pub fn reset_status() {
    let mut guard = shared().lock().unwrap();
    if !guard.recording {
        guard.status = initial_status();
    }
}

fn set_status(text: impl Into<String>) {
    shared().lock().unwrap().status = text.into();
}

fn set_recording(value: bool) {
    shared().lock().unwrap().recording = value;
}

fn cue(kind: &str) {
    if shared().lock().unwrap().sound {
        sound::play(kind);
    }
}

// Session-only journal, newest last; the faceplate renders it in reverse.
impl Shared {
    fn push_log(&mut self, entry: LogEntry) {
        self.log.push(entry);
        let overflow = self.log.len().saturating_sub(200);
        if overflow > 0 {
            self.log.drain(0..overflow);
        }
    }
}

#[cfg(target_os = "macos")]
fn log_time() -> String {
    use objc2_foundation::{NSDate, NSDateFormatter, NSLocale};
    let formatter = NSDateFormatter::new();
    formatter.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&objc2_foundation::NSString::from_str("en_US_POSIX"))));
    formatter.setDateFormat(Some(&objc2_foundation::NSString::from_str("HH:mm:ss")));
    formatter.stringFromDate(&NSDate::date()).to_string()
}

#[cfg(not(target_os = "macos"))]
fn log_time() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{:02}:{:02}:{:02}", secs / 3600 % 24, secs / 60 % 60, secs % 60)
}

pub fn snapshot() -> Snapshot {
    let guard = shared().lock().unwrap();
    Snapshot {
        status: guard.status.clone(),
        transcript: guard.transcript.clone(),
        recording: guard.recording,
        busy: PENDING_LOCAL.load(Ordering::SeqCst) > 0 || PENDING_BACKUP.load(Ordering::SeqCst) > 0,
        insert_mode: guard.insert_mode,
        sound: guard.sound,
        native: guard.native,
        log: guard.log.clone(),
        link: guard.link.clone(),
    }
}

static STARTED: OnceLock<Instant> = OnceLock::new();

/// Diagnostic trace on stderr with milliseconds since launch.
pub fn trace(message: impl AsRef<str>) {
    let started = STARTED.get_or_init(Instant::now);
    eprintln!("[{:>8} ms] {}", started.elapsed().as_millis(), message.as_ref());
}

pub fn send(command: Command) {
    if let Some(sender) = SENDER.get() {
        let _ = sender.send(command);
    }
}

pub fn start() {
    trace("VibeMic GPUI запущен");
    let (tx, rx) = mpsc::channel::<Command>();
    let _ = SENDER.set(tx);
    let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
    let _ = JOBS.set(jobs_tx);
    // One recognizer job at a time, in press order, so a new press never waits on the last one.
    std::thread::spawn(move || {
        while let Ok(job) = jobs_rx.recv() {
            let pending = job.delivery.pending();
            finish(job);
            pending.fetch_sub(1, Ordering::SeqCst);
        }
    });
    if shared().lock().unwrap().native {
        std::thread::spawn(native::warm);
    }
    std::thread::spawn(move || controller(rx));
}

enum Take {
    Local { recorder: audio::Recorder, target_pid: Option<i32>, hardware: bool },
    Native {
        route: Route,
        check: Option<(Instant, bool)>,
        backup: Result<audio::Recorder, String>,
    },
}

fn controller(rx: mpsc::Receiver<Command>) {
    let mut take: Option<Take> = None;
    let mut link: Option<Link> = None;
    let mut link_deadline: Option<Instant> = None;
    loop {
        let claude = match &take {
            Some(Take::Native { check: Some((at, _)), .. }) => Some(*at),
            _ => None,
        };
        let deadline = match (claude, link_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let command = match deadline {
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            },
        };
        let Some(command) = command else {
            if link_deadline.is_some_and(|at| Instant::now() >= at) {
                let message = match link {
                    Some(Link::Recording(_)) => "Отпускание PTT не получено. Отпустите кнопку и повторите проверку.",
                    _ => "Нажатие PTT не получено. Проверьте питание передатчика и кнопку.",
                };
                link = None;
                link_deadline = None;
                set_link(Some(link_message(LinkStage::Done, t(message), Some(false))));
            }
            check_claude(&mut take);
            continue;
        };
        // While the button and sound check is armed, the PTT belongs to it.
        if link.is_some() {
            match command {
                Command::PttDown | Command::PttUp(_) | Command::LinkCheckCancel => {
                    link_step(command, &mut link, &mut link_deadline);
                    continue;
                }
                _ => {}
            }
        }
        match &command {
            Command::Toggle => trace("F13: переключение записи"),
            Command::PttUp(reason) => trace(format!("PTT: отпущено, причина {reason}")),
            _ => {}
        }
        match command {
            Command::Toggle => match take {
                Some(Take::Local { .. }) => stop_local(&mut take),
                Some(Take::Native { .. }) => {}
                None => begin_local(&mut take, false),
            },
            Command::PttDown => {
                trace(format!("PTT: нажато (занято: {})", take.is_some()));
                if take.is_none() {
                    begin_hardware(&mut take);
                }
            }
            Command::PttUp(reason) => match take {
                Some(Take::Local { hardware: true, .. }) => stop_local(&mut take),
                Some(Take::Native { .. }) => stop_native(&mut take, reason),
                _ => {}
            },
            Command::Submit => {
                if take.is_none() && PENDING_LOCAL.load(Ordering::SeqCst) == 0 {
                    submit();
                } else {
                    trace("кнопка ввода: занято, пропуск");
                }
            }
            Command::CopyText(text) => {
                if !text.trim().is_empty() {
                    set_status(match insert::write_clipboard(&text) {
                        Ok(()) => t("Скопировано в буфер обмена."),
                        Err(error) => tf("Буфер обмена: {0}", &[&t(&error)]),
                    });
                }
            }
            Command::InsertText(text) => {
                if !text.trim().is_empty() {
                    let target = insert::frontmost_pid().filter(|pid| Some(*pid) != current_pid());
                    set_status(match insert::insert(&text, target) {
                        Ok(()) => t("Вставлено в активное поле."),
                        Err(error) => tf("Вставка: {0}", &[&t(&error)]),
                    });
                }
            }
            Command::SetInsertMode(value) => {
                shared().lock().unwrap().insert_mode = value;
                save(|settings| settings.insert_mode = value);
            }
            Command::SetSound(value) => {
                shared().lock().unwrap().sound = value;
                save(|settings| settings.sound = value);
            }
            Command::SetNative(value) => {
                shared().lock().unwrap().native = value;
                save(|settings| settings.set_native(value));
                if value {
                    std::thread::spawn(native::warm);
                }
            }
            Command::LinkCheckStart => {
                if take.is_none() && link.is_none() {
                    link = Some(Link::Ready);
                    link_deadline = Some(Instant::now() + LINK_PRESS_WAIT);
                    set_link(Some(link_message(
                        LinkStage::Ready,
                        t("Зажмите PTT на передатчике и произнесите короткую фразу."),
                        None,
                    )));
                }
            }
            Command::LinkCheckCancel => set_link(None),
        }
    }
}

fn save(change: impl FnOnce(&mut settings::Settings)) {
    if let Err(error) = settings::update(change) {
        trace(format!("настройки не сохранены: {error}"));
    }
}

enum Link {
    Ready,
    Recording(audio::Recorder),
}

fn link_end_message(end: u8) -> Option<&'static str> {
    match end {
        2 => Some("Связь с передатчиком прервалась."),
        3 => Some("Донгл не дождался открытия аудиовхода."),
        4 => Some("Поток USB-аудио остановился."),
        5 => Some("Проверку прервало новое нажатие PTT."),
        _ => None,
    }
}

fn link_step(command: Command, link: &mut Option<Link>, deadline: &mut Option<Instant>) {
    match (command, link.take()) {
        (Command::LinkCheckCancel, Some(Link::Recording(recorder))) => {
            let _ = recorder.stop();
            *deadline = None;
            set_link(None);
        }
        (Command::LinkCheckCancel, _) => {
            *deadline = None;
            set_link(None);
        }
        (Command::PttDown, Some(Link::Ready)) => match audio::Recorder::start_vibemic(hid::wired()) {
            Ok(recorder) => {
                trace(format!("проверка связи: запись с «{}»", recorder.device()));
                *link = Some(Link::Recording(recorder));
                *deadline = Some(Instant::now() + LINK_RELEASE_WAIT);
                set_link(Some(link_message(
                    LinkStage::Recording,
                    t("PTT нажат. Говорите, затем отпустите кнопку."),
                    None,
                )));
            }
            Err(error) => {
                *deadline = None;
                set_link(Some(link_message(LinkStage::Done, t(&error), Some(false))));
            }
        },
        (Command::PttUp(_), Some(Link::Recording(recorder))) => {
            *deadline = None;
            let release = hid::last_release();
            let interruption = release.and_then(|release| link_end_message(release.end)).map(t);
            let recorded = recorder.stop();
            let silent = recorded.as_ref().map(|wav| is_silent(wav)).unwrap_or(false);
            let (message, success) = match (&recorded, &interruption) {
                (Ok(_), Some(reason)) => (tf("{0} Прослушайте сохранённую часть записи.", &[reason]), false),
                (Ok(_), None) if silent => (t("В записи тишина. Проверьте питание и проводку PDM."), false),
                (Ok(_), None) => (t("Нажатие и отпускание PTT получены. Прослушайте запись."), true),
                (Err(error), _) => (tf("PTT нажат и отпущен. {0}", &[&t(error)]), false),
            };
            set_link(Some(LinkCheck {
                stage: LinkStage::Done,
                message,
                success: Some(success),
                release,
                wav: recorded.ok().map(Arc::new),
            }));
        }
        // Another press while recording, or a release before any press: keep waiting.
        (_, state) => *link = state,
    }
}

/// No sample above -60 dBFS: the transmitter sent silence.
fn is_silent(wav: &[u8]) -> bool {
    wav.get(44..)
        .map(|pcm| {
            pcm.chunks_exact(2)
                .all(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs() < 33)
        })
        .unwrap_or(true)
}

fn submit() {
    trace("кнопка ввода: отправка");
    match insert::submit() {
        Ok(reply) => {
            let raw = reply.get("key").and_then(serde_json::Value::as_str).unwrap_or("enter");
            let key = if raw == "cmdEnter" { "⌘Enter" } else { "Enter" };
            let app = reply.get("app").and_then(|app| app.get("name")).and_then(serde_json::Value::as_str).unwrap_or("");
            trace(format!("ввод: {key} · {app}"));
            shared().lock().unwrap().push_log(LogEntry {
                at: log_time(),
                event: LogEvent::Submit(SubmitEntry { app: app.to_string(), key: raw.to_string() }),
            });
            set_status(if app.is_empty() {
                tf("Отправлено: {0}.", &[&key])
            } else {
                tf("Отправлено: {0} · {1}.", &[&key, &app])
            });
            cue("done");
        }
        Err(error) => {
            trace(format!("ввод не удался: {error}"));
            set_status(tf("Ввод: {0}", &[&t(&error)]));
            cue("error");
        }
    }
}

fn begin_hardware(take: &mut Option<Take>) {
    if shared().lock().unwrap().native {
        let asked = Instant::now();
        let route = native::begin();
        trace(match &route {
            Some(route) => format!("маршрут: {} {:?} ({} ms)", route.app, route.shortcut, asked.elapsed().as_millis()),
            None => format!("маршрут: своя запись ({} ms)", asked.elapsed().as_millis()),
        });
        if let Some(route) = route {
            if let Some(native_take) = start_native(route) {
                *take = Some(native_take);
                return;
            }
        }
    }
    begin_local(take, true);
}

fn start_native(route: Route) -> Option<Take> {
    let app = if route.app.is_empty() { t("приложении") } else { route.app.clone() };
    let check = match route.shortcut {
        Shortcut::Codex => {
            let sent = hid::send_feature(1);
            trace(format!("хоткей Codex: {sent:?}"));
            sent.ok()?;
            None
        }
        Shortcut::Claude { command } => {
            let sent = hid::send_feature(command);
            trace(format!("хоткей Claude ({command}): {sent:?}"));
            if sent.is_err() {
                native::finish(route.session, true);
                return None;
            }
            Some((Instant::now() + CLAUDE_RETRY_AFTER, false))
        }
        Shortcut::None => None,
    };
    set_recording(true);
    set_status(tf("Отпустите кнопку, чтобы завершить диктовку в {0}.", &[&app]));
    // Let the native app start first. Opening our input can also start the dongle's
    // USB playout, so keep this recording scoped to the current press.
    let backup = if engine::model_installed() {
        start_recording("резервная запись")
    } else {
        Err("Модель Parakeet не установлена.".into())
    };
    cue("start");
    Some(Take::Native { route, check, backup })
}

fn check_claude(take: &mut Option<Take>) {
    let Some(Take::Native { route, check, .. }) = take else { return };
    let Some((_, abandon)) = *check else { return };
    let idle = native::claude_idle(route.session, abandon);
    trace(format!("Claude: кнопка диктовки {} (abandon={abandon})", if idle { "простаивает" } else { "активна" }));
    if !idle {
        *check = None;
    } else if !abandon {
        *check = Some((Instant::now() + CLAUDE_ABANDON_AFTER, true));
    } else {
        // Claude never started. Deliver the recording we already have as local dictation.
        let _ = hid::send_feature(0);
        let Some(Take::Native { backup, .. }) = take.take() else { return };
        if let Ok(recorder) = backup {
            *take = Some(Take::Local { recorder, target_pid: insert::frontmost_pid(), hardware: true });
        } else {
            set_recording(false);
            begin_local(take, true);
        }
        if take.is_some() {
            set_status(t("Claude не включил диктовку — записываю сам."));
        }
    }
}

fn stop_native(take: &mut Option<Take>, reason: u8) {
    let Some(Take::Native { route, backup, .. }) = take.take() else { return };
    if route.shortcut != Shortcut::Codex {
        native::finish(route.session, false);
    }
    let app = if route.app.is_empty() { t("Приложение") } else { route.app };
    let recording = backup.and_then(audio::Recorder::stop).and_then(|wav| {
        if is_silent(&wav) {
            Err("Речь не распознана.".into())
        } else {
            Ok(wav)
        }
    });
    cue("stop");
    match recording {
        Ok(wav) => queue(wav, Delivery::Backup { app, reason }),
        Err(error) => {
            trace(format!("резервная запись не удалась: {error}"));
            let mut guard = shared().lock().unwrap();
            guard.recording = false;
            guard.finish_backup(app, reason, Err(error));
        }
    }
}

fn start_recording(kind: &str) -> Result<audio::Recorder, String> {
    let opened = Instant::now();
    let started = audio::Recorder::start();
    trace(match &started {
        Ok(recorder) => format!("{kind}: {} ({} ms)", recorder.device(), opened.elapsed().as_millis()),
        Err(error) => format!("{kind}: {error}"),
    });
    started
}

fn begin_local(take: &mut Option<Take>, hardware: bool) {
    let target_pid = insert::frontmost_pid();
    match start_recording("своя запись") {
        Ok(recorder) => {
            *take = Some(Take::Local { recorder, target_pid, hardware });
            set_recording(true);
            set_status(t("Идёт запись… отпустите, чтобы распознать."));
            cue("start");
        }
        Err(error) => {
            set_status(tf("Не удалось начать запись: {0}", &[&t(&error)]));
            cue("error");
        }
    }
}

fn stop_local(take: &mut Option<Take>) {
    let Some(Take::Local { recorder, target_pid, .. }) = take.take() else { return };
    cue("stop");
    let stopped = recorder.stop();
    trace(match &stopped {
        Ok(wav) => format!("запись остановлена: {:.2} с", wav.len().saturating_sub(44) as f32 / 32000.0),
        Err(error) => format!("запись не удалась: {error}"),
    });
    match stopped {
        Ok(wav) => {
            let insert_mode = shared().lock().unwrap().insert_mode;
            queue(wav, Delivery::Local { target_pid, insert_mode });
        }
        Err(error) => {
            set_recording(false);
            set_status(tf("Запись не удалась: {0}", &[&t(&error)]));
        }
    }
}

fn current_pid() -> Option<i32> {
    Some(std::process::id() as i32)
}

struct Job {
    wav: Vec<u8>,
    delivery: Delivery,
}

enum Delivery {
    Local { target_pid: Option<i32>, insert_mode: bool },
    Backup { app: String, reason: u8 },
}

impl Delivery {
    fn pending(&self) -> &'static AtomicUsize {
        match self {
            Self::Local { .. } => &PENDING_LOCAL,
            Self::Backup { .. } => &PENDING_BACKUP,
        }
    }
}

fn queue(wav: Vec<u8>, delivery: Delivery) {
    let pending = delivery.pending();
    pending.fetch_add(1, Ordering::SeqCst);
    {
        let mut guard = shared().lock().unwrap();
        guard.recording = false;
        guard.status = t("Распознавание Parakeet…");
    }
    if !JOBS.get().is_some_and(|jobs| jobs.send(Job { wav, delivery }).is_ok()) {
        pending.fetch_sub(1, Ordering::SeqCst);
        set_status(t("Распознавание Parakeet недоступно."));
    }
}

fn finish(job: Job) {
    let result = engine::transcribe(&job.wav);
    trace(match &result {
        Ok(text) => format!("распознано: {} символов", text.chars().count()),
        Err(error) => format!("ошибка распознавания: {error}"),
    });
    match job.delivery {
        Delivery::Local { target_pid, insert_mode } => finish_local(result, target_pid, insert_mode),
        Delivery::Backup { app, reason } => shared().lock().unwrap().finish_backup(app, reason, result),
    }
}

fn finish_local(result: Result<String, String>, target_pid: Option<i32>, insert_mode: bool) {
    let (transcript, status, ok) = match result {
        Ok(text) if text.is_empty() => (None, t("Речь не распознана."), false),
        Ok(text) => {
            let copied = insert::write_clipboard(&text).map_err(|error| t(&error));
            let inserted = insert_mode.then(|| insert::insert(&text, target_pid).map_err(|error| t(&error)));
            let message = match (copied, inserted) {
                (Ok(()), None) => t("Скопировано в буфер обмена."),
                (Ok(()), Some(Ok(()))) => t("Скопировано в буфер обмена. Вставлено в активное поле."),
                (Ok(()), Some(Err(error))) => tf("Скопировано в буфер обмена. Вставка: {0}.", &[&error]),
                (Err(error), None) => tf("Буфер обмена: {0}.", &[&error]),
                (Err(error), Some(Ok(()))) => tf("Буфер обмена: {0}. Вставлено в активное поле.", &[&error]),
                (Err(copy), Some(Err(paste))) => tf("Буфер обмена: {0}. Вставка: {1}.", &[&copy, &paste]),
            };
            (Some(text), message, true)
        }
        Err(error) => (None, tf("Ошибка распознавания: {0}", &[&t(&error)]), false),
    };
    {
        let mut guard = shared().lock().unwrap();
        if let Some(text) = transcript {
            guard.transcript.clone_from(&text);
            guard.push_log(LogEntry { at: log_time(), event: LogEvent::Transcript(text) });
        }
        // Keep the live recording hint while a newer take is still being recorded.
        if !guard.recording {
            guard.status = status;
        }
    }
    cue(if ok { "done" } else { "error" });
}

impl Shared {
    fn finish_backup(&mut self, app: String, reason: u8, result: Result<String, String>) {
        let result = match result {
            Ok(text) if text.trim().is_empty() => Err(t("Речь не распознана.")),
            other => other.map_err(|error| t(&error)),
        };
        if let Ok(text) = &result {
            self.transcript.clone_from(text);
        }
        if !self.recording {
            let status = match &result {
                Ok(_) => t("Копия Parakeet готова."),
                Err(error) => tf("Копия Parakeet недоступна. {0}", &[error]),
            };
            self.status = match reason {
                END_HOST_TIMEOUT => format!("{status} {}", t("Донгл не дождался открытия аудиовхода.")),
                END_RADIO_TIMEOUT => format!("{status} {}", t("Связь с передатчиком прервалась — фраза могла обрезаться.")),
                _ => status,
            };
        }
        self.push_log(LogEntry { at: log_time(), event: LogEvent::Backup { app, result } });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Shared {
        Shared {
            status: String::new(),
            transcript: "Previous phrase".into(),
            recording: false,
            insert_mode: true,
            sound: false,
            native: true,
            log: Vec::new(),
            link: None,
        }
    }

    #[test]
    fn native_backup_keeps_text_and_the_next_recording_status() {
        let mut state = state();
        state.recording = true;
        state.status = "Next recording".into();

        state.finish_backup("Codex".into(), 1, Ok("Recovered phrase".into()));

        assert_eq!(state.status, "Next recording");
        assert_eq!(state.transcript, "Recovered phrase");
        assert!(matches!(&state.log[0].event, LogEvent::Backup { app, result: Ok(text) }
            if app == "Codex" && text == "Recovered phrase"));
    }

    #[test]
    fn empty_or_failed_native_backup_leaves_previous_draft_available() {
        for result in [Ok(" \n".into()), Err("Запись пуста.".into())] {
            let mut state = state();
            state.finish_backup("Claude".into(), 1, result);

            assert_eq!(state.transcript, "Previous phrase");
            assert!(matches!(&state.log[0].event, LogEvent::Backup { result: Err(error), .. }
                if state.status.contains(error)));
        }
    }
}

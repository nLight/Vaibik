use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};

const MODEL_FILE: &str = "parakeet-tdt-0.6b-v3.q8_0.gguf";
const MODEL_SIZE: u64 = 713_975_456;
const MODEL_SHA256: &str = "e3880d0aaaaf2c308ea2c35016b2b895c423eb3fda924c1b463d1c19b7f4d32e";
const MODEL_REVISION: &str = "541d1f99c6b0c3cd0b11a95167540bb8edefd82b";
const SERVER_PORT: u16 = 8790;

static MODEL_VERIFIED: OnceLock<()> = OnceLock::new();

pub fn app_support() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Application Support/dev.vibemic.desktop")
}

pub fn model_directory() -> PathBuf {
    app_support().join("models")
}

pub fn model_file() -> PathBuf {
    model_directory().join(MODEL_FILE)
}

/// Resources shipped with the app (`engine/`, `firmware/`): inside the bundle
/// (VibeMic.app/Contents/Resources/vibemic), or the staged build tree for a dev run.
pub fn resources() -> PathBuf {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|executable| Some(executable.parent()?.parent()?.join("Resources/vibemic")));
    match bundled {
        Some(bundled) if bundled.is_dir() => bundled,
        _ => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../build/desktop-resources"),
    }
}

pub fn runtime() -> Result<PathBuf, String> {
    let tool = if cfg!(windows) { "nemo-speech.exe" } else { "nemo-speech" };
    let path = resources().join("engine/nemo/bin").join(tool);
    if path.is_file() {
        Ok(path)
    } else {
        Err("Движок Parakeet отсутствует в этой сборке.".into())
    }
}

pub fn helper() -> Option<PathBuf> {
    let tool = if cfg!(windows) { "vibemic-desktop-draft.exe" } else { "vibemic-desktop-draft" };
    Some(resources().join("engine").join(tool)).filter(|path| path.is_file())
}

pub fn model_installed() -> bool {
    let file = model_file();
    match fs::metadata(&file) {
        Ok(stat) => stat.is_file() && stat.len() == MODEL_SIZE && !DAMAGED.load(Ordering::Relaxed),
        Err(_) => false,
    }
}

// ---- Model download ----

/// A full check found the model file corrupt; it stays "damaged" until replaced.
static DAMAGED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelState {
    pub installed: bool,
    pub damaged: bool,
    /// Bytes received and expected while a download runs.
    pub progress: Option<(u64, u64)>,
    pub error: Option<String>,
}

#[derive(Default)]
struct Download {
    cancel: Option<Arc<AtomicBool>>,
    received: u64,
    error: Option<String>,
}

fn download() -> &'static Mutex<Download> {
    static DOWNLOAD: OnceLock<Mutex<Download>> = OnceLock::new();
    DOWNLOAD.get_or_init(|| Mutex::new(Download::default()))
}

pub fn model_state() -> ModelState {
    let guard = download().lock().unwrap();
    let file = model_file();
    let present = file.exists();
    let installed = model_installed();
    ModelState {
        installed,
        damaged: present && !installed,
        progress: guard.cancel.as_ref().map(|_| (guard.received, MODEL_SIZE)),
        error: guard.error.clone(),
    }
}

/// Downloads the pinned Parakeet model from Hugging Face in the background, checking
/// size and SHA-256 before it replaces the installed file.
pub fn install_model() {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = download().lock().unwrap();
        if guard.cancel.is_some() {
            return;
        }
        *guard = Download { cancel: Some(cancel.clone()), received: 0, error: None };
    }
    std::thread::spawn(move || {
        let outcome = fetch_model(&cancel);
        let mut guard = download().lock().unwrap();
        guard.cancel = None;
        guard.error = match outcome {
            Ok(()) => None,
            Err(_) if cancel.load(Ordering::Relaxed) => None,
            Err(error) => Some(error),
        };
        drop(guard);
        if model_installed() {
            crate::dictation::reset_status();
            let _ = ensure_server();
        }
    });
}

pub fn cancel_model() {
    if let Some(cancel) = &download().lock().unwrap().cancel {
        cancel.store(true, Ordering::Relaxed);
    }
}

fn fetch_model(cancel: &AtomicBool) -> Result<(), String> {
    let directory = model_directory();
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let destination = model_file();
    let temporary = directory.join(format!("{MODEL_FILE}.{}.download", uuid::Uuid::new_v4()));
    let outcome = (|| -> Result<(), String> {
        let url = format!("https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3/resolve/{MODEL_REVISION}/{MODEL_FILE}");
        let mut child = Command::new("curl")
            .args(["-sS", "-L", "--max-time", "1800", "-w", "%{http_code}", "-o"])
            .arg(&temporary)
            .arg(&url)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| error.to_string())?;
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Загрузка отменена.".into());
            }
            let received = fs::metadata(&temporary).map(|stat| stat.len()).unwrap_or(0);
            download().lock().unwrap().received = received;
            if received > MODEL_SIZE {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Файл модели превышает ожидаемый размер.".into());
            }
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        let mut code = String::new();
        if let Some(mut stdout) = child.stdout.take() {
            let _ = stdout.read_to_string(&mut code);
        }
        let code = code.trim();
        if !code.is_empty() && code != "200" {
            return Err(format!("Сервер моделей ответил {code}."));
        }
        if !status.success() {
            return Err("Не удалось скачать модель. Проверьте подключение к интернету.".into());
        }
        if fs::metadata(&temporary).map(|stat| stat.len()).unwrap_or(0) != MODEL_SIZE
            || file_digest(&temporary)? != MODEL_SHA256
        {
            return Err("Контрольная сумма модели не совпала. Попробуйте скачать ещё раз.".into());
        }
        fs::rename(&temporary, &destination).map_err(|error| error.to_string())?;
        DAMAGED.store(false, Ordering::Relaxed);
        let _ = fs::remove_file(app_support().join("model.verify"));
        Ok(())
    })();
    let _ = fs::remove_file(&temporary);
    outcome
}

fn file_digest(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(hex::encode(digest.finalize()))
}

pub fn verify_model() -> Result<PathBuf, String> {
    let file = model_file();
    if !file.is_file() {
        return Err("Сначала установите модель распознавания Parakeet.".into());
    }
    let digest = file_digest(&file)?;
    if digest != MODEL_SHA256 {
        DAMAGED.store(true, Ordering::Relaxed);
        return Err("Файл модели повреждён. Перескачайте модель на странице «Распознавание».".into());
    }
    Ok(file)
}

pub fn transcribe(wave: &[u8]) -> Result<String, String> {
    if wave.len() < 3244 || wave.len() > 4_000_000 || &wave[0..4] != b"RIFF" || &wave[8..12] != b"WAVE" {
        return Err("Запись слишком короткая или имеет неподдерживаемый формат.".into());
    }
    verify_model_cached()?;
    if ensure_server().is_ok() {
        if let Ok(text) = transcribe_http(wave) {
            return Ok(text);
        }
    }
    transcribe_cold(wave)
}

fn verify_model_cached() -> Result<PathBuf, String> {
    if MODEL_VERIFIED.get().is_some() {
        return Ok(model_file());
    }
    let file = model_file();
    let stat = fs::metadata(&file).map_err(|error| error.to_string())?;
    let mtime = stat
        .modified()
        .map_err(|error| error.to_string())?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs();
    let stamp = format!("{}:{}", stat.len(), mtime);
    let stamp_path = app_support().join("model.verify");
    if fs::read_to_string(&stamp_path).map(|saved| saved.trim() == stamp).unwrap_or(false) {
        let _ = MODEL_VERIFIED.set(());
        return Ok(file);
    }
    let path = verify_model()?;
    let _ = fs::write(&stamp_path, &stamp);
    let _ = MODEL_VERIFIED.set(());
    Ok(path)
}

fn server_base() -> String {
    format!("http://127.0.0.1:{SERVER_PORT}")
}

fn server_ready() -> bool {
    let Ok(out) = Command::new("curl")
        .args(["-s", "-m", "1", &format!("{}/ready", server_base())])
        .output()
    else {
        return false;
    };
    out.status.success() && String::from_utf8_lossy(&out.stdout).contains("\"ready\":true")
}

// One long-lived recognizer keeps the model and Metal pipelines resident, so a
// recording pays only inference instead of a full cold load per clip.
pub fn ensure_server() -> Result<(), String> {
    if server_ready() {
        return Ok(());
    }
    let runtime = runtime()?;
    let model = verify_model_cached()?;
    let mut command = Command::new(&runtime);
    command
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &SERVER_PORT.to_string(),
            "--asr-model",
            &model.to_string_lossy(),
            "--no-ui",
            "--no-warmup",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn().map_err(|error| error.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if server_ready() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err("Не удалось поднять тёплый движок распознавания.".into())
}

fn transcribe_http(wave: &[u8]) -> Result<String, String> {
    let directory = std::env::temp_dir().join(format!("vibemic-gpui-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let input = directory.join("clip.wav");
    let result = (|| -> Result<String, String> {
        write_private(&input, wave)?;
        let out = Command::new("curl")
            .args([
                "-s",
                "-m",
                "120",
                "-F",
                &format!("file=@{}", input.to_string_lossy()),
                &format!("{}/v1/audio/transcriptions", server_base()),
            ])
            .output()
            .map_err(|error| error.to_string())?;
        if !out.status.success() {
            return Err("HTTP-запрос к движку не удался.".into());
        }
        let value: Value = serde_json::from_slice(&out.stdout).map_err(|error| error.to_string())?;
        if let Some(error) = value.get("error") {
            return Err(error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Ошибка движка распознавания.")
                .to_string());
        }
        Ok(value.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string())
    })();
    let _ = fs::remove_dir_all(&directory);
    result
}

fn transcribe_cold(wave: &[u8]) -> Result<String, String> {
    let model = verify_model_cached()?;
    let runtime = runtime()?;
    let directory = std::env::temp_dir().join(format!("vibemic-gpui-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let result = (|| -> Result<String, String> {
        let input = directory.join("clip.wav");
        let output = directory.join("draft.txt");
        write_private(&input, wave)?;
        let mut child = Command::new(&runtime)
            .args([
                "transcribe",
                &input.to_string_lossy(),
                "--model",
                &model.to_string_lossy(),
                "--format",
                "text",
                "--output",
                &output.to_string_lossy(),
                "--no-warmup",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| error.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(180);
        let status = loop {
            match child.try_wait().map_err(|error| error.to_string())? {
                Some(status) => break status,
                None => {
                    if Instant::now() > deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err("Распознавание заняло слишком много времени.".into());
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        if !status.success() {
            return Err(format!("Движок распознавания завершился с кодом {}.", status.code().unwrap_or(-1)));
        }
        let text = fs::read_to_string(&output).map_err(|error| error.to_string())?;
        Ok(text.trim().to_string())
    })();
    let _ = fs::remove_dir_all(&directory);
    result
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(bytes).map_err(|error| error.to_string())
}
//! PDM Probe: a transmitter flashed with the probe firmware records three seconds over
//! USB serial ("R" starts it, the reply is "VMIC" + 16 kHz mono PCM16, or "VERR"). The
//! clip becomes a WAV plus level statistics for checking the microphone wiring.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const VENDOR: u16 = 0x1209;
const PRODUCT: u16 = 0x0002;
const RATE: u32 = 16000;
const CLIP_BYTES: usize = 4 + 3 * RATE as usize * 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Levels {
    /// dBFS; `None` for digital silence.
    pub peak: Option<f64>,
    pub rms: Option<f64>,
    pub dc: f64,
    pub clipped: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Opening,
    Recording,
    Receiving,
    Cancelling,
    Done { levels: Levels, wav: Arc<Vec<u8>> },
    Failed(String),
}

#[derive(Default)]
struct Probe {
    stage: Option<Stage>,
    cancel: Option<Arc<AtomicBool>>,
}

fn probe() -> &'static Mutex<Probe> {
    static PROBE: OnceLock<Mutex<Probe>> = OnceLock::new();
    PROBE.get_or_init(|| Mutex::new(Probe::default()))
}

pub fn stage() -> Option<Stage> {
    probe().lock().unwrap().stage.clone()
}

pub fn running() -> bool {
    probe().lock().unwrap().cancel.is_some()
}

fn set_stage(stage: Stage) {
    probe().lock().unwrap().stage = Some(stage);
}

pub fn start() {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = probe().lock().unwrap();
        if guard.cancel.is_some() {
            return;
        }
        guard.cancel = Some(cancel.clone());
        guard.stage = Some(Stage::Opening);
    }
    std::thread::spawn(move || {
        let outcome = capture(&cancel).map(|clip| {
            let pcm = &clip[4..];
            Stage::Done { levels: levels(pcm), wav: Arc::new(wav(pcm)) }
        });
        let mut guard = probe().lock().unwrap();
        guard.cancel = None;
        guard.stage = Some(match outcome {
            Ok(done) => done,
            Err(_) if cancel.load(Ordering::Relaxed) => Stage::Failed("Проверка отменена.".into()),
            Err(error) => Stage::Failed(error),
        });
    });
}

pub fn cancel() {
    let mut guard = probe().lock().unwrap();
    if let Some(cancel) = &guard.cancel {
        cancel.store(true, Ordering::Relaxed);
        guard.stage = Some(Stage::Cancelling);
    }
}

fn capture(cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    let ports = serialport::available_ports().map_err(|error| error.to_string())?;
    let port_name = ports
        .iter()
        .find_map(|port| match &port.port_type {
            serialport::SerialPortType::UsbPort(info) if info.vid == VENDOR && info.pid == PRODUCT => {
                Some(port.port_name.clone())
            }
            _ => None,
        })
        .ok_or_else(|| "Подключите один передатчик с прошивкой PDM Probe и повторите проверку.".to_string())?;
    let mut port = serialport::new(&port_name, 115200)
        .timeout(Duration::from_millis(200))
        .open()
        .map_err(|error| error.to_string())?;
    port.write_data_terminal_ready(true).map_err(|error| error.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Проверка отменена.".into());
    }
    port.write_all(b"R").map_err(|error| error.to_string())?;
    set_stage(Stage::Recording);

    let mut clip = vec![0u8; CLIP_BYTES];
    let mut received = 0usize;
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut chunk = [0u8; 8192];
    // Once cancelled the board still sends the whole clip; drain it so the port is clean.
    while received < CLIP_BYTES {
        let take = (CLIP_BYTES - received).min(chunk.len());
        match port.read(&mut chunk[..take]) {
            Ok(0) => return Err("Запись прервалась. Проверьте подключение USB.".into()),
            Ok(count) => {
                clip[received..received + count].copy_from_slice(&chunk[..count]);
                let before = received;
                received += count;
                if before < 4 && received >= 4 {
                    match &clip[0..4] {
                        b"VERR" => {
                            return Err("Плата сообщила об ошибке PDM. Проверьте питание и проводку микрофона.".into())
                        }
                        b"VMIC" => set_stage(Stage::Receiving),
                        _ => {
                            return Err(
                                "Ответ PDM Probe не распознан. Перезапустите плату и повторите проверку.".into()
                            )
                        }
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                if Instant::now() > deadline {
                    return Err(
                        "Плата не передала полную запись за 15 секунд. Перезапустите её и повторите проверку.".into(),
                    );
                }
            }
            Err(_) => return Err("Запись прервалась. Проверьте подключение USB.".into()),
        }
    }
    if port.bytes_to_read().unwrap_or(0) > 0 {
        return Err("Плата передала лишние данные. Перезапустите её и повторите проверку.".into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Проверка отменена.".into());
    }
    Ok(clip)
}

/// A 16 kHz mono PCM16 WAV around `pcm`.
pub fn wav(pcm: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

pub fn levels(pcm: &[u8]) -> Levels {
    let samples: Vec<i32> = pcm.chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as i32).collect();
    let count = samples.len().max(1) as f64;
    let peak = samples.iter().map(|sample| sample.abs()).max().unwrap_or(0);
    let total: f64 = samples.iter().map(|&sample| sample as f64).sum();
    let squares: f64 = samples.iter().map(|&sample| (sample as f64).powi(2)).sum();
    let clipped = samples.iter().filter(|sample| sample.abs() >= 32767).count();
    let dc = total / count;
    let rms = (squares / count - dc * dc).max(0.0).sqrt();
    let dbfs = |value: f64| (value > 0.0).then(|| 20.0 * (value / 32768.0).log10());
    Levels { peak: dbfs(peak as f64), rms: dbfs(rms), dc, clipped }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_matches_the_clip() {
        let pcm = vec![0u8; 96000];
        let wav = wav(&pcm);
        assert_eq!(wav.len(), 96044);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16000);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 96000);
    }

    #[test]
    fn levels_report_peak_rms_dc_and_clipping() {
        let pcm: Vec<u8> = [16384i16, -16384, 32767, -32768].iter().flat_map(|s| s.to_le_bytes()).collect();
        let levels = levels(&pcm);
        assert!((levels.peak.unwrap() - 0.0).abs() < 0.01);
        assert_eq!(levels.clipped, 2);
        assert!(levels.dc.abs() < 1.0);
        assert_eq!(levels.peak, Some(0.0));
        assert_eq!(super::levels(&[0, 0, 0, 0]).peak, None);
    }
}

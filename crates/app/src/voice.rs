//! Native recording outlives the foreground window. Only the shortcut can target another app.
use crate::system;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::*,
    WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo},
};

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Busy,
    /// Busy with a recording from the phone.
    Phone,
    Listening(mpsc::Sender<Result<(), String>>),
}

#[derive(Default)]
pub struct Voice(Mutex<Phase>);

type Target = (usize, usize);
fn foreground() -> Target {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // Thread zero asks for the foreground thread's active window and focused control.
    if unsafe { GetGUIThreadInfo(0, &mut info) }.is_err() {
        return (0, 0);
    }
    (info.hwndActive.0 as usize, info.hwndFocus.0 as usize)
}

pub fn register(app: &AppHandle) {
    if let Err(e) = app
        .global_shortcut()
        .on_shortcut("Ctrl+Alt+D", |app, _, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            let target = foreground();
            if let Some(win) = app
                .get_webview_window("main")
                .filter(|w| w.is_focused().unwrap_or(false))
            {
                if matches!(*app.state::<Voice>().0.lock().unwrap(), Phase::Idle) {
                    let _ = win.eval("window.startDictation?.()");
                    return;
                }
            }
            toggle(app.clone(), Some(target));
        })
    {
        system::notify("Ctrl+Alt+D unavailable", &e.to_string(), true, || {});
    }
}

#[tauri::command]
pub fn dictate(app: AppHandle) {
    toggle(app, None);
}

fn status(app: &AppHandle, phase: &str, text: &str, external: bool) {
    if let Some(win) = app.get_webview_window("main") {
        let data = serde_json::json!([phase, text, external]);
        let _ = win.eval(format!("window.voiceUpdate?.(...{data})"));
    }
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(format!("Tesseract · {phase}")));
    }
    if external && phase != "Ready" {
        system::notify(phase, text, true, || {});
    }
}

const IN_USE: &str = "Voice typing is in use. Try again in a moment.";

/// What the phone recorded, as 16 kHz mono samples of 16 bits. Takes as long as Whisper does.
pub fn hear(app: &AppHandle, pcm: &[u8]) -> Result<String, String> {
    let engine = engine(app)?;
    if !engine.is_dir() {
        return Err("Click the microphone in Tesseract on your computer once to set up voice typing.".into());
    }
    let state = app.state::<Voice>();
    {
        let mut phase = state.0.lock().unwrap();
        if !matches!(*phase, Phase::Idle) {
            return Err(IN_USE.into());
        }
        *phase = Phase::Phone;
    }
    let text = transcribe(&engine, pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect());
    *state.0.lock().unwrap() = Phase::Idle;
    text
}

fn toggle(app: AppHandle, target: Option<Target>) {
    let state = app.state::<Voice>();
    let mut phase = state.0.lock().unwrap();
    match &*phase {
        Phase::Listening(stop) => {
            let _ = stop.send(Ok(()));
            return;
        }
        Phase::Busy => return,
        Phase::Phone => {
            drop(phase);
            return status(&app, "Dictation stopped", IN_USE, target.is_some());
        }
        Phase::Idle => *phase = Phase::Busy,
    }
    drop(phase);
    std::thread::spawn(move || {
        let external = target.is_some();
        let mut unsent = None;
        let result = install(&app, external).and_then(|engine| {
            let Some(engine) = engine else {
                return Ok(None);
            };
            let text = run(&app, external, engine)?;
            if let Some(hwnd) = target {
                if let Err(error) = type_text(hwnd, &text) {
                    unsent = Some(format!("{error}\n\nPress Ctrl+C to copy your dictation:\n\n{text}"));
                    return Err(error);
                }
                Ok(Some(String::new()))
            } else {
                Ok(Some(text))
            }
        });
        // Idle first: the page enables its buttons as soon as it hears the result.
        *app.state::<Voice>().0.lock().unwrap() = Phase::Idle;
        match result {
            Ok(None) => status(
                &app,
                "Whisper installed",
                "Press Ctrl+Alt+D or click the mic to start.",
                external,
            ),
            Ok(Some(text)) => status(&app, "Ready", &text, external),
            Err(error) => status(&app, "Dictation stopped", &error, external),
        }
        if let Some(text) = unsent {
            rfd::MessageDialog::new().set_title("Dictation not typed").set_description(text).show();
        }
    });
}

fn type_text(hwnd: Target, text: &str) -> Result<(), String> {
    let mut keys = Vec::new();
    for unit in text.encode_utf16() {
        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
            keys.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wScan: unit,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            });
        }
    }
    if hwnd.0 == 0 || hwnd.1 == 0 || foreground() != hwnd {
        return Err("The active window changed. No text was typed.".into());
    }
    // Send the entire line together, without modifying the clipboard or pressing Enter.
    if unsafe { SendInput(&keys, size_of::<INPUT>() as i32) } != keys.len() as u32 {
        return Err("Windows blocked typing in this window.".into());
    }
    Ok(())
}

fn execute(cmd: &mut Command, seconds: u64) -> Result<(), String> {
    let mut child = cmd
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let end = Instant::now() + Duration::from_secs(seconds);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{} took too long.", cmd.get_program().to_string_lossy()));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if status.success() {
        Ok(())
    } else if status.code() == Some(0xC0000135_u32 as i32) {
        // A DLL is missing: whisper.cpp needs Microsoft's C++ runtime.
        Err("Install the Microsoft Visual C++ Redistributable (x64), then try again.".into())
    } else {
        Err(format!(
            "{} failed ({}).",
            cmd.get_program().to_string_lossy(),
            status
        ))
    }
}

fn download(dir: &Path, file: &str, url: &str, hash: &str) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let path = dir.join(file);
    execute(
        Command::new(system_tool("curl.exe"))
            .args([
                "-q",
                "-fsSL",
                "--proto",
                "=https",
                "--max-time",
                "900",
                url,
                "-o",
            ])
            .arg(&path),
        910,
    )?;
    let mut sha = Sha256::new();
    let mut data = fs::File::open(path).map_err(|e| e.to_string())?;
    std::io::copy(&mut data, &mut sha).map_err(|e| e.to_string())?;
    if format!("{:x}", sha.finalize()) != hash {
        return Err("Speech download failed verification.".into());
    }
    Ok(())
}

fn system_tool(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default())
        .join("System32")
        .join(name)
}

fn engine(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("whisper-1.8.2-small-q5"))
}

fn install(app: &AppHandle, external: bool) -> Result<Option<PathBuf>, String> {
    let root = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let engine = engine(app)?;
    if engine.is_dir() {
        return Ok(Some(engine));
    }
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
    if MessageDialog::new().set_title("Set up local dictation")
        .set_description("Download Whisper and its multilingual model (about 195 MB)? Audio stays on this PC. Start dictation again after setup.")
        .set_buttons(MessageButtons::YesNo).show() != MessageDialogResult::Yes {
        return Err("Setup cancelled.".into());
    }
    status(
        app,
        "Downloading Whisper",
        "Start dictation again after setup.",
        external,
    );
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let tmp = tempfile::tempdir_in(root).map_err(|e| e.to_string())?;
    let dir = tmp.path();
    download(
        dir,
        "runtime.zip",
        "https://github.com/ggml-org/whisper.cpp/releases/download/v1.8.2/whisper-bin-x64.zip",
        "b1514ebc099765e39fa37eb780b92a140a94c86bb0b3b3d98226b38825979732",
    )?;
    execute(Command::new(system_tool("tar.exe")).current_dir(dir).args([
        "-xf",
        "runtime.zip",
        "Release/whisper-cli.exe",
        "Release/*.dll",
    ]), 120)?;
    let release = dir.join("Release");
    download(
        &release,
        "model.bin",
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
        "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
    )?;
    fs::rename(release, engine).map_err(|e| e.to_string())?;
    Ok(None)
}

fn run(app: &AppHandle, external: bool, engine: PathBuf) -> Result<String, String> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("No microphone available.")?;
    let config = device.default_input_config().map_err(|e| e.to_string())?;
    let samples = Arc::new(Mutex::new(Vec::new()));
    let (stop, wait) = mpsc::channel();
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => capture::<f32>,
        cpal::SampleFormat::I16 => capture::<i16>,
        cpal::SampleFormat::U16 => capture::<u16>,
        _ => return Err("Unsupported microphone format.".into()),
    }(&device, &config.config(), samples.clone(), stop.clone())?;
    stream.play().map_err(|e| e.to_string())?;
    *app.state::<Voice>().0.lock().unwrap() = Phase::Listening(stop);
    status(
        app,
        "Listening",
        "Ctrl+Alt+D to finish (two minutes maximum).",
        external,
    );
    if let Ok(result) = wait.recv_timeout(Duration::from_secs(120)) {
        result?;
    }
    drop(stream);
    *app.state::<Voice>().0.lock().unwrap() = Phase::Busy;
    status(
        app,
        "Transcribing",
        "Keep the same window active.",
        external,
    );
    let samples = resample(&samples.lock().unwrap(), config.sample_rate().0 as usize).collect();
    transcribe(&engine, samples)
}

/// 16 kHz mono samples to text.
fn transcribe(engine: &Path, samples: Vec<i16>) -> Result<String, String> {
    if samples.len() < 4000 || !samples.iter().any(|v| v.unsigned_abs() > 160) {
        return Err("No speech detected. Check your microphone.".into());
    }
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav =
        hound::WavWriter::create(tmp.path().join("audio.wav"), spec).map_err(|e| e.to_string())?;
    for v in samples {
        wav.write_sample(v).map_err(|e| e.to_string())?;
    }
    wav.finalize().map_err(|e| e.to_string())?;
    execute(
        Command::new(engine.join("whisper-cli.exe"))
            .current_dir(tmp.path())
            .arg("-m")
            .arg(engine.join("model.bin"))
            .args(["-l", "auto", "-nt", "-otxt", "-f", "audio.wav"]),
        600,
    )?;
    let raw = fs::read_to_string(tmp.path().join("audio.wav.txt")).map_err(|e| e.to_string())?;
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || text == "[BLANK_AUDIO]" {
        return Err("No speech detected.".into());
    }
    Ok(text)
}

fn capture<T: cpal::SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Arc<Mutex<Vec<f32>>>,
    stop: mpsc::Sender<Result<(), String>>,
) -> Result<cpal::Stream, String>
where
    f32: cpal::FromSample<T>,
{
    let channels = config.channels as usize;
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                samples
                    .lock()
                    .unwrap()
                    .extend(data.chunks_exact(channels).map(|frame| {
                        frame.iter().map(|s| s.to_sample::<f32>()).sum::<f32>() / channels as f32
                    }));
            },
            move |error| {
                let _ = stop.send(Err(error.to_string()));
            },
            None,
        )
        .map_err(|e| e.to_string())
}

fn resample(samples: &[f32], rate: usize) -> impl Iterator<Item = i16> + '_ {
    (0..samples.len() * 16000 / rate).map(move |i| {
        let start = i * rate / 16000;
        let end = ((i + 1) * rate / 16000).max(start + 1);
        let frame = &samples[start..end];
        (frame.iter().sum::<f32>() / frame.len() as f32 * 32767.) as i16
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_microphone_rates_to_mono_whisper_pcm() {
        for rate in [8000, 16000, 44100, 48000] {
            let samples = vec![0.5; rate];
            assert_eq!(
                resample(&samples, rate).collect::<Vec<_>>(),
                vec![16383; 16000]
            );
        }
    }
    #[test]
    fn silence_is_not_transcribed() {
        for samples in [vec![], vec![9000; 100], vec![20; 16000]] {
            assert!(transcribe(Path::new("missing"), samples).unwrap_err().starts_with("No speech"));
        }
        assert!(!transcribe(Path::new("missing"), vec![9000; 16000]).unwrap_err().starts_with("No speech"));
    }
    #[test]
    fn ends_a_program_that_hangs() {
        let start = Instant::now();
        let error = execute(Command::new(system_tool("ping.exe")).args(["-n", "30", "127.0.0.1"]), 1).unwrap_err();
        assert!(error.ends_with("took too long.") && start.elapsed().as_secs() < 10);
        assert!(execute(Command::new(system_tool("ping.exe")).args(["-n", "1", "127.0.0.1"]), 20).is_ok());
    }
    #[test]
    fn refuses_missing_target() {
        assert!(type_text((0, 0), "test").is_err());
    }
}

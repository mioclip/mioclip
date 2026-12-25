//! Cross-platform built-in TTS (`speak_text`) and online audio playback (`play_audio_url`).
//!
//! Only one clip plays at a time; triggering the exact same text or URL while it
//! is still playing toggles playback off.

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Mutex, OnceLock},
    time::Duration,
};

const MAX_SPEAK_CHARS: usize = 4_000;
const MAX_AUDIO_BYTES: u64 = 5 * 1024 * 1024;
const AUDIO_TIMEOUT: Duration = Duration::from_secs(10);

struct PlaybackHandle {
    child: Child,
    tag: String,
    temp_file: Option<PathBuf>,
}

fn active_slot() -> &'static Mutex<Option<PlaybackHandle>> {
    static SLOT: OnceLock<Mutex<Option<PlaybackHandle>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn cleanup_handle(mut handle: PlaybackHandle) {
    let _ = handle.child.kill();
    let _ = handle.child.wait();
    if let Some(path) = handle.temp_file {
        let _ = std::fs::remove_file(path);
    }
}

/// Stops any active TTS or audio URL playback immediately.
pub fn stop_speaking() {
    let prev = active_slot().lock().ok().and_then(|mut s| s.take());
    if let Some(handle) = prev {
        cleanup_handle(handle);
    }
}

/// Returns `true` if `tag` was already actively playing and has been toggled off.
fn toggle_or_stop(tag: &str) -> bool {
    let mut guard = match active_slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    if let Some(mut existing) = guard.take() {
        let still_running = matches!(existing.child.try_wait(), Ok(None));
        let same_tag = existing.tag == tag;
        cleanup_handle(existing);
        if still_running && same_tag {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

/// Speaks `text` using the OS native TTS engine (passing user text safely via env/argv).
pub fn speak_text(text: &str, lang: Option<&str>) -> Result<(), String> {
    let trimmed: String = text.trim().chars().take(MAX_SPEAK_CHARS).collect();
    if trimmed.is_empty() {
        return Err("没有可朗读的文本".into());
    }
    let tag = format!("tts:{}:{trimmed}", lang.unwrap_or(""));
    if toggle_or_stop(&tag) {
        return Ok(());
    }

    #[cfg(windows)]
    let child = {
        let script = r#"
Add-Type -AssemblyName System.Speech
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
$lang = $env:MIOCLIP_SPEAK_LANG
if ($lang) {
    try {
        $v = $s.GetInstalledVoices() | Where-Object { $_.VoiceInfo.Culture.Name -like "$lang*" } | Select-Object -First 1
        if (-not $v -and $lang -match '^([a-zA-Z]+)[-_]') {
            $base = $Matches[1]
            $v = $s.GetInstalledVoices() | Where-Object { $_.VoiceInfo.Culture.Name -like "$base*" } | Select-Object -First 1
        }
        if ($v) { $s.SelectVoice($v.VoiceInfo.Name) }
    } catch {}
}
$s.Speak($env:MIOCLIP_SPEAK_TEXT)
"#;
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("MIOCLIP_SPEAK_TEXT", &trimmed)
            .env("MIOCLIP_SPEAK_LANG", lang.unwrap_or("").trim())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        apply_no_window(&mut cmd);
        cmd.spawn().map_err(|e| format!("无法启动语音引擎: {e}"))?
    };

    #[cfg(target_os = "macos")]
    let child = {
        let mut cmd = Command::new("say");
        cmd.arg(&trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd.spawn().map_err(|e| format!("无法启动 say: {e}"))?
    };

    #[cfg(target_os = "linux")]
    let child = {
        let mut spawned = None;
        for bin in ["espeak-ng", "espeak", "spd-say"] {
            let mut cmd = Command::new(bin);
            cmd.arg(&trimmed)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if let Ok(c) = cmd.spawn() {
                spawned = Some(c);
                break;
            }
        }
        spawned.ok_or_else(|| "未找到可用的 TTS 命令 (espeak-ng / espeak / spd-say)".to_owned())?
    };

    if let Ok(mut guard) = active_slot().lock()
        && let Some(prev) = guard.replace(PlaybackHandle {
            child,
            tag,
            temp_file: None,
        })
    {
        cleanup_handle(prev);
    }
    Ok(())
}

fn infer_audio_ext(url: &str, content_type: &str) -> &'static str {
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("wav") {
        return "wav";
    }
    if ct.contains("ogg") {
        return "ogg";
    }
    let clean = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if clean.ends_with(".wav") {
        "wav"
    } else if clean.ends_with(".ogg") {
        "ogg"
    } else {
        "mp3"
    }
}

/// Downloads and plays an `http://` or `https://` audio clip off the UI thread.
pub fn play_audio_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("仅支持 http/https 音频链接".into());
    }
    let tag = format!("url:{trimmed}");
    if toggle_or_stop(&tag) {
        return Ok(());
    }

    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(AUDIO_TIMEOUT))
        .build()
        .new_agent();
    let mut resp = agent
        .get(trimmed)
        .call()
        .map_err(|e| format!("音频下载失败: {e}"))?;
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let ext = infer_audio_ext(trimmed, &ct);

    let mut bytes = Vec::new();
    let mut reader = resp.body_mut().as_reader();
    use std::io::Read as _;
    reader
        .by_ref()
        .take(MAX_AUDIO_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("音频读取失败: {e}"))?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_AUDIO_BYTES {
        return Err("音频文件为空或超过 5 MB 上限".into());
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_path = std::env::temp_dir().join(format!("mioclip-audio-{stamp}.{ext}"));
    std::fs::write(&temp_path, &bytes).map_err(|e| format!("临时音频写入失败: {e}"))?;

    #[cfg(windows)]
    let child_res = {
        let script = r#"
Add-Type -AssemblyName PresentationCore
$p = New-Object System.Windows.Media.MediaPlayer
$p.Open([Uri]$env:MIOCLIP_AUDIO_FILE)
$sw = [System.Diagnostics.Stopwatch]::StartNew()
while (-not $p.NaturalDuration.HasTimeSpan -and $sw.ElapsedMilliseconds -lt 3000) { Start-Sleep -Milliseconds 50 }
$p.Play()
Start-Sleep -Milliseconds 120
$maxMs = if ($p.NaturalDuration.HasTimeSpan) { [Math]::Min(60000, [int]$p.NaturalDuration.TimeSpan.TotalMilliseconds + 500) } else { 15000 }
Start-Sleep -Milliseconds $maxMs
$p.Close()
Remove-Item -LiteralPath $env:MIOCLIP_AUDIO_FILE -Force -ErrorAction SilentlyContinue
"#;
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("MIOCLIP_AUDIO_FILE", &temp_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        apply_no_window(&mut cmd);
        cmd.spawn()
    };

    #[cfg(target_os = "macos")]
    let child_res = Command::new("afplay")
        .arg(&temp_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    #[cfg(target_os = "linux")]
    let child_res = Command::new("ffplay")
        .args(["-nodisp", "-autoexit", "-loglevel", "quiet"])
        .arg(&temp_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .or_else(|_| {
            Command::new("aplay")
                .arg(&temp_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
        });

    let child = match child_res {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!("音频播放失败: {e}"));
        }
    };

    if let Ok(mut guard) = active_slot().lock()
        && let Some(prev) = guard.replace(PlaybackHandle {
            child,
            tag,
            temp_file: Some(temp_path),
        })
    {
        cleanup_handle(prev);
    }
    Ok(())
}

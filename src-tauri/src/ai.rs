//! Ollama AI renaming for Mouzi — Intel Mac fork (branch `intel-macos-ollama`).
//!
//! Local-only: talks to Ollama at `http://localhost:11434` by shelling out
//! to `curl` (shipped with macOS; no new Rust dependency was added, so
//! `Cargo.lock` does not need regenerating for this change). No cloud,
//! no Apple Intelligence, no ONNX runtime.
//!
//! Design (agreed with Jamshaid, 2026-11-30):
//! - Mode `prompt` (default): a name is only *suggested* in the Review
//!   Queue preview; the user approves / edits / keeps the original.
//! - Mode `auto`: rename immediately, only for a confident suggestion;
//!   every rename is logged to History and can be undone.
//! - Mode `off`: AI renaming is disabled entirely.
//! - Folder modes: silent folders use the global AI mode, manual / suggest
//!   folders are always Prompt (they collect for the Review Queue),
//!   paused folders are never AI-renamed.
//! - Only "junk" names are ever renamed (IMG_…, Screenshot …, document (3),
//!   scan_…, hex / numeric stems). Names the user chose are never touched.
//! - On any failure (Ollama down, timeout, empty / UNKNOWN answer, bad
//!   name) the caller falls back to Mouzi's normal rules and does not rename.
//!
//! Content extraction in v1 is deliberately small and dependency-free:
//! - Images / screenshots: the image goes to the vision model, which also
//!   does the OCR.
//! - Text files (txt/md/csv/rtf): first 2000 characters.
//! - PDFs: `/Title` metadata plus a printable-string scan of the first
//!   128 KiB (best effort, no PDF crate yet — see docs/INTEL-MAC-OLLAMA.md).
//! - Anything else: filename and metadata only.

use crate::db::get_db;
use crate::rules::FileInfo;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

pub const DEFAULT_OLLAMA_URL: &str = "http://localhost:11434";
pub const DEFAULT_VISION_MODEL: &str = "qwen3-vl:8b";
pub const DEFAULT_TEXT_MODEL: &str = "qwen2.5:3b";
pub const FALLBACK_VISION_MODEL: &str = "moondream:latest";
pub const FALLBACK_TEXT_MODEL: &str = "qwen2.5:3b";
/// Max AI suggestions computed in a single preview. Ollama on an Intel CPU
/// is slow; files past this cap fall back to the normal rules in that preview.
pub const MAX_AI_SUGGESTIONS_PER_PREVIEW: usize = 10;
/// Do not send images larger than this to Ollama.
pub const MAX_IMAGE_BYTES: u64 = 2_000_000;

// ---------------------------------------------------------------------------
// Settings (own table, so AppSettings and its explicit-column SQL in db.rs
// are untouched)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    pub mode: String,
    pub ollama_url: String,
    pub vision_model: String,
    pub text_model: String,
    pub timeout_seconds: u64,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            mode: "prompt".to_string(),
            ollama_url: DEFAULT_OLLAMA_URL.to_string(),
            vision_model: DEFAULT_VISION_MODEL.to_string(),
            text_model: DEFAULT_TEXT_MODEL.to_string(),
            timeout_seconds: 60,
        }
    }
}

pub fn get_ai_settings() -> Result<AiSettings, String> {
    let db = get_db();
    let conn = db.lock().unwrap();
    conn.execute(
        "CREATE TABLE IF NOT EXISTS ai_settings (id INTEGER PRIMARY KEY, mode TEXT NOT NULL DEFAULT 'prompt', ollama_url TEXT NOT NULL DEFAULT 'http://localhost:11434', vision_model TEXT NOT NULL DEFAULT 'qwen3-vl:8b', text_model TEXT NOT NULL DEFAULT 'qwen2.5:3b', timeout_seconds INTEGER NOT NULL DEFAULT 60)",
        [],
    )
    .map_err(|e| e.to_string())?;
    let row = conn
        .query_row(
            "SELECT mode, ollama_url, vision_model, text_model, timeout_seconds FROM ai_settings WHERE id = 1",
            [],
            |r| {
                Ok(AiSettings {
                    mode: r.get(0)?,
                    ollama_url: r.get(1)?,
                    vision_model: r.get(2)?,
                    text_model: r.get(3)?,
                    timeout_seconds: r.get(4)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(settings) = row {
        return Ok(settings);
    }
    let defaults = AiSettings::default();
    conn.execute(
        "INSERT INTO ai_settings (id, mode, ollama_url, vision_model, text_model, timeout_seconds) VALUES (1, ?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![
            defaults.mode,
            defaults.ollama_url,
            defaults.vision_model,
            defaults.text_model,
            defaults.timeout_seconds
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(defaults)
}

pub fn update_ai_settings(settings: &AiSettings) -> Result<(), String> {
    if !["prompt", "auto", "off"].contains(&settings.mode.as_str()) {
        return Err("AI mode must be prompt, auto or off".into());
    }
    if settings.ollama_url.trim().is_empty()
        || !(settings.ollama_url.starts_with("http://")
            || settings.ollama_url.starts_with("https://"))
    {
        return Err("Ollama URL must start with http:// or https://".into());
    }
    if settings.vision_model.trim().is_empty() || settings.text_model.trim().is_empty() {
        return Err("Ollama model names must not be empty".into());
    }
    if !(5..=300).contains(&settings.timeout_seconds) {
        return Err("Timeout must be between 5 and 300 seconds".into());
    }
    let _ = get_ai_settings()?; // ensure the table exists
    let db = get_db();
    let conn = db.lock().unwrap();
    let updated = conn
        .execute(
            "UPDATE ai_settings SET mode=?1, ollama_url=?2, vision_model=?3, text_model=?4, timeout_seconds=?5 WHERE id=1",
            rusqlite::params![
                settings.mode,
                settings.ollama_url,
                settings.vision_model,
                settings.text_model,
                settings.timeout_seconds
            ],
        )
        .map_err(|e| e.to_string())?;
    if updated == 0 {
        conn.execute(
            "INSERT INTO ai_settings (id, mode, ollama_url, vision_model, text_model, timeout_seconds) VALUES (1, ?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                settings.mode,
                settings.ollama_url,
                settings.vision_model,
                settings.text_model,
                settings.timeout_seconds
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Which files are eligible, and which names are "junk"
// ---------------------------------------------------------------------------

const TEXT_EXTS: &[&str] = &["pdf", "txt", "md", "rtf", "csv"];
const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "heic", "heif", "webp", "gif", "bmp"];

pub fn is_image(file: &FileInfo) -> bool {
    IMAGE_EXTS.contains(&file.extension.as_str())
}

pub fn is_ai_eligible(file: &FileInfo) -> bool {
    TEXT_EXTS.contains(&file.extension.as_str()) || is_image(file)
}

/// True only for a word boundary after `word`: the stem is exactly `word`,
/// or `word` followed by a space / `_` / `-` / ` (`. This keeps e.g.
/// "Documentary - Birds" and "Download Manager Guide" out of the junk set.
fn starts_with_word(lower: &str, word: &str) -> bool {
    lower == word
        || lower.starts_with(&format!("{word} "))
        || lower.starts_with(&format!("{word}_"))
        || lower.starts_with(&format!("{word}-"))
        || lower.starts_with(&format!("{word} ("))
}

pub fn is_junk_name(name: &str) -> bool {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    let lower = stem.to_lowercase();
    let trimmed = lower.trim();
    if trimmed.is_empty() {
        return false;
    }
    for prefix in [
        "img_", "img-", "dsc_", "dsc-", "screenshot", "screen shot", "screen-shot", "scan_",
        "scan-",
    ] {
        if trimmed.starts_with(prefix) {
            return true;
        }
    }
    for word in ["document", "download", "untitled", "file", "image"] {
        if starts_with_word(trimmed, word) {
            return true;
        }
    }
    // Mostly digits / hex with separators, e.g. 2304.02643v1, 8812, a1b2c3d4.
    let meaningful: Vec<char> = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if meaningful.len() >= 4 {
        let digits = meaningful.iter().filter(|c| c.is_ascii_digit()).count();
        if digits as f64 / meaningful.len() as f64 > 0.6 {
            return true;
        }
        if meaningful.len() >= 8 && meaningful.iter().all(|c| c.is_ascii_hexdigit()) {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Sanitising the model's answer
// ---------------------------------------------------------------------------

pub fn sanitize_ai_name(raw: &str, extension: &str) -> Option<String> {
    let mut stem = raw.lines().next().unwrap_or("").trim().to_string();
    stem = stem
        .trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .trim()
        .to_string();
    if !extension.is_empty() {
        let suffix = format!(".{}", extension.to_lowercase());
        if stem.to_lowercase().ends_with(&suffix) {
            stem.truncate(stem.len() - suffix.len());
        }
    }
    stem = stem.trim_end_matches(['.', ' ']).to_string();
    let mut clean = String::new();
    for ch in stem.chars() {
        if ch.is_control() || "<>:\"/\\|?*".contains(ch) {
            continue;
        }
        if ch.is_whitespace() {
            if !clean.ends_with(' ') {
                clean.push(' ');
            }
        } else {
            clean.push(ch);
        }
    }
    let stem = clean.trim().to_string();
    if stem.is_empty() || stem.len() > 100 {
        return None;
    }
    if [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ]
    .contains(&stem.to_uppercase().as_str())
    {
        return None;
    }
    if stem.eq_ignore_ascii_case("unknown") {
        return None;
    }
    let name = if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{extension}")
    };
    if name.len() > 200 {
        return None;
    }
    Some(name)
}

// ---------------------------------------------------------------------------
// Content extraction (best effort, no new crates)
// ---------------------------------------------------------------------------

fn pdf_title(head: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(head);
    let idx = text.find("/Title")?;
    let rest = &text[idx + "/Title".len()..];
    let start = rest.find('(')? + 1;
    let end = rest[start..].find(')')? + start;
    let title = rest[start..end].trim().to_string();
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

fn extract_text_excerpt(path: &Path, extension: &str) -> Option<String> {
    match extension {
        "txt" | "md" | "csv" | "rtf" => {
            let bytes = std::fs::read(path).ok()?;
            let text = String::from_utf8_lossy(&bytes[..bytes.len().min(65536)]);
            let excerpt: String = text.chars().take(2000).collect();
            let excerpt = excerpt.trim().to_string();
            if excerpt.is_empty() {
                None
            } else {
                Some(excerpt)
            }
        }
        "pdf" => {
            let bytes = std::fs::read(path).ok()?;
            let head = &bytes[..bytes.len().min(131072)];
            let mut parts: Vec<String> = Vec::new();
            if let Some(title) = pdf_title(head) {
                parts.push(title);
            }
            // Printable-string scan: keep only runs that read like text
            // (contain a space and are mostly letters), so font / object
            // names in the PDF binary do not become the "content".
            let text = String::from_utf8_lossy(head);
            let mut run = String::new();
            for ch in text.chars() {
                if ch.is_ascii_graphic() || ch == ' ' {
                    run.push(ch);
                } else {
                    if run.len() >= 24 {
                        let letters = run.chars().filter(|c| c.is_alphabetic()).count();
                        if run.contains(' ') && letters * 2 > run.len() {
                            parts.push(run.clone());
                        }
                    }
                    run.clear();
                }
                if parts.join(" ").len() > 1500 {
                    break;
                }
            }
            if run.len() >= 24 {
                let letters = run.chars().filter(|c| c.is_alphabetic()).count();
                if run.contains(' ') && letters * 2 > run.len() {
                    parts.push(run);
                }
            }
            let joined = parts.join(" ");
            let excerpt: String = joined
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(2000)
                .collect();
            if excerpt.trim().is_empty() {
                None
            } else {
                Some(excerpt.trim().to_string())
            }
        }
        _ => None,
    }
}

fn base64_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Ollama via curl (macOS ships curl; localhost only)
// ---------------------------------------------------------------------------

fn ollama_chat(
    settings: &AiSettings,
    model: &str,
    prompt: &str,
    image_b64: Option<&str>,
) -> Result<String, String> {
    let mut message = serde_json::json!({ "role": "user", "content": prompt });
    if let Some(img) = image_b64 {
        message["images"] = serde_json::json!([img]);
    }
    let body = serde_json::json!({
        "model": model,
        "messages": [message],
        "stream": false,
        "options": { "temperature": 0.2, "num_predict": 40 }
    });
    // Pass the (possibly large, base64 image) payload via a temp file
    // rather than argv, then delete it.
    let payload_path =
        std::env::temp_dir().join(format!("mouzi-ai-{}.json", std::process::id()));
    std::fs::write(
        &payload_path,
        serde_json::to_string(&body).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let url = format!("{}/api/chat", settings.ollama_url.trim_end_matches('/'));
    let output = Command::new("curl")
        .args([
            "-sS",
            "-m",
            &settings.timeout_seconds.to_string(),
            "-X",
            "POST",
            &url,
            "-H",
            "Content-Type: application/json",
            "-d",
            &format!("@{}", payload_path.to_string_lossy()),
        ])
        .output();
    let _ = std::fs::remove_file(&payload_path);
    let output = output
        .map_err(|e| format!("Ollama request failed (is Ollama running? curl error: {e})"))?;
    if !output.status.success() {
        return Err(format!(
            "Ollama request failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("Ollama returned invalid JSON: {e}"))?;
    let content = value
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if content.is_empty() {
        return Err("Ollama returned an empty answer".into());
    }
    Ok(content)
}

fn try_model(
    settings: &AiSettings,
    model: &str,
    path: &Path,
    file: &FileInfo,
    prompt: &str,
) -> Result<Option<(String, String)>, String> {
    let image_b64: Option<String> = if is_image(file) {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Ok(None);
        }
        Some(base64_encode(&bytes))
    } else {
        None
    };
    let full_prompt = if is_image(file) {
        format!("{prompt} Look at the image.")
    } else {
        match extract_text_excerpt(path, &file.extension) {
            Some(excerpt) => format!("{prompt}\n\nFile content (first part):\n{excerpt}"),
            None => format!("{prompt}\n\nNo readable text found; use the filename only."),
        }
    };
    let content = ollama_chat(settings, model, &full_prompt, image_b64.as_deref())?;
    if content.eq_ignore_ascii_case("unknown") {
        return Ok(None);
    }
    Ok(sanitize_ai_name(&content, &file.extension)
        .map(|name| (name, model.to_string())))
}

/// Returns `Ok(Some((suggested_name_with_extension, model)))`,
/// `Ok(None)` when no AI rename applies (mode off, not eligible, not a
/// junk name, model said UNKNOWN, or no safe name could be made),
/// or `Err` when Ollama could not be reached at all.
pub fn suggest_name(
    path: &Path,
    file: &FileInfo,
    settings: &AiSettings,
) -> Result<Option<(String, String)>, String> {
    if settings.mode == "off" {
        return Ok(None);
    }
    if !is_ai_eligible(file) || !is_junk_name(&file.name) {
        return Ok(None);
    }
    let prompt = format!(
        "Give a short, clear filename stem for this file. Reply with ONLY the stem: no extension, no path, no quotes, no explanation. Use Title Case words separated by spaces, at most 8 words. Original filename: {}. If you cannot tell what the file is, reply exactly: UNKNOWN",
        file.name
    );
    let (primary, fallback): (&str, &str) = if is_image(file) {
        (settings.vision_model.as_str(), FALLBACK_VISION_MODEL)
    } else {
        (settings.text_model.as_str(), FALLBACK_TEXT_MODEL)
    };
    let mut models = vec![primary];
    if fallback != primary {
        models.push(fallback);
    }
    let mut last_error: Option<String> = None;
    for model in models {
        match try_model(settings, model, path, file, &prompt) {
            Ok(Some(result)) => return Ok(Some(result)),
            Ok(None) => continue,
            Err(e) => last_error = Some(e),
        }
    }
    match last_error {
        Some(e) => Err(e),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Status + Tauri commands
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct AiStatus {
    pub reachable: bool,
    pub models: Vec<String>,
    pub ollama_url: String,
}

pub fn ai_status() -> Result<AiStatus, String> {
    let settings = get_ai_settings()?;
    let url = format!("{}/api/tags", settings.ollama_url.trim_end_matches('/'));
    let output = Command::new("curl")
        .args(["-sS", "-m", "5", &url])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Ok(AiStatus {
            reachable: false,
            models: Vec::new(),
            ollama_url: settings.ollama_url,
        });
    }
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).unwrap_or(serde_json::Value::Null);
    let models = value
        .get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("name")?.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    Ok(AiStatus {
        reachable: true,
        models,
        ollama_url: settings.ollama_url,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct AiSuggestion {
    pub suggested_name: String,
    pub model: String,
}

#[tauri::command]
pub fn get_ai_settings_cmd() -> Result<AiSettings, String> {
    get_ai_settings()
}

#[tauri::command]
pub fn update_ai_settings_cmd(settings: AiSettings) -> Result<(), String> {
    update_ai_settings(&settings)
}

#[tauri::command]
pub fn ai_status_cmd() -> Result<AiStatus, String> {
    ai_status()
}

#[tauri::command]
pub async fn ai_suggest_cmd(path: String) -> Result<Option<AiSuggestion>, String> {
    let path_buf = std::path::PathBuf::from(&path);
    tauri::async_runtime::spawn_blocking(move || {
        let settings = get_ai_settings()?;
        let file = crate::rules::scan_file(&path_buf).ok_or("Cannot read file metadata")?;
        match suggest_name(&path_buf, &file, &settings)? {
            Some((name, model)) => Ok(Some(AiSuggestion {
                suggested_name: name,
                model,
            })),
            None => Ok(None),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_names_are_detected() {
        assert!(is_junk_name("IMG_4821.jpg"));
        assert!(is_junk_name("Screenshot 2026-11-10 at 9.41.07.png"));
        assert!(is_junk_name("document (3).pdf"));
        assert!(is_junk_name("scan_20261104_8812.pdf"));
        assert!(is_junk_name("2304.02643v1.pdf"));
        assert!(!is_junk_name("Rent Agreement.pdf"));
        assert!(!is_junk_name("Documentary - Birds.mp4"));
        assert!(!is_junk_name("Download Manager Guide.pdf"));
        assert!(!is_junk_name("Colosseum in Rome.heic"));
    }

    #[test]
    fn sanitising_rejects_unsafe_names() {
        assert_eq!(
            sanitize_ai_name("Rent Agreement", "pdf"),
            Some("Rent Agreement.pdf".to_string())
        );
        assert_eq!(
            sanitize_ai_name("\"Rent Agreement.pdf\"", "pdf"),
            Some("Rent Agreement.pdf".to_string())
        );
        assert_eq!(sanitize_ai_name("a/b\\c:d", "pdf"), Some("abcd.pdf".to_string()));
        assert_eq!(sanitize_ai_name("UNKNOWN", "pdf"), None);
        assert_eq!(sanitize_ai_name("CON", "pdf"), None);
        assert_eq!(sanitize_ai_name("", "pdf"), None);
    }
}

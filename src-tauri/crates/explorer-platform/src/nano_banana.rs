//! Nano Banana image editing via Gemini CLI, for every shell (#2076).
//! Issue: feat/nano-banana, fix/tier2-hardening (audit S2)
//!
//! Spawns `gemini "/edit <staged-source> '<prompt>' --output <staged-output>"`
//! as a subprocess, returns a job ID immediately, and emits completion/error
//! events through the shell's [`PluginJobEvents`] sink.
//!
//! The slash-command string is re-parsed by gemini, so nothing
//! attacker-influenceable may appear in it: the source image is first copied
//! into a job-scoped work dir under a neutral name, gemini writes to a neutral
//! output name there, and only then is the result moved to the user's
//! requested destination. Tool auto-approval is restricted to `edit_image`
//! (no `--yolo`).
#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)

use crate::error::AppError;
use crate::plugin_job::{self, CommitTraced, PluginJobEvents};
use crate::report_redaction::Redactor;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

const MAX_CLI_OUTPUT_SCAN_BYTES: usize = 16 * 1024;
const MAX_CLI_ERROR_CHARS: usize = 400;

struct CliRedactionPatterns {
    ansi: Regex,
    auth_header: Regex,
    bearer: Regex,
    named_secret: Regex,
    generic_assign: Regex,
    cli_flag: Regex,
    json_secret: Regex,
    google_api_key: Regex,
    google_oauth: Regex,
    sk_key: Regex,
    github_token: Regex,
    jwt: Regex,
    file_url: Regex,
    windows_path: Regex,
    unix_or_tilde_path: Regex,
}

static CLI_REDACTION: LazyLock<CliRedactionPatterns> = LazyLock::new(|| {
    CliRedactionPatterns {
    ansi: Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap(),
    auth_header: Regex::new(
        r#"(?i)\b(authorization)\s*([=:])\s*(?:(bearer|basic|token|key)\s+)?([^\s"'`,;)}\]]+)"#,
    )
    .unwrap(),
    bearer: Regex::new(r#"(?i)\b(bearer)\s+([^\s"'`,;)}\]]+)"#).unwrap(),
    named_secret: Regex::new(
        r#"(?i)\b(x-goog-api-key|x-api-key|api[_-]?key|gemini_api_key|google_api_key|fal_key|access[_-]?token|refresh[_-]?token|id[_-]?token|auth[_-]?token|client[_-]?secret)\s*([=:])\s*(?:"[^"]*"|'[^']*'|[^\s&"'`,;)}\]]+)"#,
    )
    .unwrap(),
    generic_assign: Regex::new(
        r#"(?i)\b(key|token|secret|password|passwd|auth)\s*([=:])\s*(?:"[^"]*"|'[^']*'|[^\[\s&"'`,;)}\]][^\s&"'`,;)}\]]*)"#,
    )
    .unwrap(),
    cli_flag: Regex::new(
        r#"(?i)(--?(?:api[_-]?key|key|token|secret|password|passwd))(?:\s+|=)(?:"[^"]*"|'[^']*'|[^\[\s"'`,;)}\]][^\s"'`,;)}\]]*)"#,
    )
    .unwrap(),
    json_secret: Regex::new(
        r#"(?i)"(api[_-]?key|apikey|access[_-]?token|accesstoken|refresh[_-]?token|refreshtoken|id[_-]?token|client[_-]?secret|secret|token|authorization|key)"\s*:\s*"[^"]*""#,
    )
    .unwrap(),
    google_api_key: Regex::new(r"AIza[0-9A-Za-z_-]{10,}").unwrap(),
    google_oauth: Regex::new(r"ya29\.[0-9A-Za-z._-]{8,}").unwrap(),
    sk_key: Regex::new(r"\bsk-(?:proj-|ant-|live-|test-)?[0-9A-Za-z_-]{16,}\b").unwrap(),
    github_token: Regex::new(r"\b(?:ghp|gho|ghu|ghs|ghr|github_pat)_[0-9A-Za-z_]{16,}\b").unwrap(),
    jwt: Regex::new(r"\beyJ[0-9A-Za-z_-]{8,}\.[0-9A-Za-z_-]{8,}\.[0-9A-Za-z_-]{8,}\b").unwrap(),
    file_url: Regex::new(r#"(?i)file://[^\s"'`<>()\[\]{},;]+"#).unwrap(),
    windows_path: Regex::new(r#"(?i)\b[A-Za-z]:(?:\\\\|\\|/)[^\s"'`<>()\[\]{},;]*"#).unwrap(),
    unix_or_tilde_path: Regex::new(
        r#"(^|[\s"'`(=:,;\[{])((?:/(?:home|Users|root|tmp|var|private|etc|opt|mnt|run|media)(?:/[^\s"'`<>()\[\]{}:,;]*)?|~(?:/|\\)[^\s"'`<>()\[\]{}:,;]*))"#,
    )
    .unwrap(),
}
});

/// Redact secrets, tokens, API keys and local/home paths from raw `gemini` CLI
/// stderr bytes and truncate to a short, user-facing summary.
pub fn redact_cli_stderr(stderr: &[u8]) -> String {
    redact_cli_output(stderr, &Redactor::for_current_user(), None)
}

fn redact_cli_output(raw: &[u8], home_redactor: &Redactor, api_key: Option<&str>) -> String {
    // CLIs print the real failure last, after logs or a stack: keep the tail.
    let input_truncated = raw.len() > MAX_CLI_OUTPUT_SCAN_BYTES;
    let slice = &raw[raw.len().saturating_sub(MAX_CLI_OUTPUT_SCAN_BYTES)..];
    let mut text = String::from_utf8_lossy(slice).into_owned();
    if input_truncated {
        // Drop a possibly split leading token at the hard scan boundary so a
        // secret straddling MAX_CLI_OUTPUT_SCAN_BYTES cannot survive partially.
        match text.find(char::is_whitespace) {
            Some(first_ws) => text.replace_range(..first_ws, ""),
            None => text.clear(),
        }
    }

    let patterns = &*CLI_REDACTION;
    text = patterns.ansi.replace_all(&text, "").into_owned();
    if let Some(key) = api_key.filter(|key| !key.is_empty()) {
        text = text.replace(key, "[REDACTED]");
    }
    text = home_redactor.redact(&text);
    text = patterns
        .auth_header
        .replace_all(&text, "$1$2 [REDACTED]")
        .into_owned();
    text = patterns
        .bearer
        .replace_all(&text, "$1 [REDACTED]")
        .into_owned();
    text = patterns
        .named_secret
        .replace_all(&text, "$1$2[REDACTED]")
        .into_owned();
    text = patterns
        .cli_flag
        .replace_all(&text, "$1 [REDACTED]")
        .into_owned();
    text = patterns
        .generic_assign
        .replace_all(&text, "$1$2[REDACTED]")
        .into_owned();
    text = patterns
        .json_secret
        .replace_all(&text, r#""$1":"[REDACTED]""#)
        .into_owned();
    text = patterns
        .google_api_key
        .replace_all(&text, "[REDACTED]")
        .into_owned();
    text = patterns
        .google_oauth
        .replace_all(&text, "[REDACTED]")
        .into_owned();
    text = patterns
        .sk_key
        .replace_all(&text, "[REDACTED]")
        .into_owned();
    text = patterns
        .github_token
        .replace_all(&text, "[REDACTED]")
        .into_owned();
    text = patterns.jwt.replace_all(&text, "[REDACTED]").into_owned();
    text = patterns.file_url.replace_all(&text, "[path]").into_owned();
    text = patterns
        .windows_path
        .replace_all(&text, "[path]")
        .into_owned();
    text = patterns
        .unix_or_tilde_path
        .replace_all(&text, "${1}[path]")
        .into_owned();

    // Collapse control characters and runs of whitespace into single spaces.
    let mut normalized = String::with_capacity(text.len().min(MAX_CLI_ERROR_CHARS + 16));
    let mut prev_space = true;
    for ch in text.chars() {
        if ch.is_whitespace() || ch.is_control() {
            if !prev_space {
                normalized.push(' ');
                prev_space = true;
            }
        } else {
            normalized.push(ch);
            prev_space = false;
        }
    }
    let trimmed = normalized.trim();

    let total = trimmed.chars().count();
    if total > MAX_CLI_ERROR_CHARS {
        let (cut, _) = trimmed
            .char_indices()
            .nth(total - MAX_CLI_ERROR_CHARS)
            .expect("index within char count");
        format!("...{}", trimmed[cut..].trim_start())
    } else if input_truncated && !trimmed.is_empty() {
        format!("...{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// Reads at most the last `limit + 1` bytes of `path`, so callers can tell a
/// longer file (more than `limit` bytes) from one that fit.
fn read_tail_bytes(path: &Path, limit: usize) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let window = limit as u64 + 1;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if len > window && file.seek(SeekFrom::Start(len - window)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    let _ = file.take(window).read_to_end(&mut buf);
    buf
}

fn format_gemini_exit_error(
    status: std::process::ExitStatus,
    stderr: &[u8],
    stdout: &[u8],
    home_redactor: &Redactor,
    api_key: Option<&str>,
) -> String {
    let stderr = redact_cli_output(stderr, home_redactor, api_key);
    let stdout = redact_cli_output(stdout, home_redactor, api_key);
    match (stderr.is_empty(), stdout.is_empty()) {
        (true, true) => format!("gemini exited with {status}"),
        (false, true) => format!("gemini exited with {status}: {stderr}"),
        (true, false) => format!("gemini exited with {status}: {stdout}"),
        (false, false) => format!("gemini exited with {status}: {stderr}\nstdout: {stdout}"),
    }
}

async fn wait_for_child(
    child: &mut tokio::process::Child,
    control: &plugin_job::JobControl,
) -> Result<std::process::ExitStatus, AppError> {
    loop {
        match tokio::time::timeout(std::time::Duration::from_millis(50), child.wait()).await {
            Ok(result) => {
                return result
                    .map_err(|e| AppError::Other(format!("Failed to wait for gemini CLI: {e}")));
            }
            Err(_) => {
                if control.check().is_err() {
                    child
                        .kill()
                        .await
                        .map_err(|e| AppError::Other(format!("Failed to kill gemini CLI: {e}")))?;
                    return Err(AppError::Other("Plugin job cancelled".into()));
                }
            }
        }
    }
}

struct GeminiEdit<'a> {
    source_path: &'a str,
    prompt: &'a str,
    final_output_path: &'a Path,
    api_key: &'a str,
    model: &'a str,
    run: &'a crate::installed_plugins::provenance::TraceRunHandle,
}

/// Single-quote a string for embedding in the gemini slash-command string.
/// A prompt like `x'; rm -rf ~'` must stay a single token when gemini
/// re-parses the command.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A file extension safe to embed in the slash-command: ascii-alphanumeric
/// only, non-empty, lowercase. Falls back to `png`.
fn sanitized_ext(name: &Path) -> String {
    let ext: String = name
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    if ext.is_empty() {
        "png".to_string()
    } else {
        ext
    }
}

/// A Nano Banana edit job's parameters, as the frontend sends them.
pub struct NanoBananaRequest {
    pub source_path: String,
    pub prompt: String,
    pub output_dir: String,
    pub output_filename: String,
    /// The key configured in plugin settings; empty falls back to the
    /// environment (`gemini::resolve_api_key`).
    pub api_key: String,
    pub model: String,
}

/// Start a Nano Banana image editing job.
/// Returns the job ID immediately; emits `nano-banana-complete` or
/// `nano-banana-error` through `events`.
pub async fn start_nano_banana_job<E>(
    events: E,
    request: NanoBananaRequest,
) -> Result<u64, AppError>
where
    E: PluginJobEvents + Send + Sync + 'static,
{
    let NanoBananaRequest {
        source_path,
        prompt,
        output_dir,
        output_filename,
        api_key,
        model,
    } = request;
    let source_path = crate::wire_path::native_text(&source_path)?.into_owned();
    let source = PathBuf::from(&source_path);
    if !source.exists() {
        return Err(AppError::NotFound(source_path));
    }

    let final_output_path = plugin_job::validate_output_target(&output_dir, &output_filename)?;

    let api_key = crate::gemini::resolve_api_key(&api_key)?;
    if prompt.trim().is_empty() || prompt.len() > 16_000 {
        return Err(AppError::Other(
            "Enter an edit prompt of 1–16,000 bytes".into(),
        ));
    }
    let (captured, run) = crate::executor::spawn_blocking({
        let prompt = prompt.clone(); let model = model.clone();
        move || {
            let captured = crate::image_operation::CapturedImage::read(&source)?;
            let run = crate::installed_plugins::provenance::begin_operation(crate::installed_plugins::provenance::OperationStart {
                operation: "image.gemini.edit".into(),
                parameters: serde_json::json!({ "provider": "gemini-cli", "model": model, "prompt": prompt }),
                inputs: vec![crate::installed_plugins::provenance::OperationInput { path: captured.input.path.clone(), digest: captured.input.digest.clone() }],
            })?;
            Ok::<_, AppError>((captured, run))
        }
    }).await.map_err(|_| AppError::Other("Gemini input capture failed".into()))??;
    let events = Arc::new(events);
    events.trace_changed();
    let job_id = plugin_job::next_job_id();
    let control = plugin_job::JobControl::new();
    let registration = plugin_job::register_image_job(job_id, control.clone());
    let worker_control = control.clone();

    let attempt =
        crate::image_operation::Attempt::new(run, control.clone()).with_events(events.clone());
    crate::executor::spawn(async move {
        let job = async move {
            // tempfile: unpredictable name and 0700 on unix. A fixed,
            // sequential name in the shared system temp dir would let another
            // local user pre-plant a symlink and receive the staged source.
            let work_dir = tempfile::Builder::new()
                .prefix(&format!("tauri-explorer-nanobanana-{}-", job_id))
                .tempdir()
                .map_err(|e| AppError::Other(format!("Failed to create work dir: {}", e)))?;
            // TempDir removes itself when this future completes (drop).
            let result = run_gemini_edit(
                work_dir.path(),
                GeminiEdit {
                    source_path: &captured.snapshot_path().to_string_lossy(),
                    prompt: &prompt,
                    final_output_path: &final_output_path,
                    api_key: &api_key,
                    model: &model,
                    run: &attempt.run,
                },
                &worker_control,
            )
            .await;
            crate::executor::spawn_blocking(move || attempt.settle())
                .await
                .map_err(|_| AppError::Other("Image attempt settlement worker failed".into()))?;
            result
        };
        plugin_job::run_registered_and_emit_detailed(
            &*events,
            "nano-banana",
            job_id,
            control,
            registration,
            job,
        )
        .await;
    });

    Ok(job_id)
}

async fn run_gemini_edit(
    work_dir: &Path,
    request: GeminiEdit<'_>,
    control: &plugin_job::JobControl,
) -> Result<plugin_job::JobOutput, AppError> {
    let GeminiEdit {
        source_path,
        prompt,
        final_output_path,
        api_key,
        model,
        run,
    } = request;
    control.check()?;
    // Stage the source under a neutral name: the slash-command string is
    // re-parsed by gemini, so the (attacker-influenceable) original filename
    // must never appear in it.
    std::fs::create_dir_all(work_dir)
        .map_err(|e| AppError::Other(format!("Failed to create work dir: {}", e)))?;
    let staged_source = work_dir.join(format!("source.{}", sanitized_ext(Path::new(source_path))));
    std::fs::copy(source_path, &staged_source)
        .map_err(|e| AppError::Other(format!("Failed to stage source image: {}", e)))?;

    // No --output flag: nanobanana ≥1.0.10 rejects it as an invalid option
    // (the whole /edit errors out) and always writes to ./nanobanana-output/.
    let edit_command = format!(
        "/edit {} {}",
        shell_quote(&staged_source.to_string_lossy()),
        shell_quote(prompt),
    );

    log::info!(
        "Starting Nano Banana (model={}): gemini --allowed-tools edit_image \"{}\"",
        model,
        edit_command,
    );

    // Snapshot the launch time so the fallback scan below can't pick up a
    // stale file that existed before this job ran.
    let started_at = std::time::SystemTime::now();

    // Only the image-edit tool may run unattended — never `--yolo`, which
    // would auto-approve *any* tool call a prompt-injected model makes.
    let mut command = tokio::process::Command::new("gemini");
    command
        .arg("--allowed-tools")
        .arg("edit_image")
        .arg(&edit_command)
        .current_dir(work_dir)
        .env("GEMINI_API_KEY", api_key)
        .env("NANOBANANA_MODEL", model)
        .kill_on_drop(true);
    let stdout_path = work_dir.join("gemini.stdout");
    let stderr_path = work_dir.join("gemini.stderr");
    let stdout = std::fs::File::create(&stdout_path)
        .map_err(|e| AppError::Other(format!("Failed to create gemini stdout: {e}")))?;
    let stderr = std::fs::File::create(&stderr_path)
        .map_err(|e| AppError::Other(format!("Failed to create gemini stderr: {e}")))?;
    command.stdout(stdout).stderr(stderr);
    let mut child = command.spawn().map_err(|e| {
        AppError::Other(format!(
            "Failed to start gemini CLI (is it installed?): {}",
            e
        ))
    })?;
    let status = wait_for_child(&mut child, control).await?;
    let stdout = read_tail_bytes(&stdout_path, MAX_CLI_OUTPUT_SCAN_BYTES);
    let stderr = read_tail_bytes(&stderr_path, MAX_CLI_OUTPUT_SCAN_BYTES);

    if !status.success() {
        return Err(AppError::Other(format_gemini_exit_error(
            status,
            &stderr,
            &stdout,
            &Redactor::for_current_user(),
            Some(api_key),
        )));
    }

    // The tool writes to <work_dir>/nanobanana-output/<derived name>; take
    // the newest file created after this job started.
    let nb_output_dir = work_dir.join("nanobanana-output");
    let produced = if nb_output_dir.exists() {
        find_newest_file(&nb_output_dir, started_at)?
    } else {
        None
    };
    let produced = produced.ok_or_else(|| {
        AppError::Other(format!(
            "gemini produced no output file in {}",
            nb_output_dir.to_string_lossy()
        ))
    })?;

    // Move the result to the user's requested destination (copy+remove:
    // the work dir usually lives on a different filesystem, where a plain
    // rename fails with EXDEV).
    control.check()?;
    let mut staging = plugin_job::StagedOutput::new(final_output_path)?;
    let mut produced_file = std::fs::File::open(&produced)
        .map_err(|e| AppError::Other(format!("Failed to open generated output: {e}")))?;
    std::io::copy(&mut produced_file, staging.file_mut())
        .map_err(|e| AppError::Other(format!("Failed to stage generated output: {e}")))?;
    let output = staging.commit_traced(run, final_output_path, control)?;

    Ok(output)
}

/// Find the newest file in `dir` that was modified after `newer_than`.
fn find_newest_file(
    dir: &PathBuf,
    newer_than: std::time::SystemTime,
) -> Result<Option<PathBuf>, AppError> {
    let mut newest: Option<(PathBuf, std::time::SystemTime)> = None;

    for entry in std::fs::read_dir(dir)
        .map_err(|e| AppError::Other(format!("Failed to read output directory: {}", e)))?
    {
        let entry = entry.map_err(|e| AppError::Other(e.to_string()))?;
        let metadata = entry
            .metadata()
            .map_err(|e| AppError::Other(e.to_string()))?;
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata
            .modified()
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        if modified < newer_than {
            // Pre-existing file from an earlier job; not our output
            continue;
        }
        match &newest {
            Some((_, prev_time)) if modified > *prev_time => {
                newest = Some((entry.path(), modified));
            }
            None => {
                newest = Some((entry.path(), modified));
            }
            _ => {}
        }
    }

    Ok(newest.map(|(path, _)| path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Naive re-parse of a single-quoted shell token stream, mirroring how
    /// gemini tokenizes the slash-command. Returns the recovered tokens.
    fn untokenize(s: &str) -> Vec<String> {
        let mut tokens = Vec::new();
        let mut cur = String::new();
        let mut chars = s.chars().peekable();
        let mut in_quote = false;
        let mut in_token = false;
        while let Some(c) = chars.next() {
            match c {
                '\'' => {
                    in_quote = !in_quote;
                    in_token = true;
                }
                '\\' if !in_quote => {
                    if let Some(&next) = chars.peek() {
                        cur.push(next);
                        chars.next();
                        in_token = true;
                    }
                }
                ' ' if !in_quote => {
                    if in_token || !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                }
                _ => {
                    cur.push(c);
                    in_token = true;
                }
            }
        }
        if in_token || !cur.is_empty() {
            tokens.push(cur);
        }
        tokens
    }

    #[test]
    fn shell_quote_round_trips_hostile_strings() {
        let hostile = [
            "simple",
            "with space",
            "x'; rm -rf ~'.png",
            "'--yolo",
            "--output /etc/passwd",
            "a'b'c",
            "''",
            "back\\slash",
            "new\nline",
        ];
        for s in hostile {
            let quoted = shell_quote(s);
            let tokens = untokenize(&quoted);
            assert_eq!(tokens, vec![s.to_string()], "quoting broke for {s:?}");
        }
    }

    #[test]
    fn hostile_filename_never_reaches_the_command_string() {
        // The command embeds only staged names (source.<ext>/output.<ext>);
        // the extension is the sole survivor of the original filename and is
        // reduced to ascii-alphanumeric.
        assert_eq!(sanitized_ext(Path::new("evil' --yolo x.p'ng")), "png");
        assert_eq!(sanitized_ext(Path::new("photo.JPEG")), "jpeg");
        assert_eq!(sanitized_ext(Path::new("noext")), "png");
        assert_eq!(sanitized_ext(Path::new("dots...")), "png");
        assert_eq!(sanitized_ext(Path::new("x.-'-")), "png");
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn cancellation_kills_and_reaps_owned_cli_before_it_can_finish() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("late-marker");
        let control = plugin_job::JobControl::new();
        let child_marker = marker.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (result, pid) = runtime.block_on(async move {
            #[cfg(unix)]
            let mut command = tokio::process::Command::new("sh");
            #[cfg(unix)]
            command
                .args(["-c", "sleep 1; printf late > \"$MARKER\""])
                .env("MARKER", &child_marker)
                .kill_on_drop(true);
            #[cfg(windows)]
            let mut command = {
                let mut command = tokio::process::Command::new("cmd.exe");
                let command_line = format!(
                    "ping -n 30 127.0.0.1 >NUL & echo late>\"{}\"",
                    child_marker.display()
                );
                command
                    .args(["/D", "/C"])
                    .arg(command_line)
                    .kill_on_drop(true);
                command
            };
            let mut child = command.spawn().unwrap();
            let pid = child.id().unwrap();
            assert!(control.cancel(), "new child accepts cancellation");
            let result = wait_for_child(&mut child, &control).await;
            assert!(
                child.try_wait().unwrap().is_some(),
                "cancelled CLI was not waited"
            );
            (result, pid)
        });
        assert!(result.unwrap_err().to_string().contains("cancelled"));
        assert!(!marker.exists(), "cancelled CLI wrote late output");
        #[cfg(windows)]
        let _ = pid;
        #[cfg(unix)]
        let pid = pid as libc::pid_t;
        #[cfg(unix)]
        let probe = unsafe { libc::kill(pid, 0) };
        #[cfg(unix)]
        assert_eq!(
            (probe, std::io::Error::last_os_error().raw_os_error()),
            (-1, Some(libc::ESRCH)),
            "cancelled CLI {pid} was not reaped"
        );
    }

    #[test]
    fn redact_cli_stderr_strips_secrets_tokens_and_paths_while_keeping_useful_text() {
        struct Case {
            name: &'static str,
            input: &'static [u8],
            must_contain: &'static [&'static str],
            must_not_contain: &'static [&'static str],
        }

        let cases = [
            Case {
                name: "plain_useful_error_preserved",
                input: b"Error: 429 RESOURCE_EXHAUSTED: Quota exceeded for model gemini-2.5-flash",
                must_contain: &["429 RESOURCE_EXHAUSTED", "Quota exceeded", "gemini-2.5-flash"],
                must_not_contain: &["[REDACTED]", "[path]"],
            },
            Case {
                name: "google_api_key_inline",
                input: b"Request failed with key AIzaSyD-1234567890abcdefGHIJKLMNO (403 Forbidden)",
                must_contain: &["403 Forbidden", "[REDACTED]"],
                must_not_contain: &["AIzaSyD-1234567890abcdefGHIJKLMNO"],
            },
            Case {
                name: "query_param_key_and_token",
                input: b"GET https://generativelanguage.googleapis.com/v1beta/models?key=super_secret_val&token=tok_999 failed: 401",
                must_contain: &[
                    "https://generativelanguage.googleapis.com/v1beta/models",
                    "key=[REDACTED]",
                    "token=[REDACTED]",
                    "401",
                ],
                must_not_contain: &["super_secret_val", "tok_999"],
            },
            Case {
                name: "bearer_and_authorization_header",
                input: b"Authorization: Bearer ya29.a0AfH6SMBxSecretToken12345 rejected\nBearer another_tok_xyz",
                must_contain: &["Authorization:", "rejected", "[REDACTED]"],
                must_not_contain: &["ya29.a0AfH6SMBxSecretToken12345", "another_tok_xyz"],
            },
            Case {
                name: "env_and_header_api_keys",
                input: b"GEMINI_API_KEY=my-gemini-secret x-goog-api-key: hdr-secret-val api_key=foo123",
                must_contain: &["GEMINI_API_KEY=[REDACTED]", "x-goog-api-key:[REDACTED]", "api_key=[REDACTED]"],
                must_not_contain: &["my-gemini-secret", "hdr-secret-val", "foo123"],
            },
            Case {
                name: "json_and_jwt_and_sk_and_github_tokens",
                input: br#"{"error":"denied","apiKey":"json-key-777"} sk-proj-abcdef0123456789ABCDEF ghp_0123456789abcdef0123456789 eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signaturepart1234"#,
                must_contain: &[r#""error":"denied""#, r#""apiKey":"[REDACTED]""#],
                must_not_contain: &[
                    "json-key-777",
                    "sk-proj-abcdef0123456789ABCDEF",
                    "ghp_0123456789abcdef0123456789",
                    "eyJhbGciOiJIUzI1NiJ9",
                    "signaturepart1234",
                ],
            },
            Case {
                name: "linux_macos_windows_home_and_temp_paths",
                input: br"ENOENT open '/home/alice/.gemini/oauth_creds.json' and /Users/bob/Pictures/private.png and C:\Users\Carol\.gemini\key.json and C:/Users/Dan/photo.png and /tmp/tauri-explorer-nanobanana-1-xyz/source.png",
                must_contain: &["ENOENT", "[path]"],
                must_not_contain: &[
                    "alice",
                    "oauth_creds.json",
                    "bob",
                    "private.png",
                    "Carol",
                    "key.json",
                    "Dan",
                    "photo.png",
                    "tauri-explorer-nanobanana",
                ],
            },
            Case {
                name: "file_url_and_tilde_path",
                input: b"Failed to load file:///home/alice/secret.png from ~/.gemini/settings.json",
                must_contain: &["Failed to load", "[path]"],
                must_not_contain: &["alice", "secret.png", "settings.json"],
            },
            Case {
                name: "ansi_escapes_and_multiline_noise",
                input: b"\x1b[31mError:\x1b[0m   invalid\r\n\trequest\x00body  ",
                must_contain: &["Error: invalid request body"],
                must_not_contain: &["\x1b", "\n", "\r", "\0"],
            },
            Case {
                name: "non_utf8_bytes_with_secrets_and_home_path",
                input: b"bad \xff\xfe bytes key=leaked_non_utf8_key Bearer tok_non_utf8 /home/alice/secret.png done",
                must_contain: &["bad", "bytes", "key=[REDACTED]", "Bearer [REDACTED]", "[path]", "done"],
                must_not_contain: &["leaked_non_utf8_key", "tok_non_utf8", "alice", "secret.png"],
            },
            Case {
                name: "whitespace_only_becomes_empty",
                input: b"  \n\t\r\n  ",
                must_contain: &[""],
                must_not_contain: &["[REDACTED]"],
            },
        ];

        for case in cases {
            let actual = redact_cli_stderr(case.input);
            if case.name == "whitespace_only_becomes_empty" {
                assert!(actual.is_empty(), "{}: got {actual:?}", case.name);
                continue;
            }
            for expected in case.must_contain {
                assert!(
                    actual.contains(expected),
                    "{}: expected {expected:?} in {actual:?}",
                    case.name
                );
            }
            for forbidden in case.must_not_contain {
                assert!(
                    !actual.contains(forbidden),
                    "{}: forbidden {forbidden:?} leaked in {actual:?}",
                    case.name
                );
            }
        }
    }

    #[test]
    fn redact_cli_stderr_keeps_the_tail_of_very_long_output_without_leaking_secrets() {
        // The CLI prints its real failure last: a long log precedes it, a
        // secret straddles the scan window's start and another sits near the end.
        let mut raw = Vec::new();
        raw.extend_from_slice(b"Starting gemini ");
        raw.extend(std::iter::repeat_n(b'a', MAX_CLI_OUTPUT_SCAN_BYTES + 4096));
        raw.extend_from_slice(b" log line ");
        raw.extend(std::iter::repeat_n(b'b', 360));
        raw.extend_from_slice(b" Bearer tail_secret_token_999999 ");
        raw.extend_from_slice(b"Error: quota exceeded for model gemini-3-pro-image");

        let redacted = redact_cli_stderr(&raw);
        assert!(
            redacted.starts_with("..."),
            "long stderr should start with ellipsis: {redacted:?}"
        );
        assert!(
            redacted.chars().count() <= MAX_CLI_ERROR_CHARS + 3,
            "redacted length {} exceeded cap",
            redacted.chars().count()
        );
        assert!(
            redacted.ends_with("Error: quota exceeded for model gemini-3-pro-image"),
            "the final error line must survive: {redacted:?}"
        );
        assert!(!redacted.contains("tail_secret_token"));
        assert!(!redacted.contains("Starting gemini"));
    }

    #[test]
    fn redact_cli_stderr_drops_a_secret_split_at_the_scan_window_start() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"x ");
        raw.extend(std::iter::repeat_n(b'a', 64));
        // The window starts inside this token, so its visible part is a
        // fragment no pattern recognises.
        raw.extend_from_slice(b"SPLITSECRET0123456789 ");
        raw.extend(std::iter::repeat_n(b'c', MAX_CLI_OUTPUT_SCAN_BYTES - 32));
        raw.extend_from_slice(b" done");
        let redacted = redact_cli_stderr(&raw);
        assert!(!redacted.contains("0123456789"), "{redacted:?}");
        assert!(redacted.ends_with("done"));
    }

    #[test]
    fn redact_cli_stderr_handles_colon_assignments_and_spaced_cli_flags() {
        let raw = b"password: hunter2hunter2 secret:abc123def token : zzz999 run --api-key sk_plain_value_42 --token=opaque77";
        let redacted = redact_cli_stderr(raw);
        for leaked in [
            "hunter2hunter2",
            "abc123def",
            "zzz999",
            "sk_plain_value_42",
            "opaque77",
        ] {
            assert!(
                !redacted.contains(leaked),
                "{leaked} leaked in {redacted:?}"
            );
        }
        assert!(redacted.contains("--api-key [REDACTED]"), "{redacted:?}");
    }

    #[test]
    fn reading_cli_output_keeps_the_last_bytes_of_a_long_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stderr.txt");
        let mut body = vec![b'a'; 100];
        body.extend_from_slice(b"END");
        std::fs::write(&path, &body).unwrap();
        let tail = read_tail_bytes(&path, 10);
        assert_eq!(tail.len(), 11, "limit + 1 bytes flag the truncation");
        assert!(tail.ends_with(b"END"));
        assert_eq!(
            read_tail_bytes(&path, 1000),
            body,
            "a short file is read whole"
        );
        assert!(read_tail_bytes(&dir.path().join("missing"), 10).is_empty());
    }

    #[test]
    fn redact_cli_output_strips_custom_home_and_explicit_api_key() {
        let redactor = Redactor::new(&["/srv/custom-user".to_string()], false);
        let raw = b"failed using opaque-custom-key-42 reading /srv/custom-user/work/pic.png";
        let redacted = redact_cli_output(raw, &redactor, Some("opaque-custom-key-42"));
        assert!(
            redacted.contains("failed using [REDACTED] reading [path]"),
            "{redacted:?}"
        );
        assert!(!redacted.contains("opaque-custom-key-42"));
        assert!(!redacted.contains("custom-user"));
        assert!(!redacted.contains("pic.png"));
    }

    // Output-filename traversal rejection is covered by plugin_job::tests.
}

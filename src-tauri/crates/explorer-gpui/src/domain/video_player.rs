//! The video player's rules, independent of the decoder and the view: a
//! port of `src/lib/domain/video-preview.ts` (keys, clicks, times, sound,
//! the unsupported message), the controls' container query
//! (`VideoPreview.svelte`), the size frames are decoded at (#665), how
//! ffmpeg describes a file, and the transport clock that keeps video on the
//! audio clock (or a monotonic one when the file is silent).

// ── Input ────────────────────────────────────────────────────────────────

/// What a key, click or control asks of the player (`VideoAction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoAction {
    /// Owned by the player but without effect (a held toggle).
    Consume,
    TogglePlay,
    /// The previous (-1) or next (+1) file.
    Sibling(i32),
    SeekBack,
    SeekForward,
    VolumeUp,
    VolumeDown,
    Start,
    End,
    Mute,
    Fullscreen,
}

/// What has keyboard focus inside the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyTarget {
    /// The player itself (`.video-preview`, the stage).
    Surface,
    /// A button: Space and Enter press it.
    Button,
    /// A slider: it owns every key.
    Range,
}

/// Seconds J and L seek.
pub const SEEK_STEP: f64 = 5.0;

/// `videoKeyAction`: GPUI key names (lowercase; Shift allowed, as
/// `event.key.toLowerCase()` makes "K" act as "k"). Control, Alt and the
/// platform key leave the key to the app.
pub fn key_action(
    key: &str,
    control: bool,
    alt: bool,
    platform: bool,
    target: KeyTarget,
    repeat: bool,
) -> Option<VideoAction> {
    if control || alt || platform || target == KeyTarget::Range {
        return None;
    }
    if target == KeyTarget::Button && matches!(key, "space" | "enter") {
        return None;
    }
    let action = match key.to_ascii_lowercase().as_str() {
        "space" | "enter" | "k" => VideoAction::TogglePlay,
        // As in every other preview (#2706); J and L seek, beside K.
        "left" => VideoAction::Sibling(-1),
        "right" => VideoAction::Sibling(1),
        "j" => VideoAction::SeekBack,
        "l" => VideoAction::SeekForward,
        "up" => VideoAction::VolumeUp,
        "down" => VideoAction::VolumeDown,
        "home" => VideoAction::Start,
        "end" => VideoAction::End,
        "m" => VideoAction::Mute,
        "f" => VideoAction::Fullscreen,
        _ => return None,
    };
    // A held toggle remains media-owned but does not repeatedly change state.
    let toggle = matches!(
        action,
        VideoAction::TogglePlay | VideoAction::Mute | VideoAction::Fullscreen
    );
    Some(if repeat && toggle {
        VideoAction::Consume
    } else {
        action
    })
}

/// What a click landed on inside the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickTarget {
    /// The picture.
    Surface,
    /// A button over it (Open externally, Download).
    Button,
    /// The loading or error message.
    Message,
}

/// `VideoClickState`: what a click on the picture finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClickState {
    pub fullscreen: bool,
    /// Playback has begun at least once since the video loaded.
    pub started: bool,
    /// The click's place in its click sequence (0 for one without a count).
    pub sequence: usize,
}

/// `videoClickAction`: docked, a click on a picture that has not played
/// enters fullscreen; once it has played, and anywhere in fullscreen, it
/// plays or pauses (#1926, #2194). A later click of a double click always
/// plays or pauses, as the double click toggles fullscreen itself. Leaving
/// stays on F, Escape, the button and a double click.
pub fn click_action(target: ClickTarget, state: ClickState) -> Option<VideoAction> {
    (target == ClickTarget::Surface).then_some(
        if state.sequence > 1 || state.fullscreen || state.started {
            VideoAction::TogglePlay
        } else {
            VideoAction::Fullscreen
        },
    )
}

/// `videoDoubleClickAction`: a double click on the picture toggles
/// fullscreen when its first click toggled playback (#2010, #2194): its two
/// clicks toggled playback twice, so playback ends as it was. A first click
/// that entered fullscreen itself keeps it.
pub fn double_click_action(
    target: ClickTarget,
    first_click: Option<VideoAction>,
) -> Option<VideoAction> {
    (target == ClickTarget::Surface && first_click == Some(VideoAction::TogglePlay))
        .then_some(VideoAction::Fullscreen)
}

// ── Time ─────────────────────────────────────────────────────────────────

/// `mediaTime`: m:ss, or h:mm:ss from an hour; 0:00 for anything unusable.
pub fn media_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "0:00".into();
    }
    let value = seconds.floor() as u64;
    let (hours, minutes, rest) = (value / 3600, value / 60 % 60, value % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{rest:02}")
    } else {
        format!("{minutes}:{rest:02}")
    }
}

/// `seekTime`: `time` clamped into the file; 0 when the length is unknown.
pub fn seek_time(time: f64, duration: f64) -> f64 {
    if !duration.is_finite() || duration <= 0.0 {
        return 0.0;
    }
    let time = if time.is_finite() { time } else { 0.0 };
    time.clamp(0.0, duration)
}

/// The time label (`.video-time`): "0:04 / 0:06".
pub fn time_label(current: f64, duration: f64) -> String {
    format!("{} / {}", media_time(current), media_time(duration))
}

// ── Failure messages ─────────────────────────────────────────────────────

/// A file the decoder could not read at all (`classifyVideoFailure`
/// "unavailable").
pub const UNAVAILABLE: &str = "Cannot load this video. It may have changed or become unavailable.";

/// What the platform's sniff found (`VideoCodecInfo`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodecInfo {
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
}

/// `unsupportedVideoMessage`: names the codec when the sniff found one.
pub fn unsupported_message(info: Option<&CodecInfo>) -> String {
    let parts: Vec<String> = info
        .map(|i| {
            [
                i.video_codec.as_ref().map(|c| format!("video: {c}")),
                i.audio_codec.as_ref().map(|c| format!("audio: {c}")),
            ]
            .into_iter()
            .flatten()
            .collect()
        })
        .unwrap_or_default();
    let detail = if parts.is_empty() {
        "Codec could not be determined.".to_string()
    } else {
        let container = info
            .and_then(|i| i.container.as_ref())
            .map(|c| format!(" ({c})"))
            .unwrap_or_default();
        format!("Codec \u{2014} {}{container}.", parts.join(", "))
    };
    format!("This video format or codec is not supported by your system. {detail}")
}

// ── Sound ────────────────────────────────────────────────────────────────

/// The player's sound as the media element holds it: mute keeps the volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeState {
    pub volume: f32,
    pub muted: bool,
}

impl Default for VolumeState {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeLevel {
    Muted,
    Low,
    High,
}

/// Unmuting from zero with no remembered audible volume lands here (#1425).
pub const DEFAULT_UNMUTE_VOLUME: f32 = 0.5;
/// One arrow key or wheel notch.
pub const VOLUME_STEP: f32 = 0.05;
const LOW_VOLUME_BELOW: f32 = 0.5;

fn clamp_volume(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Rounds to the slider's step grid, as a range input's value is.
fn on_step(value: f32) -> f32 {
    (value / VOLUME_STEP).round() * VOLUME_STEP
}

/// What is actually heard: a muted player, or one at zero volume, is silent.
pub fn audible_volume(state: VolumeState) -> f32 {
    if state.muted {
        0.0
    } else {
        clamp_volume(state.volume)
    }
}

pub fn volume_level(state: VolumeState) -> VolumeLevel {
    let audible = audible_volume(state);
    if audible <= 0.0 {
        VolumeLevel::Muted
    } else if audible < LOW_VOLUME_BELOW {
        VolumeLevel::Low
    } else {
        VolumeLevel::High
    }
}

/// The slider's value text: "Muted" or a whole percentage.
pub fn volume_text(state: VolumeState) -> String {
    let audible = audible_volume(state);
    if audible <= 0.0 {
        "Muted".into()
    } else {
        format!("{}%", (audible * 100.0).round() as i32)
    }
}

/// The last audible volume, carried forward so unmuting from zero restores it.
pub fn remember_audible(previous: f32, state: VolumeState) -> f32 {
    let audible = audible_volume(state);
    if audible > 0.0 {
        audible
    } else {
        previous
    }
}

/// Sets a volume; any audible value unmutes, as dragging a muted slider does.
pub fn set_volume_to(state: VolumeState, value: f32) -> VolumeState {
    let volume = clamp_volume(value);
    VolumeState {
        volume,
        muted: if volume > 0.0 { false } else { state.muted },
    }
}

/// Steps from the volume (on the slider's grid), so a muted player resumes
/// near its previous level.
pub fn step_volume(state: VolumeState, delta: f32) -> VolumeState {
    set_volume_to(state, on_step(clamp_volume(state.volume) + delta))
}

/// The speaker button: silence an audible player by muting (keeping its
/// volume), or make a silent one audible at its own volume, the last
/// audible one, or the default.
pub fn toggle_muted(state: VolumeState, last_audible: f32) -> VolumeState {
    if audible_volume(state) > 0.0 {
        return VolumeState {
            volume: clamp_volume(state.volume),
            muted: true,
        };
    }
    let restore = [state.volume, last_audible, DEFAULT_UNMUTE_VOLUME]
        .into_iter()
        .map(clamp_volume)
        .find(|v| *v > 0.0)
        .unwrap_or(DEFAULT_UNMUTE_VOLUME);
    VolumeState {
        volume: restore,
        muted: false,
    }
}

/// A wheel over the speaker: one step per event, up raises; a sideways-only
/// wheel does nothing.
pub fn wheel_volume_delta(delta_y: f32) -> f32 {
    if !delta_y.is_finite() || delta_y == 0.0 {
        0.0
    } else if delta_y < 0.0 {
        VOLUME_STEP
    } else {
        -VOLUME_STEP
    }
}

// ── Layout ───────────────────────────────────────────────────────────────

/// `@container (min-width: 440px)`: from this player width the transport,
/// seek bar and sound note share one row; narrower, the seek bar takes a
/// second row.
pub const ONE_ROW_MIN_WIDTH: f32 = 440.0;

pub fn controls_in_one_row(player_width: f32) -> bool {
    player_width >= ONE_ROW_MIN_WIDTH
}

/// `.video-stage { min-height: 24px }`: a minimum dock keeps a visible
/// picture (#972).
pub const STAGE_MIN_HEIGHT: f32 = 24.0;
/// `.video-stage.failed { min-height: 96px }`: room for the whole message
/// and its buttons.
pub const FAILED_STAGE_MIN_HEIGHT: f32 = 96.0;

// ── The volume popup's fade ──────────────────────────────────────────────

/// `.volume-popup { transition: opacity 120ms ease-out }`, in seconds.
pub const POPUP_FADE: f64 = 0.120;

use super::easing::ease_out;

/// The popup's opacity transition: toward open (1) or closed (0), from
/// the opacity it had when the wanted state last changed. A reversal
/// mid-way takes the share of the 120ms it undoes (CSS's reversing
/// shortening).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Fade {
    pub open: bool,
    from: f32,
    /// Media-clock seconds when it began.
    since: f64,
}

impl Fade {
    /// The transition once the popup is wanted `open` at `now`: this one
    /// carries on while it heads the same way, else a new one starts from
    /// where it stands.
    pub fn toward(self, open: bool, now: f64, reduce_motion: bool) -> Fade {
        if self.open == open {
            return self;
        }
        Fade {
            open,
            from: self.level(now, reduce_motion),
            since: now,
        }
    }

    fn target(&self) -> f32 {
        if self.open {
            1.0
        } else {
            0.0
        }
    }

    /// The opacity at `now`; reduced motion jumps (`transition: none`).
    pub fn level(&self, now: f64, reduce_motion: bool) -> f32 {
        let target = self.target();
        let span = (target - self.from).abs() as f64 * POPUP_FADE;
        let elapsed = now - self.since;
        if reduce_motion || span <= 0.0 || !elapsed.is_finite() || elapsed >= span {
            return target;
        }
        let t = (elapsed.max(0.0) / span) as f32;
        self.from + (target - self.from) * ease_out(t)
    }

    /// Whether it has arrived (nothing more to draw).
    pub fn settled(&self, now: f64, reduce_motion: bool) -> bool {
        self.level(now, reduce_motion) == self.target()
    }
}

// ── Range inputs ─────────────────────────────────────────────────────────

/// A range input as WebKitGTK draws it (`RenderThemeAdwaita`, with
/// `accent-color` filling the track up to the thumb): in CSS pixels and
/// sRGB with alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeLook {
    pub thumb: f32,
    pub thumb_border: f32,
    pub track: f32,
    pub thumb_fill: [u8; 4],
    pub thumb_stroke: [u8; 4],
    pub track_fill: [u8; 4],
}

/// The thumb's side: a press maps along the range less half a thumb at
/// each end, where the thumb's centre can go.
pub const RANGE_THUMB: f32 = 20.0;

/// Measured from the WebView's seek bar (parity run `2026-12-10-105422`,
/// light theme at 140% and 150%) and from headless WebKit (WPE, the same
/// Adwaita painter) at 100% and 140% in both `color-scheme`s (PX2-N11): a
/// 20px thumb, white (#d2d2d2 when dark), ringed by black at 50/255 laid
/// over the page around it; a 6px track of black at 40/255 (white at
/// 30/255 when dark). Page zoom scales the thumb, not the track: `track`
/// is in CSS px at any zoom.
pub fn range_look(dark: bool) -> RangeLook {
    RangeLook {
        thumb: RANGE_THUMB,
        thumb_border: 1.0,
        track: 6.0,
        thumb_fill: if dark {
            [210, 210, 210, 255]
        } else {
            [255, 255, 255, 255]
        },
        thumb_stroke: [0, 0, 0, 50],
        track_fill: if dark {
            [255, 255, 255, 30]
        } else {
            [0, 0, 0, 40]
        },
    }
}

/// The largest side a frame is decoded at.
pub const MAX_FRAME_SIDE: u32 = 4096;

/// The size frames are decoded at for a stage of `area` device pixels
/// (#665: preview-sized, never the file's own size when the stage is
/// smaller): the picture's shape contained in the stage, never larger than
/// the picture, even sides (the scaler's chroma), at least 2x2.
pub fn frame_size(picture: (u32, u32), area: (f32, f32)) -> (u32, u32) {
    let (pw, ph) = (picture.0.max(1) as f32, picture.1.max(1) as f32);
    let (aw, ah) = (
        if area.0.is_finite() { area.0 } else { 0.0 },
        if area.1.is_finite() { area.1 } else { 0.0 },
    );
    let fit = (aw / pw).min(ah / ph).min(1.0);
    let fit = fit.min(MAX_FRAME_SIDE as f32 / pw.max(ph));
    let even = |v: f32| ((v.round() as u32) / 2 * 2).max(2);
    (even(pw * fit.max(0.0)), even(ph * fit.max(0.0)))
}

/// Whether frames decoded at `current` should be decoded again for a stage
/// that now wants `wanted`: a change of more than a tenth of a side.
pub fn needs_new_size(current: (u32, u32), wanted: (u32, u32)) -> bool {
    let off = |a: u32, b: u32| (a as f32 - b as f32).abs() > (a.max(b) as f32) * 0.1;
    off(current.0, wanted.0) || off(current.1, wanted.1)
}

// ── What ffmpeg says about a file ────────────────────────────────────────

/// A file's playable streams as `ffmpeg -i` describes them.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    /// Seconds; 0 when unknown.
    pub duration: f64,
    pub video: Option<VideoStream>,
    /// Whether it has an audio stream.
    pub audio: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoStream {
    /// Display size: the sample aspect ratio and a quarter-turn rotation
    /// applied, as ffmpeg's scaler and autorotation output it.
    pub width: u32,
    pub height: u32,
    /// Frames a second (`tbr`, else `fps`), at most [`MAX_FPS`].
    pub fps: f64,
}

/// Frames are decoded at most this often.
pub const MAX_FPS: f64 = 60.0;
/// The rate used when ffmpeg names none.
pub const DEFAULT_FPS: f64 = 30.0;

/// Reads `ffmpeg -hide_banner -i FILE`'s stderr: the first input's
/// duration, its first video stream (attached pictures, which are cover
/// art, are not video) and whether it has audio. `None` when it names no
/// input (an unreadable or invalid file).
pub fn parse_probe(stderr: &str) -> Option<Probe> {
    let mut lines = stderr.lines().peekable();
    // Only the first input.
    while lines
        .peek()
        .is_some_and(|l| !l.trim_start().starts_with("Input #0"))
    {
        lines.next();
    }
    lines.next()?;
    let mut probe = Probe {
        duration: 0.0,
        video: None,
        audio: false,
    };
    let mut rotation: Option<f64> = None;
    let mut in_video = false;
    for line in lines {
        let t = line.trim();
        if t.starts_with("Input #") || t.starts_with("Output #") {
            break;
        }
        if let Some(rest) = t.strip_prefix("Duration:") {
            probe.duration = rest
                .split(',')
                .next()
                .and_then(|d| parse_clock(d.trim()))
                .unwrap_or(0.0);
        } else if t.starts_with("Stream #") {
            in_video = false;
            if let Some(rest) = t.split_once(": Video:").map(|(_, r)| r) {
                if probe.video.is_none() && !t.contains("(attached pic)") {
                    probe.video = parse_video(rest);
                    in_video = probe.video.is_some();
                }
            } else if t.contains(": Audio:") {
                probe.audio = true;
            }
        } else if in_video && rotation.is_none() {
            rotation = parse_rotation(t);
        }
    }
    if let (Some(video), Some(r)) = (probe.video.as_mut(), rotation) {
        if ((r.abs() / 90.0).round() as i64) % 2 == 1 {
            std::mem::swap(&mut video.width, &mut video.height);
        }
    }
    Some(probe)
}

/// "00:01:02.50" as seconds.
fn parse_clock(text: &str) -> Option<f64> {
    let mut parts = text.split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    let value =
        h.parse::<f64>().ok()? * 3600.0 + m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

/// "vp8, yuv420p(tv, progressive), 320x180, SAR 1:1 DAR 16:9, 10 fps, 10
/// tbr, 1k tbn". Commas inside parentheses do not split.
fn parse_video(rest: &str) -> Option<VideoStream> {
    let mut fields = Vec::new();
    let (mut depth, mut start) = (0i32, 0usize);
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                fields.push(rest[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    fields.push(rest[start..].trim());
    let (mut size, mut dar, mut tbr, mut fps) = (None, None, None, None);
    for field in fields {
        let mut words = field.split_whitespace();
        let first = words.next().unwrap_or_default();
        if size.is_none() {
            if let Some((w, h)) = first.split_once('x') {
                if let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) {
                    if w > 0 && h > 0 {
                        size = Some((w, h));
                        // "320x180 [SAR 1:1 DAR 16:9]" or ", SAR 1:1 DAR 16:9".
                        dar = parse_dar(field);
                        continue;
                    }
                }
            }
        }
        if field.starts_with("SAR ") {
            dar = dar.or_else(|| parse_dar(field));
        } else if field.ends_with(" tbr") {
            tbr = parse_rate(first);
        } else if field.ends_with(" fps") {
            fps = parse_rate(first);
        }
    }
    let (w, h) = size?;
    // The display width for non-square samples, as the scaler shows it.
    let width = match dar {
        Some(ratio) if ratio > 0.0 => ((h as f64 * ratio).round() as u32).max(1),
        _ => w,
    };
    let fps = tbr
        .or(fps)
        .filter(|r| *r > 0.0)
        .unwrap_or(DEFAULT_FPS)
        .min(MAX_FPS);
    Some(VideoStream {
        width,
        height: h,
        fps,
    })
}

fn parse_dar(field: &str) -> Option<f64> {
    let after = field.split("DAR ").nth(1)?;
    let ratio = after
        .split(|c: char| c == ']' || c.is_whitespace())
        .next()?;
    let (a, b) = ratio.split_once(':')?;
    let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
    (a > 0.0 && b > 0.0).then(|| a / b)
}

/// "29.97", "30", "1k" (a time base, not a rate: refused).
fn parse_rate(word: &str) -> Option<f64> {
    word.parse::<f64>().ok().filter(|r| r.is_finite())
}

/// "displaymatrix: rotation of -90.00 degrees", or an old "rotate : 90".
fn parse_rotation(line: &str) -> Option<f64> {
    if let Some(rest) = line.split("rotation of ").nth(1) {
        return rest.split_whitespace().next()?.parse().ok();
    }
    let rest = line.strip_prefix("rotate")?.trim_start();
    rest.strip_prefix(':')?.trim().parse().ok()
}

// ── The transport clock ──────────────────────────────────────────────────

/// Which clock moves the position while playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Master {
    /// The audio played since the audio stream started: video frames are
    /// shown or dropped against it.
    Audio,
    /// A monotonic clock: files without audio, or whose audio failed.
    Monotonic,
}

/// Where playback is, in media seconds. `now` is the monotonic clock in
/// seconds; `played` the seconds of audio the output has played since the
/// audio stream (re)started at `origin`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transport {
    duration: f64,
    playing: bool,
    /// The position when paused; while playing, where the master started.
    origin: f64,
    /// The monotonic reading at `origin` (monotonic master).
    anchor: f64,
    master: Master,
}

impl Transport {
    pub fn new(duration: f64) -> Self {
        Self {
            duration: if duration.is_finite() && duration > 0.0 {
                duration
            } else {
                0.0
            },
            playing: false,
            origin: 0.0,
            anchor: 0.0,
            master: Master::Monotonic,
        }
    }

    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn master(&self) -> Master {
        self.master
    }

    fn clamp(&self, t: f64) -> f64 {
        let t = t.max(0.0);
        if self.duration > 0.0 {
            t.min(self.duration)
        } else {
            t
        }
    }

    pub fn position(&self, now: f64, played: f64) -> f64 {
        if !self.playing {
            return self.origin;
        }
        let elapsed = match self.master {
            Master::Audio => played,
            Master::Monotonic => now - self.anchor,
        };
        self.clamp(self.origin + elapsed.max(0.0))
    }

    /// Starts from where it stands, on the audio clock when `audio`.
    pub fn play(&mut self, now: f64, audio: bool) {
        self.playing = true;
        self.anchor = now;
        self.master = if audio {
            Master::Audio
        } else {
            Master::Monotonic
        };
    }

    pub fn pause(&mut self, now: f64, played: f64) {
        self.origin = self.position(now, played);
        self.playing = false;
    }

    /// Moves to `time` (clamped); a playing transport restarts its master
    /// there (the caller restarts the audio, whose played time is then 0).
    pub fn seek(&mut self, time: f64, now: f64) {
        self.origin = seek_time(time, self.duration);
        self.anchor = now;
    }

    /// The audio clock stopped for good (drained, failed): the monotonic
    /// clock carries on from where it stood.
    pub fn audio_lost(&mut self, now: f64, played: f64) {
        if self.master == Master::Audio {
            self.origin = self.position(now, played);
            self.anchor = now;
            self.master = Master::Monotonic;
        }
    }

    /// Stopped at the end.
    pub fn end(&mut self) {
        self.playing = false;
        self.origin = self.duration;
    }

    pub fn at_end(&self, now: f64, played: f64) -> bool {
        self.duration > 0.0 && self.position(now, played) >= self.duration
    }
}

/// A frame is due once the clock reaches its time (within a millisecond).
pub fn due(pts: f64, position: f64) -> bool {
    pts <= position + 1e-3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> Option<VideoAction> {
        key_action(k, false, false, false, KeyTarget::Surface, false)
    }

    #[test]
    fn keys_map_like_the_webview_and_modifiers_or_sliders_pass_them_on() {
        assert_eq!(key("space"), Some(VideoAction::TogglePlay));
        assert_eq!(key("enter"), Some(VideoAction::TogglePlay));
        assert_eq!(key("k"), Some(VideoAction::TogglePlay));
        assert_eq!(key("K"), Some(VideoAction::TogglePlay));
        assert_eq!(key("left"), Some(VideoAction::Sibling(-1)), "#2706");
        assert_eq!(key("right"), Some(VideoAction::Sibling(1)));
        assert_eq!(key("j"), Some(VideoAction::SeekBack));
        assert_eq!(key("l"), Some(VideoAction::SeekForward));
        assert_eq!(key("up"), Some(VideoAction::VolumeUp));
        assert_eq!(key("down"), Some(VideoAction::VolumeDown));
        assert_eq!(key("home"), Some(VideoAction::Start));
        assert_eq!(key("end"), Some(VideoAction::End));
        assert_eq!(key("m"), Some(VideoAction::Mute));
        assert_eq!(key("f"), Some(VideoAction::Fullscreen));
        assert_eq!(key("x"), None);
        assert_eq!(
            key_action("space", true, false, false, KeyTarget::Surface, false),
            None
        );
        assert_eq!(
            key_action("m", false, false, true, KeyTarget::Surface, false),
            None
        );
        assert_eq!(
            key_action("left", false, false, false, KeyTarget::Range, false),
            None
        );
        assert_eq!(
            key_action("space", false, false, false, KeyTarget::Button, false),
            None,
            "the button presses itself"
        );
        assert_eq!(
            key_action("m", false, false, false, KeyTarget::Button, false),
            Some(VideoAction::Mute)
        );
        // A held toggle is consumed without effect; a held seek repeats.
        assert_eq!(
            key_action("space", false, false, false, KeyTarget::Surface, true),
            Some(VideoAction::Consume)
        );
        assert_eq!(
            key_action("l", false, false, false, KeyTarget::Surface, true),
            Some(VideoAction::SeekForward)
        );
    }

    /// `video-click-fullscreen.test.ts` (#1926, #2010, #2194).
    #[test]
    fn clicks_enter_fullscreen_until_played_and_toggle_play_after() {
        use ClickTarget::*;
        use VideoAction::{Fullscreen, TogglePlay};
        let docked = ClickState {
            fullscreen: false,
            started: false,
            sequence: 1,
        };
        assert_eq!(click_action(Surface, docked), Some(Fullscreen));
        let full = ClickState {
            fullscreen: true,
            ..docked
        };
        assert_eq!(click_action(Surface, full), Some(TogglePlay));
        let started = ClickState {
            started: true,
            ..docked
        };
        assert_eq!(click_action(Surface, started), Some(TogglePlay), "#2194");
        for sequence in [2, 3] {
            let later = ClickState { sequence, ..docked };
            assert_eq!(click_action(Surface, later), Some(TogglePlay));
        }
        let unnumbered = ClickState {
            sequence: 0,
            ..docked
        };
        assert_eq!(click_action(Surface, unnumbered), Some(Fullscreen));
        for state in [docked, full, started] {
            assert_eq!(click_action(Button, state), None);
            assert_eq!(click_action(Message, state), None);
        }
        assert_eq!(
            double_click_action(Surface, Some(TogglePlay)),
            Some(Fullscreen)
        );
        assert_eq!(double_click_action(Surface, Some(Fullscreen)), None);
        assert_eq!(double_click_action(Surface, None), None);
        assert_eq!(double_click_action(Button, Some(TogglePlay)), None);
        assert_eq!(double_click_action(Message, Some(TogglePlay)), None);
    }

    #[test]
    fn times_read_like_the_webview() {
        assert_eq!(media_time(0.0), "0:00");
        assert_eq!(media_time(4.9), "0:04");
        assert_eq!(media_time(65.0), "1:05");
        assert_eq!(media_time(3725.0), "1:02:05");
        assert_eq!(media_time(f64::NAN), "0:00");
        assert_eq!(media_time(-1.0), "0:00");
        assert_eq!(time_label(4.0, 6.0), "0:04 / 0:06");
        assert_eq!(seek_time(9.0, 6.0), 6.0);
        assert_eq!(seek_time(-2.0, 6.0), 0.0);
        assert_eq!(seek_time(f64::NAN, 6.0), 0.0);
        assert_eq!(seek_time(3.0, 0.0), 0.0);
        assert_eq!(seek_time(3.0, f64::INFINITY), 0.0);
    }

    #[test]
    fn the_unsupported_message_names_what_was_found() {
        assert_eq!(
            unsupported_message(None),
            "This video format or codec is not supported by your system. Codec could not be determined."
        );
        let info = CodecInfo {
            container: Some("MP4".into()),
            video_codec: Some("H.265 (HEVC)".into()),
            audio_codec: Some("AAC".into()),
        };
        assert_eq!(
            unsupported_message(Some(&info)),
            "This video format or codec is not supported by your system. Codec \u{2014} video: H.265 (HEVC), audio: AAC (MP4)."
        );
        assert!(unsupported_message(Some(&CodecInfo {
            container: Some("MP4".into()),
            ..Default::default()
        }))
        .ends_with("Codec could not be determined."));
    }

    #[test]
    fn sound_follows_the_speaker_slider_and_wheel_rules() {
        let full = VolumeState::default();
        assert_eq!(volume_level(full), VolumeLevel::High);
        assert_eq!(volume_text(full), "100%");
        let low = set_volume_to(full, 0.4);
        assert_eq!(volume_level(low), VolumeLevel::Low);
        assert_eq!(volume_text(low), "40%");
        let muted = toggle_muted(low, 1.0);
        assert_eq!(
            muted,
            VolumeState {
                volume: 0.4,
                muted: true
            }
        );
        assert_eq!(volume_text(muted), "Muted");
        assert_eq!(toggle_muted(muted, 0.9), low, "unmute keeps the volume");
        // Dragged to silence, the speaker brings back the last audible one.
        let silent = set_volume_to(low, 0.0);
        let last = remember_audible(0.4, silent);
        assert_eq!(last, 0.4);
        assert_eq!(toggle_muted(silent, last).volume, 0.4);
        assert_eq!(toggle_muted(silent, 0.0).volume, DEFAULT_UNMUTE_VOLUME);
        // Any audible value unmutes; stepping a muted player resumes near it.
        assert!(!set_volume_to(muted, 0.25).muted);
        assert!(set_volume_to(muted, 0.0).muted);
        let up = step_volume(muted, VOLUME_STEP);
        assert!((up.volume - 0.45).abs() < 1e-6 && !up.muted);
        assert_eq!(step_volume(full, VOLUME_STEP).volume, 1.0);
        assert_eq!(
            step_volume(set_volume_to(full, 0.0), -VOLUME_STEP).volume,
            0.0
        );
        assert_eq!(wheel_volume_delta(-100.0), VOLUME_STEP);
        assert_eq!(wheel_volume_delta(100.0), -VOLUME_STEP);
        assert_eq!(wheel_volume_delta(0.0), 0.0);
        assert_eq!(wheel_volume_delta(f32::NAN), 0.0);
        assert_eq!(set_volume_to(full, f32::NAN).volume, 0.0);
    }

    #[test]
    fn controls_share_a_row_from_440px() {
        assert!(!controls_in_one_row(439.0));
        assert!(controls_in_one_row(440.0));
    }

    #[test]
    fn frames_are_decoded_at_the_stage_size_never_above_the_picture() {
        // A 1920x1080 file in a 300x169 stage: preview-sized (#665).
        assert_eq!(frame_size((1920, 1080), (300.0, 169.0)), (300, 168));
        // A tall stage: width bound.
        assert_eq!(frame_size((1920, 1080), (300.0, 1000.0)), (300, 168));
        // Never upscaled.
        assert_eq!(frame_size((320, 180), (1920.0, 1080.0)), (320, 180));
        // Odd sides become even; a zero stage still decodes something.
        assert_eq!(frame_size((321, 181), (1000.0, 1000.0)), (320, 180));
        assert_eq!(frame_size((320, 180), (0.0, 0.0)), (2, 2));
        assert_eq!(frame_size((0, 0), (f32::NAN, 10.0)), (2, 2));
        // Huge pictures are capped.
        assert_eq!(frame_size((16000, 8000), (1e9, 1e9)), (4096, 2048));
        assert!(!needs_new_size((300, 168), (310, 174)));
        assert!(needs_new_size((300, 168), (1920, 1080)));
    }

    #[test]
    fn ffmpeg_descriptions_give_duration_streams_and_display_size() {
        let webm = "Input #0, matroska,webm, from 'v.webm':\n  Metadata:\n    ENCODER         : Lavf62\n  Duration: 00:00:06.00, start: 0.000000, bitrate: 6 kb/s\n  Stream #0:0: Video: vp8, yuv420p(tv, progressive), 320x180, SAR 1:1 DAR 16:9, 10 fps, 10 tbr, 1k tbn\n    Metadata:\n      DURATION        : 00:00:06.000000000\nAt least one output file must be specified\n";
        assert_eq!(
            parse_probe(webm),
            Some(Probe {
                duration: 6.0,
                video: Some(VideoStream {
                    width: 320,
                    height: 180,
                    fps: 10.0
                }),
                audio: false,
            })
        );
        let mp4 = "Input #0, mov,mp4, from 'a.mp4':\n  Duration: 01:02:03.50, start: 0.0, bitrate: 1 kb/s\n  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(progressive), 720x480 [SAR 32:27 DAR 16:9], 1000 kb/s, 29.97 fps, 29.97 tbr, 30k tbn (default)\n    Side data:\n      displaymatrix: rotation of -90.00 degrees\n  Stream #0:1[0x2](und): Audio: aac (LC), 48000 Hz, stereo, fltp, 128 kb/s (default)\n";
        let probe = parse_probe(mp4).unwrap();
        assert_eq!(probe.duration, 3723.5);
        assert!(probe.audio);
        let video = probe.video.unwrap();
        // 480 * 16/9 = 853 wide, then turned a quarter.
        assert_eq!((video.width, video.height), (480, 853));
        assert!((video.fps - 29.97).abs() < 1e-9);
        // Cover art is not a video stream; audio-only files have none.
        let cover = "Input #0, mp3, from 'a.mp3':\n  Duration: N/A, bitrate: N/A\n  Stream #0:0: Audio: mp3, 44100 Hz, stereo\n  Stream #0:1: Video: mjpeg (Baseline), yuvj420p, 500x500, 90k tbr, 90k tbn (attached pic)\n";
        assert_eq!(
            parse_probe(cover),
            Some(Probe {
                duration: 0.0,
                video: None,
                audio: true
            })
        );
        // A fast rate is capped; an unknown one defaults.
        let fast = "Input #0, x:\n  Stream #0:0: Video: h264, yuv420p, 64x64, 240 fps, 240 tbr\n";
        assert_eq!(parse_probe(fast).unwrap().video.unwrap().fps, MAX_FPS);
        let bare = "Input #0, x:\n  Stream #0:0: Video: rawvideo, 64x64\n";
        assert_eq!(parse_probe(bare).unwrap().video.unwrap().fps, DEFAULT_FPS);
        // An invalid file names no input; garbage and empty text neither.
        assert_eq!(
            parse_probe("v.webm: Invalid data found when processing input\n"),
            None
        );
        assert_eq!(parse_probe(""), None);
        assert_eq!(
            parse_probe("Input #0, x:\n  Stream #0:0: Video: h264, 0x0\n")
                .unwrap()
                .video,
            None
        );
        // Only the first input counts.
        let two = "Input #0, a:\n  Stream #0:0: Audio: aac\nInput #1, b:\n  Stream #1:0: Video: h264, 64x64\n";
        assert_eq!(parse_probe(two).unwrap().video, None);
    }

    #[test]
    fn the_transport_follows_its_master_and_falls_back_when_audio_stops() {
        let mut t = Transport::new(6.0);
        assert_eq!(t.position(10.0, 0.0), 0.0, "paused at the start");
        // Silent file: the monotonic clock moves it.
        t.play(10.0, false);
        assert_eq!(t.position(11.5, 0.0), 1.5);
        t.pause(12.0, 0.0);
        assert_eq!(t.position(50.0, 0.0), 2.0, "paused holds");
        // With audio, only played audio moves it: a stalled device stalls it.
        t.play(50.0, true);
        assert_eq!(t.master(), Master::Audio);
        assert_eq!(t.position(51.0, 0.0), 2.0);
        assert_eq!(t.position(52.0, 1.25), 3.25);
        // Audio drained early: the monotonic clock carries on.
        t.audio_lost(52.0, 1.25);
        assert_eq!(t.master(), Master::Monotonic);
        assert_eq!(t.position(53.0, 0.0), 4.25);
        // Never past the end; seeks clamp.
        assert_eq!(t.position(99.0, 0.0), 6.0);
        assert!(t.at_end(99.0, 0.0));
        t.seek(-3.0, 99.0);
        assert_eq!(t.position(99.0, 0.0), 0.0);
        t.end();
        assert!(!t.is_playing());
        assert_eq!(t.position(200.0, 0.0), 6.0);
        // Unknown lengths never clamp from above.
        let mut open = Transport::new(f64::NAN);
        open.play(0.0, false);
        assert_eq!(open.position(100.0, 0.0), 100.0);
        assert!(!open.at_end(100.0, 0.0));
        assert!(due(1.0, 1.0) && due(0.5, 1.0) && !due(1.1, 1.0));
    }

    #[test]
    fn the_popup_fades_in_and_out_over_120ms_and_reverses_from_where_it_stands() {
        let open = Fade::default().toward(true, 10.0, false);
        assert_eq!(open.level(10.0, false), 0.0, "from transparent");
        let half = open.level(10.06, false);
        assert!(half > 0.5 && half < 1.0, "{half}");
        assert_eq!(open.level(10.12, false), 1.0);
        assert!(open.settled(10.2, false) && !open.settled(10.05, false));
        // Still opening: the same transition carries on.
        assert_eq!(open.toward(true, 10.05, false), open);
        // Closing mid-way starts from where it stood and takes the share
        // of the 120ms it undoes.
        let close = open.toward(false, 10.06, false);
        assert_eq!(close.level(10.06, false), half);
        let back = half as f64 * POPUP_FADE;
        assert!(close.level(10.06 + back / 2.0, false) < half);
        assert_eq!(close.level(10.06 + back + 1e-6, false), 0.0);
        // Reduced motion: no transition.
        assert_eq!(open.level(10.0, true), 1.0);
        assert_eq!(close.level(10.06, true), 0.0);
        // A clock that runs backwards or breaks never strands it.
        assert_eq!(open.level(f64::NAN, false), 1.0);
        assert_eq!(open.level(9.0, false), 0.0);
    }

    #[test]
    fn ranges_look_like_webkitgtks() {
        let light = range_look(false);
        assert_eq!(
            (light.thumb, light.thumb_border, light.track),
            (20.0, 1.0, 6.0)
        );
        assert_eq!(light.thumb_fill, [255, 255, 255, 255], "a white thumb");
        assert_eq!(light.thumb_stroke, [0, 0, 0, 50]);
        assert_eq!(light.track_fill, [0, 0, 0, 40]);
        let dark = range_look(true);
        assert_eq!(dark.thumb_fill, [210, 210, 210, 255]);
        assert_eq!(dark.track_fill, [255, 255, 255, 30]);
    }
}

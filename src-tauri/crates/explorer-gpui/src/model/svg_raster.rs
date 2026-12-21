//! SVG rasterisation out of process (#208, scar A:185), the way desktop
//! thumbnailers treat untrusted pictures: no in-process bound on resvg's
//! work is complete (a filter's region, its intermediate layers, a nested
//! pattern or `feImage`), and a failed allocation inside it aborts the
//! process. So this same binary, started with [`MARKER`], draws one SVG
//! under hard limits set before it reads its request ([`limits`]): memory
//! (`RLIMIT_DATA` on Linux, a Job object the parent holds on Windows) and
//! CPU time, no core dump. The parent (`model::svg_worker`) kills it at
//! its deadline or when no preview wants it any more.
//!
//! The protocol is one request on stdin ([`write_request`]: the source)
//! and one response on stdout ([`read_response`]: the BGRA frame the child
//! planned, `image_budget::svg_plan`, or a refusal). Every other kind of
//! untrusted document goes through the same child under its own request
//! tag: a PDF's page sizes and pages (`model::pdf_raster`), a Markdown
//! file's math (`model::math_raster`), an HTML file's page
//! (`model::html_raster`); the child reads the tag first and
//! answers in that kind's protocol ([`child`]). The parent accepts no
//! frame past the decode budget, whatever the child says. The child
//! inherits no environment but what its loader and fonts need, reads no
//! file beside the SVG (`picture::svg_options`), and has no network code
//! path; a panic in it writes no crash report (its hook is silent).

#[cfg(any(test, feature = "test-support"))]
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use crate::domain::image_budget::{SVG_MAX_SIDE, SVG_MAX_SOURCE_BYTES};
use crate::model::{html_raster, math_raster, pdf_raster, picture};

/// The argument that starts this binary as the rasteriser.
pub const MARKER: &str = "--te-svg-raster-v2";

/// Any rasteriser marker, this version's or another's: a binary never
/// starts its GUI for one (an older shell may start a newer binary).
const MARKER_FAMILY: &str = "--te-svg-raster";

const REQUEST: &[u8; 8] = b"TESVG2\0\0";
const RESPONSE: &[u8; 8] = b"TESVGR2\0";

/// The parent's process id, which the child checks is still its parent.
pub const PARENT_ENV: &str = "TE_SVG_RASTER_PARENT";

/// The most memory the child may hold: the source, its parsed tree,
/// resvg's layers and the frame.
pub const MEMORY_LIMIT: u64 = 1 << 30;

/// The most CPU time the child may use, a backstop to the parent's
/// deadline should the parent itself be gone.
pub const CPU_SECONDS: u64 = 20;

/// The environment the child keeps: its loader's, what finds the user's
/// and the system's fonts (fontdb reads `HOME` and fontconfig's files on
/// Unix, `SYSTEMROOT` and `USERPROFILE` on Windows), and Windows's system
/// root. Nothing else is inherited.
const KEPT_ENV: &[&str] = &[
    "LD_LIBRARY_PATH",
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_DATA_DIRS",
    "FONTCONFIG_FILE",
    "FONTCONFIG_PATH",
    "SystemRoot",
    "windir",
    "USERPROFILE",
];

/// Test builds only: with this set to a scratch folder, the child
/// misbehaves as a source's `<!--te-fault:…-->` comment asks (tests).
#[cfg(any(test, feature = "test-support"))]
pub const FAULTS_ENV: &str = "TE_SVG_RASTER_TEST_FAULTS";

/// The response does not follow the protocol (garbage, a short frame, a
/// frame past the budget).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

fn malformed<E>(_: E) -> Malformed {
    Malformed
}

// ── The protocol ──────────────────────────────────────────────────────────

/// What the child is asked to draw: SVG source, at most `max_side`
/// pixels a side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub max_side: u32,
    pub source: Vec<u8>,
}

pub fn write_request(out: &mut impl Write, max_side: u32, source: &[u8]) -> io::Result<()> {
    out.write_all(REQUEST)?;
    out.write_all(&max_side.to_le_bytes())?;
    out.write_all(&(source.len() as u64).to_le_bytes())?;
    out.write_all(source)?;
    out.flush()
}

/// The request on `input`, refused past [`SVG_MAX_SOURCE_BYTES`] or with a
/// side outside 1 to [`SVG_MAX_SIDE`].
pub fn read_request(input: &mut impl Read) -> Result<Request, Malformed> {
    if &wire::tag(input)? != REQUEST {
        return Err(Malformed);
    }
    read_svg_body(input)
}

/// An SVG request after its tag.
fn read_svg_body(input: &mut impl Read) -> Result<Request, Malformed> {
    let max_side = wire::u32(input)?;
    if max_side == 0 || max_side > SVG_MAX_SIDE as u32 {
        return Err(Malformed);
    }
    let source = wire::bytes(input, SVG_MAX_SOURCE_BYTES)?;
    Ok(Request { max_side, source })
}

/// The pieces every kind's protocol is made of: little-endian numbers,
/// length-prefixed bytes refused past a cap, and BGRA frames.
pub mod wire {
    use super::{malformed, Malformed};
    use crate::domain::image_budget::RGBA;
    use explorer_platform::thumbnails::MAX_IMAGE_ALLOC_BYTES;
    use std::io::{self, Read, Write};

    pub fn tag(input: &mut impl Read) -> Result<[u8; 8], Malformed> {
        let mut tag = [0u8; 8];
        input.read_exact(&mut tag).map_err(malformed)?;
        Ok(tag)
    }

    pub fn u8(input: &mut impl Read) -> Result<u8, Malformed> {
        let mut b = [0u8; 1];
        input.read_exact(&mut b).map_err(malformed)?;
        Ok(b[0])
    }

    pub fn u32(input: &mut impl Read) -> Result<u32, Malformed> {
        let mut b = [0u8; 4];
        input.read_exact(&mut b).map_err(malformed)?;
        Ok(u32::from_le_bytes(b))
    }

    /// A finite `f32`.
    pub fn f32(input: &mut impl Read) -> Result<f32, Malformed> {
        let v = f32::from_bits(u32(input)?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(Malformed)
        }
    }

    pub fn u64(input: &mut impl Read) -> Result<u64, Malformed> {
        let mut b = [0u8; 8];
        input.read_exact(&mut b).map_err(malformed)?;
        Ok(u64::from_le_bytes(b))
    }

    /// Length-prefixed bytes, refused past `cap` before any is read.
    pub fn bytes(input: &mut impl Read, cap: u64) -> Result<Vec<u8>, Malformed> {
        let len = u64(input)?;
        if len > cap {
            return Err(Malformed);
        }
        let mut out = vec![0; len as usize];
        input.read_exact(&mut out).map_err(malformed)?;
        Ok(out)
    }

    /// Length-prefixed UTF-8, refused past `cap` bytes.
    pub fn text(input: &mut impl Read, cap: u64) -> Result<String, Malformed> {
        String::from_utf8(bytes(input, cap)?).map_err(malformed)
    }

    pub fn put_bytes(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
        out.write_all(&(bytes.len() as u64).to_le_bytes())?;
        out.write_all(bytes)
    }

    /// `text` cut to at most `cap` bytes on a character boundary.
    pub fn put_text(out: &mut impl Write, text: &str, cap: usize) -> io::Result<()> {
        let mut end = text.len().min(cap);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        put_bytes(out, &text.as_bytes()[..end])
    }

    /// A frame's size and BGRA pixels.
    pub fn put_frame(out: &mut impl Write, frame: &image::Frame) -> io::Result<()> {
        let (w, h) = frame.buffer().dimensions();
        out.write_all(&w.to_le_bytes())?;
        out.write_all(&h.to_le_bytes())?;
        out.write_all(frame.buffer().as_raw())
    }

    /// A frame of at most `side` pixels a side and within the decode
    /// budget, refused before its pixels are read otherwise.
    pub fn frame(input: &mut impl Read, side: u32) -> Result<image::Frame, Malformed> {
        let (w, h) = (u32(input)?, u32(input)?);
        let bytes = w as u64 * h as u64 * RGBA;
        if w == 0 || h == 0 || w > side || h > side || bytes > MAX_IMAGE_ALLOC_BYTES {
            return Err(Malformed);
        }
        let mut data = vec![0; bytes as usize];
        input.read_exact(&mut data).map_err(malformed)?;
        let buffer = image::RgbaImage::from_raw(w, h, data).ok_or(Malformed)?;
        Ok(image::Frame::new(buffer))
    }

    /// Nothing follows the answer.
    pub fn end(input: &mut impl Read) -> Result<(), Malformed> {
        let mut rest = [0u8; 1];
        match input.read(&mut rest) {
            Ok(0) => Ok(()),
            _ => Err(Malformed),
        }
    }
}

/// Writes `frame` (BGRA), or a refusal when `None`.
pub fn write_response(out: &mut impl Write, frame: Option<&image::Frame>) -> io::Result<()> {
    out.write_all(RESPONSE)?;
    match frame {
        Some(frame) => {
            out.write_all(&[0])?;
            wire::put_frame(out, frame)?;
        }
        None => out.write_all(&[1, 0, 0, 0, 0, 0, 0, 0, 0])?,
    }
    out.flush()
}

/// The frame a response to a request for at most `max_side` a side carries
/// (`None`: refused). Refused as malformed: any other header, a side past
/// `max_side` or a frame past the decode budget, a short frame, or bytes
/// after it.
pub fn read_response(
    input: &mut impl Read,
    max_side: u32,
) -> Result<Option<image::Frame>, Malformed> {
    if &wire::tag(input)? != RESPONSE {
        return Err(Malformed);
    }
    let frame = match wire::u8(input)? {
        0 => Some(wire::frame(input, max_side.min(SVG_MAX_SIDE as u32))?),
        1 => {
            let (w, h) = (wire::u32(input)?, wire::u32(input)?);
            if (w, h) != (0, 0) {
                return Err(Malformed);
            }
            None
        }
        _ => return Err(Malformed),
    };
    wire::end(input)?;
    Ok(frame)
}

// ── The parent's side ─────────────────────────────────────────────────────

/// How to start the rasteriser: this binary (or, in tests, the shell's
/// binary built beside them) with [`MARKER`].
#[derive(Debug, Clone)]
pub struct Helper {
    program: PathBuf,
    #[cfg(any(test, feature = "test-support"))]
    env: Vec<(OsString, OsString)>,
}

impl Helper {
    /// This running binary; `None` when its path is unknown. On Linux its
    /// `/proc` link, which still starts it after an update replaced the
    /// file it was started from.
    pub fn this_binary() -> Option<Self> {
        #[cfg(target_os = "linux")]
        if std::path::Path::new("/proc/self/exe").exists() {
            return Some(Self::at("/proc/self/exe"));
        }
        std::env::current_exe().ok().map(Self::at)
    }

    /// The shell's binary at `program`.
    pub fn at(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            #[cfg(any(test, feature = "test-support"))]
            env: Vec::new(),
        }
    }

    /// The same with `key` set in the child's environment.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Starts the child with piped stdin and stdout, its stderr discarded,
    /// confined before it runs anything of the SVG's ([`Confined`]): on
    /// Windows it starts suspended and runs only once in its Job object.
    pub fn spawn(&self) -> io::Result<Confined> {
        use explorer_platform::process_ext::NoConsole as _;
        let mut command = Command::new(&self.program);
        command
            .arg(MARKER)
            .env_clear()
            .envs(
                KEPT_ENV
                    .iter()
                    .filter_map(|key| Some((*key, std::env::var_os(key)?))),
            )
            .env(PARENT_ENV, std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .no_console();
        #[cfg(any(test, feature = "test-support"))]
        command.envs(self.env.iter().map(|(k, v)| (k, v)));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            // CREATE_NO_WINDOW | CREATE_SUSPENDED: resumed once in its job.
            command.creation_flags(0x0800_0000 | 0x0000_0004);
        }
        let mut child = command.spawn()?;
        match limits::Job::confine(&mut child) {
            Ok(job) => Ok(Confined { child, _job: job }),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(e)
            }
        }
    }
}

/// A started rasteriser and what confines it: on Windows its Job object,
/// which kills it when dropped (with the shell, too).
pub struct Confined {
    pub child: Child,
    _job: limits::Job,
}

/// Whether `status` is a child's death at a resource limit (memory, CPU
/// time): worth one more try at a smaller side. A panic (exit 101), a
/// refusal or garbage is not; the parent's own kills are not asked about.
pub fn hit_a_limit(status: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        // A failed allocation aborts; past the soft CPU limit SIGXCPU, past
        // the hard one SIGKILL.
        matches!(
            status.signal(),
            Some(libc::SIGABRT | libc::SIGXCPU | libc::SIGKILL)
        )
    }
    #[cfg(windows)]
    {
        // An abort (`__fastfail`), out of memory or commit, and the job's
        // CPU-time limit.
        matches!(
            status.code().map(|c| c as u32),
            Some(0xC000_0409 | 0xC000_0017 | 0xC000_012D | 1816)
        )
    }
}

// ── The child ─────────────────────────────────────────────────────────────

/// Runs the rasteriser when this process was started with [`MARKER`] (and
/// nothing else): call first in `main`, before anything initialises. Any
/// other rasteriser marker (another version's) exits 64 without drawing,
/// and never starts the GUI.
pub fn child_mode() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next()?;
    if !first
        .as_encoded_bytes()
        .starts_with(MARKER_FAMILY.as_bytes())
    {
        return None;
    }
    Some(if first != MARKER || args.next().is_some() {
        64
    } else {
        child()
    })
}

fn child() -> i32 {
    // A panic ends this process alone: nothing is reported or printed.
    std::panic::set_hook(Box::new(|_| {}));
    if limits::apply().is_err() {
        return 71;
    }
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    let answered = match wire::tag(&mut input) {
        Ok(tag) if &tag == REQUEST => {
            let Ok(request) = read_svg_body(&mut input) else {
                return 65;
            };
            #[cfg(any(test, feature = "test-support"))]
            fault(&request.source);
            let frame = picture::render_svg_within(&request.source, request.max_side as f32).ok();
            write_response(&mut out, frame.as_ref())
        }
        Ok(tag) if &tag == pdf_raster::INFO_REQUEST => {
            let Ok(bytes) = pdf_raster::read_info_request(&mut input) else {
                return 65;
            };
            #[cfg(any(test, feature = "test-support"))]
            fault(&bytes);
            pdf_raster::write_info(&mut out, &pdf_raster::info(&bytes))
        }
        Ok(tag) if &tag == pdf_raster::PAGE_REQUEST => {
            let Ok(request) = pdf_raster::read_page_request(&mut input) else {
                return 65;
            };
            #[cfg(any(test, feature = "test-support"))]
            fault(&request.bytes);
            let page = pdf_raster::page(&request);
            #[cfg(any(test, feature = "test-support"))]
            let page = page_fault(&request.bytes, page);
            pdf_raster::write_page(&mut out, &page)
        }
        Ok(tag) if &tag == math_raster::REQUEST => {
            let Ok(request) = math_raster::read_request(&mut input) else {
                return 65;
            };
            #[cfg(any(test, feature = "test-support"))]
            fault(request.faults().as_bytes());
            math_raster::write_response(&mut out, &math_raster::render(&request))
        }
        Ok(tag) if &tag == html_raster::REQUEST => {
            let Ok(request) = html_raster::read_request(&mut input) else {
                return 65;
            };
            #[cfg(any(test, feature = "test-support"))]
            fault(request.faults());
            html_raster::write_response(&mut out, &html_raster::render(&request))
        }
        _ => return 65,
    };
    match answered {
        Ok(()) => 0,
        Err(_) => 74,
    }
}

/// Test misbehaviours, in test builds with [`FAULTS_ENV`] set (to a
/// scratch folder) only.
#[cfg(any(test, feature = "test-support"))]
fn fault(source: &[u8]) {
    let Some(scratch) = std::env::var_os(FAULTS_ENV) else {
        return;
    };
    let after = |name: &str| {
        let marker = format!("te-fault:{name}");
        let at = source
            .windows(marker.len())
            .position(|w| w == marker.as_bytes())?;
        Some(&source[at + marker.len()..])
    };
    let hang = || loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    };
    let name_at = |rest: &[u8]| -> String {
        rest.iter()
            .take_while(|b| b.is_ascii_alphanumeric())
            .map(|&b| b as char)
            .collect()
    };
    if let Some(rest) = after("count:") {
        // Counts the children started for `<name>`, then goes on.
        let log = PathBuf::from(&scratch).join(format!("count-{}", name_at(rest)));
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .and_then(|mut f| f.write_all(b"."));
    }
    if let Some(rest) = after("slow:") {
        // Takes `<ms>` longer, then goes on.
        let ms = name_at(rest).parse().unwrap_or(0);
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    let mut out = io::stdout().lock();
    if let Some(rest) = after("hang-once:") {
        // Hangs the first time `<name>` is drawn, then draws.
        let token = PathBuf::from(scratch).join(format!("hung-{}", name_at(rest)));
        if std::fs::File::create_new(token).is_ok() {
            hang();
        }
    } else if after("hang").is_some() {
        hang();
    } else if after("panic").is_some() {
        panic!("an injected renderer panic");
    } else if after("oom").is_some() {
        let mut held = Vec::new();
        loop {
            held.push(vec![1u8; 16 << 20]);
        }
    } else if after("garbage").is_some() {
        let _ = out.write_all(&[0xAB; 64]);
        std::process::exit(0);
    } else if after("short").is_some() {
        let _ = out.write_all(RESPONSE);
        let _ = out.write_all(&[0, 64, 0, 0, 0, 64, 0, 0, 0]);
        let _ = out.write_all(&[0; 100]);
        std::process::exit(0);
    } else if after("env").is_some() {
        // Answers garbage when it inherited anything it should not have.
        let allowed = |key: &std::ffi::OsStr| {
            KEPT_ENV.iter().any(|k| key == *k)
                || key == FAULTS_ENV
                || key == PARENT_ENV
                // macOS's CoreFoundation sets it in every process it starts.
                || cfg!(target_os = "macos") && key == "__CF_USER_TEXT_ENCODING"
        };
        if std::env::vars_os().any(|(key, _)| !allowed(&key)) {
            let _ = out.write_all(&[0xAB; 64]);
            std::process::exit(0);
        }
    }
}

/// Test misbehaviours of a PDF page's answer, in test builds with
/// [`FAULTS_ENV`] set only: `te-fault:link-past-end` moves every page link
/// a thousand pages on; `te-fault:page-error-once:<name>` fails the first
/// page drawn for `<name>`.
#[cfg(any(test, feature = "test-support"))]
fn page_fault(
    bytes: &[u8],
    page: Result<pdf_raster::Page, String>,
) -> Result<pdf_raster::Page, String> {
    let Some(scratch) = std::env::var_os(FAULTS_ENV) else {
        return page;
    };
    let after = |marker: &str| {
        let at = bytes
            .windows(marker.len())
            .position(|w| w == marker.as_bytes())?;
        Some(&bytes[at + marker.len()..])
    };
    if after("te-fault:link-past-end").is_some() {
        return page.map(|mut page| {
            for link in &mut page.links {
                if let pdf_raster::LinkTarget::Page(index) = &mut link.target {
                    *index += 1000;
                }
            }
            page
        });
    }
    if let Some(rest) = after("te-fault:page-error-once:") {
        let name: String = rest
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric())
            .map(|&b| b as char)
            .collect();
        let token = PathBuf::from(scratch).join(format!("page-error-{name}"));
        if std::fs::File::create_new(token).is_ok() {
            return Err("An injected page error.".into());
        }
    }
    page
}

/// The child's hard limits. On Unix it lowers its own before it reads its
/// request; on Windows the parent starts it suspended and resumes it only
/// once it is in its Job object.
mod limits {
    /// Lowers `resource` to `soft` and `hard`, never raising either past
    /// what this process inherited (an unprivileged raise fails).
    #[cfg(unix)]
    fn lower(resource: libc::c_int, soft: u64, hard: u64) -> std::io::Result<()> {
        let mut now = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: plain syscalls on stack values.
        unsafe {
            if libc::getrlimit(resource as _, &mut now) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let hard = (hard as libc::rlim_t).min(now.rlim_max);
            let limit = libc::rlimit {
                rlim_cur: (soft as libc::rlim_t).min(hard),
                rlim_max: hard,
            };
            match libc::setrlimit(resource as _, &limit) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        }
    }

    /// Memory (Linux: `RLIMIT_DATA`, which counts the heap and anonymous
    /// mappings but not memory-mapped fonts), CPU time and no core dump,
    /// each lowered to at most ours; on Linux not dumpable and killed with
    /// the parent thread that started it. Refuses to go on when its parent
    /// (named in [`super::PARENT_ENV`]) is already gone. macOS enforces no
    /// memory rlimit: there the parent's deadline is the bound.
    #[cfg(unix)]
    pub fn apply() -> std::io::Result<()> {
        use super::{CPU_SECONDS, MEMORY_LIMIT, PARENT_ENV};
        #[cfg(target_os = "linux")]
        {
            lower(libc::RLIMIT_DATA as _, MEMORY_LIMIT, MEMORY_LIMIT)?;
            // SAFETY: plain syscalls. Not dumpable: no core, not even to a
            // pipe handler.
            unsafe {
                libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = MEMORY_LIMIT;
        lower(libc::RLIMIT_CORE as _, 0, 0)?;
        lower(libc::RLIMIT_CPU as _, CPU_SECONDS, CPU_SECONDS + 1)?;
        // Checked after the death signal is armed: a parent gone before
        // then would never send it.
        let parent: Option<libc::pid_t> =
            std::env::var(PARENT_ENV).ok().and_then(|p| p.parse().ok());
        // SAFETY: a plain syscall.
        if parent != Some(unsafe { libc::getppid() }) {
            return Err(std::io::Error::other("its parent is gone"));
        }
        Ok(())
    }

    /// Nothing for the parent to hold on Unix.
    #[cfg(unix)]
    pub struct Job;

    #[cfg(unix)]
    impl Job {
        pub fn confine(_: &mut std::process::Child) -> std::io::Result<Self> {
            Ok(Self)
        }
    }

    /// No error dialog on a crash: it dies, and the parent sees it.
    #[cfg(windows)]
    pub fn apply() -> std::io::Result<()> {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
        };
        // SAFETY: a plain Win32 call.
        unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
        Ok(())
    }

    /// The child's Job object: a memory and CPU-time limit, death without
    /// an error dialog on an unhandled exception, and death when this
    /// handle closes (the parent dropped it, or exited).
    ///
    /// `explorer_platform::process_ext`'s owned job does the same suspended
    /// start, but it is private to that crate and sets no memory or CPU
    /// limit.
    #[cfg(windows)]
    pub struct Job(windows_sys::Win32::Foundation::HANDLE);

    // SAFETY: a Job handle may be used and closed from any thread.
    #[cfg(windows)]
    unsafe impl Send for Job {}

    #[cfg(windows)]
    impl Job {
        /// Puts the suspended `child` in a new job with the limits, then
        /// resumes it: it never runs outside the job.
        pub fn confine(child: &mut std::process::Child) -> std::io::Result<Self> {
            use super::{CPU_SECONDS, MEMORY_LIMIT};
            use std::os::windows::io::AsRawHandle as _;
            use windows_sys::Win32::System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
                SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_LIMIT_PROCESS_TIME,
            };
            // SAFETY: plain Win32 calls on a zeroed, correctly sized struct;
            // the handle is owned by the returned value and closed on drop.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                let job = Self(handle);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY
                    | JOB_OBJECT_LIMIT_PROCESS_TIME
                    | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
                    | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                // In 100 ns units.
                info.BasicLimitInformation.PerProcessUserTimeLimit =
                    CPU_SECONDS as i64 * 10_000_000;
                info.ProcessMemoryLimit = MEMORY_LIMIT as usize;
                let set = SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if set == 0 || AssignProcessToJobObject(job.0, child.as_raw_handle() as _) == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                resume(child.id())?;
                Ok(job)
            }
        }
    }

    /// Resumes process `pid`'s one (suspended, primary) thread.
    #[cfg(windows)]
    fn resume(pid: u32) -> std::io::Result<()> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
        };
        use windows_sys::Win32::System::Threading::{
            OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
        };
        // SAFETY: the snapshot enumerates thread metadata; every handle
        // opened here is closed here.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(std::io::Error::last_os_error());
            }
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            // Every thread the snapshot lists for the child, not only the
            // first found; any failure is reported.
            let mut resumed_any = false;
            let mut failed = None;
            let mut found = Thread32First(snapshot, &mut entry) != 0;
            while found {
                if entry.th32OwnerProcessID == pid {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if thread.is_null() {
                        failed.get_or_insert_with(std::io::Error::last_os_error);
                    } else {
                        let resumed = ResumeThread(thread);
                        if resumed == u32::MAX {
                            failed.get_or_insert_with(std::io::Error::last_os_error);
                        } else {
                            resumed_any = true;
                        }
                        CloseHandle(thread);
                    }
                }
                found = Thread32Next(snapshot, &mut entry) != 0;
            }
            let result = match failed {
                Some(error) => Err(error),
                None if resumed_any => Ok(()),
                None => Err(std::io::Error::other("its suspended thread is gone")),
            };
            CloseHandle(snapshot);
            result
        }
    }

    #[cfg(windows)]
    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is ours and closed once.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn frame(w: u32, h: u32) -> image::Frame {
        image::Frame::new(image::RgbaImage::from_pixel(
            w,
            h,
            image::Rgba([1, 2, 3, 4]),
        ))
    }

    fn respond(frame: Option<&image::Frame>) -> Vec<u8> {
        let mut out = Vec::new();
        write_response(&mut out, frame).unwrap();
        out
    }

    #[test]
    fn a_request_carries_its_side_and_its_source_within_the_caps() {
        let mut out = Vec::new();
        write_request(&mut out, 2048, b"<svg/>").unwrap();
        assert_eq!(
            read_request(&mut Cursor::new(&out)).unwrap(),
            Request {
                max_side: 2048,
                source: b"<svg/>".to_vec()
            }
        );
        assert_eq!(
            read_request(&mut Cursor::new(&out[..24])),
            Err(Malformed),
            "short"
        );
        let head = |side: u32, len: u64| {
            let mut r = REQUEST.to_vec();
            r.extend(side.to_le_bytes());
            r.extend(len.to_le_bytes());
            r
        };
        let huge = head(1024, SVG_MAX_SOURCE_BYTES + 1);
        assert_eq!(
            read_request(&mut Cursor::new(&huge)),
            Err(Malformed),
            "past the cap"
        );
        for side in [0, SVG_MAX_SIDE as u32 + 1] {
            let mut r = head(side, 6);
            r.extend(b"<svg/>");
            assert_eq!(read_request(&mut Cursor::new(&r)), Err(Malformed), "{side}");
        }
        let mut v1 = b"TESVG1\0\0".to_vec();
        v1.extend(6u64.to_le_bytes());
        v1.extend(b"<svg/>");
        assert_eq!(
            read_request(&mut Cursor::new(&v1)),
            Err(Malformed),
            "another version"
        );
        assert_eq!(
            read_request(&mut Cursor::new(b"GET / HTTP/1.1\r\n\r\n\r\n")),
            Err(Malformed)
        );
    }

    #[test]
    fn a_response_is_its_frame_or_a_refusal_and_nothing_else() {
        let side = SVG_MAX_SIDE as u32;
        let drawn = respond(Some(&frame(3, 2)));
        let read = read_response(&mut Cursor::new(&drawn), side)
            .unwrap()
            .unwrap();
        assert_eq!(read.buffer().dimensions(), (3, 2));
        assert_eq!(&read.buffer().as_raw()[..4], &[1, 2, 3, 4]);
        assert!(read_response(&mut Cursor::new(respond(None)), side)
            .unwrap()
            .is_none());
        assert!(
            read_response(&mut Cursor::new(&drawn), 2).is_err(),
            "wider than it was asked for"
        );

        let short = &drawn[..drawn.len() - 1];
        assert!(
            read_response(&mut Cursor::new(short), side).is_err(),
            "a short frame"
        );
        let mut long = drawn.clone();
        long.push(0);
        assert!(
            read_response(&mut Cursor::new(&long), side).is_err(),
            "bytes after it"
        );
        assert!(
            read_response(&mut Cursor::new([0xAB; 64]), side).is_err(),
            "garbage"
        );
        // A frame past the budget is refused before it is read.
        let mut big = RESPONSE.to_vec();
        big.push(0);
        big.extend(8192u32.to_le_bytes());
        big.extend(8193u32.to_le_bytes());
        assert!(read_response(&mut Cursor::new(&big), side).is_err());
        let mut odd = RESPONSE.to_vec();
        odd.extend([1, 5, 0, 0, 0, 5, 0, 0, 0]);
        assert!(
            read_response(&mut Cursor::new(&odd), side).is_err(),
            "a sized refusal"
        );
    }
}

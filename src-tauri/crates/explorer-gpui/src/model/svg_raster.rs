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
//! The protocol (`model::raster_ipc`) is one request on stdin ([`Ask`] and
//! the document's bytes) and one answer on stdout. Every kind of untrusted
//! document goes through the same child: an SVG, answered with the BGRA
//! frame the child planned (`image_budget::svg_plan`) or a refusal; a PDF's
//! page sizes and pages (`model::pdf_raster`); a Markdown file's math
//! (`model::math_raster`); an HTML file's page (`model::html_raster`). The
//! parent accepts no frame past the decode budget, whatever the child says.
//! The child
//! inherits no environment but what its loader and fonts need, reads no
//! file beside the SVG (`picture::svg_options`), and has no network code
//! path; a panic in it writes no crash report (its hook is silent).

#[cfg(any(test, feature = "test-support"))]
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::domain::image_budget::{SVG_MAX_SIDE, SVG_MAX_SOURCE_BYTES};
use crate::model::raster_ipc::{self, Malformed};
use crate::model::{html_raster, math_raster, pdf_raster, picture};

/// The argument that starts this binary as the rasteriser.
pub const MARKER: &str = "--te-svg-raster-v3";

/// Any rasteriser marker, this version's or another's: a binary never
/// starts its GUI for one (an older shell may start a newer binary).
const MARKER_FAMILY: &str = "--te-svg-raster";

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

// ── The protocol ──────────────────────────────────────────────────────────

/// What the child is asked to do with the document that follows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ask {
    /// Draw an SVG at most `max_side` pixels a side.
    Svg { max_side: u32 },
    /// Read a PDF's page sizes.
    PdfInfo,
    /// Draw a page of a PDF.
    PdfPage(pdf_raster::PageRequest),
    /// Typeset formulas (no document follows).
    Math(math_raster::Request),
    /// Lay out an HTML file and draw tiles of its page.
    Html(html_raster::Request),
}

impl Ask {
    /// The longest document it may come with; `None` when it asks for
    /// something outside its kind's bounds.
    fn document_cap(&self) -> Option<u64> {
        let (in_bounds, cap) = match self {
            Ask::Svg { max_side } => (
                (1..=SVG_MAX_SIDE as u32).contains(max_side),
                SVG_MAX_SOURCE_BYTES,
            ),
            Ask::PdfInfo => (true, pdf_raster::MAX_PDF_BYTES),
            Ask::PdfPage(request) => (request.in_bounds(), pdf_raster::MAX_PDF_BYTES),
            Ask::Math(request) => (request.in_bounds(), 0),
            Ask::Html(request) => (request.in_bounds(), html_raster::MAX_SOURCE_BYTES),
        };
        in_bounds.then_some(cap)
    }
}

/// The request on `input`, refused outside its kind's bounds before its
/// document is read, and with a document past its cap.
pub fn read_ask(input: &mut dyn Read) -> Result<(Ask, Vec<u8>), Malformed> {
    let ask: Ask = raster_ipc::read_head(input)?;
    let cap = ask.document_cap().ok_or(Malformed)?;
    Ok((ask, raster_ipc::read_sized(input, cap)?))
}

/// Asks for the SVG `source` drawn at most `max_side` a side.
pub fn write_request(out: &mut dyn Write, max_side: u32, source: &[u8]) -> io::Result<()> {
    raster_ipc::write_request(out, &Ask::Svg { max_side }, source)
}

/// The frame an SVG asked for at most `max_side` a side came back as
/// (`None`: refused).
pub fn read_response(
    input: &mut dyn Read,
    max_side: u32,
) -> Result<Option<image::Frame>, Malformed> {
    let answer = raster_ipc::read_answer(input, max_side, |(): &(), frames| frames.len() == 1)?;
    Ok(answer.ok().and_then(|((), mut frames)| frames.pop()))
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
/// which kills it when dropped (with the shell, too). Dropping it kills the
/// child, if it still runs, and reaps it.
pub struct Confined {
    pub child: Child,
    _job: limits::Job,
}

impl Drop for Confined {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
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
    let Ok((ask, document)) = read_ask(&mut io::stdin().lock()) else {
        return 65;
    };
    #[cfg(any(test, feature = "test-support"))]
    match &ask {
        Ask::Math(request) => fault(request.faults().as_bytes()),
        _ => fault(&document),
    }
    let out = &mut io::stdout().lock();
    let answered = match ask {
        Ask::Svg { max_side } => {
            let frame = picture::render_svg_within(&document, max_side as f32);
            let answer = frame.map(|frame| ((), vec![frame]));
            raster_ipc::write_answer(out, answer.map_err(|_| String::new()))
        }
        Ask::PdfInfo => {
            let info = pdf_raster::info(&document);
            raster_ipc::write_answer(out, info.map(|info| (info, Vec::new())))
        }
        Ask::PdfPage(request) => {
            let page = pdf_raster::page(&request, &document);
            #[cfg(any(test, feature = "test-support"))]
            let page = page_fault(&document, page);
            raster_ipc::write_answer(out, pdf_raster::page_answer(page))
        }
        Ask::Math(request) => {
            raster_ipc::write_answer(out, math_raster::answer(math_raster::render(&request)))
        }
        Ask::Html(request) => {
            let page = html_raster::render(&request.with_source(&document));
            raster_ipc::write_answer(out, html_raster::answer(page))
        }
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
        let frame = image::Frame::new(image::RgbaImage::new(64, 64));
        let mut answer = Vec::new();
        let _ = raster_ipc::write_answer(&mut answer, Ok(((), vec![frame])));
        let _ = out.write_all(&answer[..answer.len() - 100]);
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

    /// The child's Job object, delegated to `explorer_platform::process_ext::windows_job`.
    #[cfg(windows)]
    pub struct Job(
        #[expect(dead_code, reason = "held so the job closes with the child")]
        explorer_platform::process_ext::windows_job::Job,
    );

    #[cfg(windows)]
    impl Job {
        pub fn confine(child: &mut std::process::Child) -> std::io::Result<Self> {
            use super::{CPU_SECONDS, MEMORY_LIMIT};
            use explorer_platform::process_ext::windows_job::{Job as PlatformJob, JobLimits};
            let job = PlatformJob::with_limits(JobLimits {
                memory_bytes: Some(MEMORY_LIMIT as usize),
                cpu_seconds: Some(CPU_SECONDS),
                die_on_unhandled_exception: true,
            })?;
            job.attach_and_resume(child)?;
            Ok(Self(job))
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

    fn respond(frame: Option<image::Frame>) -> Vec<u8> {
        let mut out = Vec::new();
        let answer = frame.map(|frame| ((), vec![frame])).ok_or_else(String::new);
        raster_ipc::write_answer(&mut out, answer).unwrap();
        out
    }

    #[test]
    fn a_request_carries_its_side_and_its_source_within_the_caps() {
        let read = |bytes: &[u8]| read_ask(&mut Cursor::new(bytes));
        let mut out = Vec::new();
        write_request(&mut out, 2048, b"<svg/>").unwrap();
        assert_eq!(
            read(&out).unwrap(),
            (Ask::Svg { max_side: 2048 }, b"<svg/>".to_vec())
        );
        assert_eq!(read(&out[..out.len() - 1]), Err(Malformed), "short");
        for side in [0, SVG_MAX_SIDE as u32 + 1] {
            let mut out = Vec::new();
            write_request(&mut out, side, b"<svg/>").unwrap();
            assert_eq!(read(&out), Err(Malformed), "{side}");
        }
        assert_eq!(read(b"GET / HTTP/1.1\r\n\r\n\r\n"), Err(Malformed));
    }

    /// Each kind's document is refused past its cap by its length alone.
    #[test]
    fn a_document_past_its_kinds_cap_is_refused() {
        let paint = crate::domain::html_tiles::paint(800.0, 600.0, 1.0, 1.0);
        let html = html_raster::Request {
            source: "".into(),
            paint,
            tiles: Vec::new(),
        };
        let page = pdf_raster::PageRequest {
            index: 0,
            scale: 1.0,
            max_side: 1024,
            inks: None,
        };
        let math = math_raster::Request {
            px_per_em: 16.0,
            color: [0; 4],
            formulas: Vec::new(),
        };
        for (ask, cap) in [
            (Ask::Svg { max_side: 1024 }, SVG_MAX_SOURCE_BYTES),
            (Ask::PdfInfo, pdf_raster::MAX_PDF_BYTES),
            (Ask::PdfPage(page), pdf_raster::MAX_PDF_BYTES),
            (Ask::Math(math), 0),
            (Ask::Html(html), html_raster::MAX_SOURCE_BYTES),
        ] {
            let mut out = Vec::new();
            raster_ipc::write_request(&mut out, &ask, &[]).unwrap();
            assert!(read_ask(&mut Cursor::new(&out)).is_ok(), "{ask:?}");
            let at = out.len() - 8;
            out[at..].copy_from_slice(&(cap + 1).to_le_bytes());
            let mut input = Cursor::new(out).chain(io::repeat(0));
            assert_eq!(read_ask(&mut input), Err(Malformed), "{ask:?}");
        }
    }

    #[test]
    fn a_response_is_its_frame_or_a_refusal_and_nothing_else() {
        let side = SVG_MAX_SIDE as u32;
        let read = |bytes: &[u8], side| read_response(&mut Cursor::new(bytes), side);
        let drawn = respond(Some(frame(3, 2)));
        let back = read(&drawn, side).unwrap().unwrap();
        assert_eq!(back.buffer().dimensions(), (3, 2));
        assert_eq!(&back.buffer().as_raw()[..4], &[1, 2, 3, 4]);
        assert!(read(&respond(None), side).unwrap().is_none());
        assert!(read(&drawn, 2).is_err(), "wider than it was asked for");
        assert!(
            read(&drawn[..drawn.len() - 1], side).is_err(),
            "a short frame"
        );
        let mut long = drawn.clone();
        long.push(0);
        assert!(read(&long, side).is_err(), "bytes after it");
        assert!(read(&[0xAB; 64], side).is_err(), "garbage");
        for frames in [vec![], vec![frame(1, 1), frame(1, 1)]] {
            let mut out = Vec::new();
            raster_ipc::write_answer(&mut out, Ok(((), frames))).unwrap();
            assert!(read(&out, side).is_err(), "one frame, no other count");
        }
    }
}

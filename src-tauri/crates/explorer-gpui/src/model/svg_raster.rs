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
//! planned, `image_budget::svg_plan`, or a refusal). The parent accepts no
//! frame past the decode budget, whatever the child says. The child
//! inherits no environment but what its loader and fonts need, reads no
//! file beside the SVG (`picture::svg_options`), and has no network code
//! path; a panic in it writes no crash report (its hook is silent).

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use crate::domain::image_budget::{RGBA, SVG_MAX_SIDE, SVG_MAX_SOURCE_BYTES};
use crate::model::picture;
use explorer_platform::thumbnails::MAX_IMAGE_ALLOC_BYTES;

/// The argument that starts this binary as the rasteriser.
pub const MARKER: &str = "--te-svg-raster-v1";

const REQUEST: &[u8; 8] = b"TESVG1\0\0";
const RESPONSE: &[u8; 8] = b"TESVGR1\0";

/// The most memory the child may hold: the source, its parsed tree,
/// resvg's layers and the frame.
pub const MEMORY_LIMIT: u64 = 1 << 30;

/// The most CPU time the child may use, a backstop to the parent's
/// deadline should the parent itself be gone.
pub const CPU_SECONDS: u64 = 20;

/// The environment the child keeps: its loader's, what finds the user's
/// and the system's fonts (fontdb reads `HOME` and fontconfig's files),
/// and Windows's system root. Nothing else is inherited.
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
];

/// Debug builds only: with this set to a scratch folder, the child
/// misbehaves as a source's `<!--te-fault:…-->` comment asks (tests).
pub const FAULTS_ENV: &str = "TE_SVG_RASTER_TEST_FAULTS";

/// The response does not follow the protocol (garbage, a short frame, a
/// frame past the budget).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

fn malformed<E>(_: E) -> Malformed {
    Malformed
}

// ── The protocol ──────────────────────────────────────────────────────────

pub fn write_request(out: &mut impl Write, source: &[u8]) -> io::Result<()> {
    out.write_all(REQUEST)?;
    out.write_all(&(source.len() as u64).to_le_bytes())?;
    out.write_all(source)?;
    out.flush()
}

/// The source a request carries, refused past [`SVG_MAX_SOURCE_BYTES`].
pub fn read_request(input: &mut impl Read) -> Result<Vec<u8>, Malformed> {
    let mut head = [0u8; 16];
    input.read_exact(&mut head).map_err(malformed)?;
    if &head[..8] != REQUEST {
        return Err(Malformed);
    }
    let len = u64::from_le_bytes(head[8..].try_into().map_err(malformed)?);
    if len > SVG_MAX_SOURCE_BYTES {
        return Err(Malformed);
    }
    let mut source = vec![0; len as usize];
    input.read_exact(&mut source).map_err(malformed)?;
    Ok(source)
}

/// Writes `frame` (BGRA), or a refusal when `None`.
pub fn write_response(out: &mut impl Write, frame: Option<&image::Frame>) -> io::Result<()> {
    out.write_all(RESPONSE)?;
    match frame {
        Some(frame) => {
            let (w, h) = frame.buffer().dimensions();
            out.write_all(&[0])?;
            out.write_all(&w.to_le_bytes())?;
            out.write_all(&h.to_le_bytes())?;
            out.write_all(frame.buffer().as_raw())?;
        }
        None => out.write_all(&[1, 0, 0, 0, 0, 0, 0, 0, 0])?,
    }
    out.flush()
}

/// The frame a response carries (`None`: refused). Refused as malformed:
/// any other header, a size past [`SVG_MAX_SIDE`] or the decode budget, a
/// short frame, or bytes after it.
pub fn read_response(input: &mut impl Read) -> Result<Option<image::Frame>, Malformed> {
    let mut head = [0u8; 17];
    input.read_exact(&mut head).map_err(malformed)?;
    if &head[..8] != RESPONSE {
        return Err(Malformed);
    }
    let w = u32::from_le_bytes(head[9..13].try_into().map_err(malformed)?);
    let h = u32::from_le_bytes(head[13..17].try_into().map_err(malformed)?);
    let frame = match head[8] {
        1 if (w, h) == (0, 0) => None,
        0 => {
            let side = SVG_MAX_SIDE as u32;
            let bytes = w as u64 * h as u64 * RGBA;
            if w == 0 || h == 0 || w > side || h > side || bytes > MAX_IMAGE_ALLOC_BYTES {
                return Err(Malformed);
            }
            let mut data = vec![0; bytes as usize];
            input.read_exact(&mut data).map_err(malformed)?;
            let buffer = image::RgbaImage::from_raw(w, h, data).ok_or(Malformed)?;
            Some(image::Frame::new(buffer))
        }
        _ => return Err(Malformed),
    };
    let mut rest = [0u8; 1];
    match input.read(&mut rest) {
        Ok(0) => Ok(frame),
        _ => Err(Malformed),
    }
}

// ── The parent's side ─────────────────────────────────────────────────────

/// How to start the rasteriser: this binary (or, in tests, the shell's
/// binary built beside them) with [`MARKER`].
#[derive(Debug, Clone)]
pub struct Helper {
    program: PathBuf,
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
            env: Vec::new(),
        }
    }

    /// The same with `key` set in the child's environment.
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Starts the child with piped stdin and stdout, its stderr discarded,
    /// confined before it is sent anything ([`Confined`]).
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
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .no_console();
        let mut child = command.spawn()?;
        match limits::Job::hold(&child) {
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

/// Sends `source` to `child` and reads its answer; the pipes close when
/// this returns. Blocks until the child answers or dies (the caller kills
/// it at its deadline).
pub fn exchange(child: &mut Child, source: &[u8]) -> Result<Option<image::Frame>, Malformed> {
    let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(Malformed);
    };
    // A child that dies before reading it all closes the pipe: its exit
    // status decides.
    let _ = write_request(&mut stdin, source);
    drop(stdin);
    read_response(&mut io::BufReader::new(&mut stdout))
}

// ── The child ─────────────────────────────────────────────────────────────

/// Runs the rasteriser when this process was started with [`MARKER`] (and
/// nothing else): call first in `main`, before anything initialises.
pub fn child_mode() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != MARKER {
        return None;
    }
    Some(if args.next().is_some() { 64 } else { child() })
}

fn child() -> i32 {
    // A panic ends this process alone: nothing is reported or printed.
    std::panic::set_hook(Box::new(|_| {}));
    if limits::apply().is_err() {
        return 71;
    }
    let source = match read_request(&mut io::stdin().lock()) {
        Ok(source) => source,
        Err(Malformed) => return 65,
    };
    // The parent confines the child before it sends the request.
    if !limits::confined() {
        return 71;
    }
    #[cfg(debug_assertions)]
    fault(&source);
    let frame = picture::render_svg(&source).ok();
    match write_response(&mut io::stdout().lock(), frame.as_ref()) {
        Ok(()) => 0,
        Err(_) => 74,
    }
}

/// Test misbehaviours, in debug builds with [`FAULTS_ENV`] set (to a
/// scratch folder) only.
#[cfg(debug_assertions)]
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
    let mut out = io::stdout().lock();
    if let Some(rest) = after("hang-once:") {
        // Hangs the first time `<name>` is drawn, then draws.
        let name: String = rest
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric())
            .map(|&b| b as char)
            .collect();
        let token = PathBuf::from(scratch).join(format!("hung-{name}"));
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
        let allowed =
            |key: &std::ffi::OsStr| KEPT_ENV.iter().any(|k| key == *k) || key == FAULTS_ENV;
        if std::env::vars_os().any(|(key, _)| !allowed(&key)) {
            let _ = out.write_all(&[0xAB; 64]);
            std::process::exit(0);
        }
    }
}

/// The child's hard limits. On Unix it sets them on itself before it
/// reads its request; on Windows the parent puts it in a Job object
/// before it sends one, and the child checks that it is in one.
mod limits {
    #[cfg(unix)]
    fn set(resource: libc::c_int, soft: u64, hard: u64) -> std::io::Result<()> {
        let limit = libc::rlimit {
            rlim_cur: soft as libc::rlim_t,
            rlim_max: hard as libc::rlim_t,
        };
        // SAFETY: a plain syscall on a stack value.
        match unsafe { libc::setrlimit(resource as _, &limit) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    }

    /// Memory (Linux: `RLIMIT_DATA`, which counts the heap and anonymous
    /// mappings but not memory-mapped fonts), CPU time, no core dump, and
    /// (Linux) death with the parent thread that started it. macOS
    /// enforces no memory rlimit: there the parent's deadline is the bound.
    #[cfg(unix)]
    pub fn apply() -> std::io::Result<()> {
        use super::{CPU_SECONDS, MEMORY_LIMIT};
        #[cfg(target_os = "linux")]
        {
            set(libc::RLIMIT_DATA as _, MEMORY_LIMIT, MEMORY_LIMIT)?;
            // SAFETY: plain syscalls. Not dumpable: no core, not even to a
            // pipe handler.
            unsafe {
                libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = MEMORY_LIMIT;
        set(libc::RLIMIT_CORE as _, 0, 0)?;
        set(libc::RLIMIT_CPU as _, CPU_SECONDS, CPU_SECONDS + 1)
    }

    #[cfg(unix)]
    pub fn confined() -> bool {
        true
    }

    /// Nothing for the parent to hold on Unix.
    #[cfg(unix)]
    pub struct Job;

    #[cfg(unix)]
    impl Job {
        pub fn hold(_: &std::process::Child) -> std::io::Result<Self> {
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

    /// Whether this process runs in a Job object (the parent's).
    #[cfg(windows)]
    pub fn confined() -> bool {
        use windows_sys::Win32::System::JobObjects::IsProcessInJob;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut inside = 0;
        // SAFETY: a plain Win32 call writing one BOOL.
        let ok = unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &mut inside) };
        ok != 0 && inside != 0
    }

    /// The child's Job object: a memory and CPU-time limit, death without
    /// an error dialog on an unhandled exception, and death when this
    /// handle closes (the parent dropped it, or exited).
    #[cfg(windows)]
    pub struct Job(windows_sys::Win32::Foundation::HANDLE);

    // SAFETY: a Job handle may be used and closed from any thread.
    #[cfg(windows)]
    unsafe impl Send for Job {}

    #[cfg(windows)]
    impl Job {
        pub fn hold(child: &std::process::Child) -> std::io::Result<Self> {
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
                Ok(job)
            }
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
    fn a_request_carries_its_source_within_the_cap() {
        let mut out = Vec::new();
        write_request(&mut out, b"<svg/>").unwrap();
        assert_eq!(read_request(&mut Cursor::new(&out)).unwrap(), b"<svg/>");
        assert_eq!(
            read_request(&mut Cursor::new(&out[..20])),
            Err(Malformed),
            "short"
        );
        let mut huge = REQUEST.to_vec();
        huge.extend((SVG_MAX_SOURCE_BYTES + 1).to_le_bytes());
        assert_eq!(
            read_request(&mut Cursor::new(&huge)),
            Err(Malformed),
            "past the cap"
        );
        assert_eq!(
            read_request(&mut Cursor::new(b"GET / HTTP/1.1\r\n")),
            Err(Malformed)
        );
    }

    #[test]
    fn a_response_is_its_frame_or_a_refusal_and_nothing_else() {
        let drawn = respond(Some(&frame(3, 2)));
        let read = read_response(&mut Cursor::new(&drawn)).unwrap().unwrap();
        assert_eq!(read.buffer().dimensions(), (3, 2));
        assert_eq!(&read.buffer().as_raw()[..4], &[1, 2, 3, 4]);
        assert!(read_response(&mut Cursor::new(respond(None)))
            .unwrap()
            .is_none());

        let short = &drawn[..drawn.len() - 1];
        assert!(
            read_response(&mut Cursor::new(short)).is_err(),
            "a short frame"
        );
        let mut long = drawn.clone();
        long.push(0);
        assert!(
            read_response(&mut Cursor::new(&long)).is_err(),
            "bytes after it"
        );
        assert!(
            read_response(&mut Cursor::new([0xAB; 64])).is_err(),
            "garbage"
        );
        // A frame past the budget is refused before it is read.
        let mut big = RESPONSE.to_vec();
        big.push(0);
        big.extend(8192u32.to_le_bytes());
        big.extend(8193u32.to_le_bytes());
        assert!(read_response(&mut Cursor::new(&big)).is_err());
        let mut odd = RESPONSE.to_vec();
        odd.extend([1, 5, 0, 0, 0, 5, 0, 0, 0]);
        assert!(
            read_response(&mut Cursor::new(&odd)).is_err(),
            "a sized refusal"
        );
    }
}

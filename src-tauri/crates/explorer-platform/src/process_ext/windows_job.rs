//! Attach a suspended launcher before it can create any descendants.
use std::{cell::Cell, io, os::windows::io::AsRawHandle, process::Child};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::*,
        JobObjects::*,
        Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
    },
};
/// Optional memory and CPU limits for [`Job::with_limits`].
#[derive(Debug, Clone, Copy, Default)]
pub struct JobLimits {
    pub memory_bytes: Option<usize>,
    pub cpu_seconds: Option<u64>,
    pub die_on_unhandled_exception: bool,
}

pub struct Job(Cell<HANDLE>);

// SAFETY: a Win32 Job handle may be closed from any thread once owned exclusively.
unsafe impl Send for Job {}

impl Job {
    pub fn new() -> io::Result<Self> {
        Self::with_limits(JobLimits::default())
    }

    pub fn with_limits(cfg: JobLimits) -> io::Result<Self> {
        // SAFETY: unnamed, noninheritable job; null security descriptor is valid.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(Cell::new(handle));
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let mut flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Some(mem) = cfg.memory_bytes {
            flags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            limits.ProcessMemoryLimit = mem;
        }
        if let Some(cpu) = cfg.cpu_seconds {
            flags |= JOB_OBJECT_LIMIT_PROCESS_TIME;
            limits.BasicLimitInformation.PerProcessUserTimeLimit = cpu as i64 * 10_000_000;
        }
        if cfg.die_on_unhandled_exception {
            flags |= JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        }
        limits.BasicLimitInformation.LimitFlags = flags;
        // SAFETY: correctly sized Win32 limit structure and owned live handle.
        if unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                std::mem::size_of_val(&limits) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
    /// Puts a child created suspended (`CREATE_SUSPENDED`) in the job, then
    /// resumes all its threads: one that security software added first must
    /// not leave the primary thread suspended (#2095).
    pub fn attach_and_resume(&self, child: &mut Child) -> io::Result<()> {
        // SAFETY: Child retains this process handle. Its primary thread has
        // CREATE_SUSPENDED, so no descendant can escape before assignment.
        if unsafe { AssignProcessToJobObject(self.0.get(), child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: snapshot enumerates thread metadata; all handles are closed.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let result = (|| {
            let mut resumed_any = false;
            let mut found = unsafe { Thread32First(snapshot, &mut entry) } != 0;
            while found {
                if entry.th32OwnerProcessID == child.id() {
                    let thread =
                        unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                    if thread.is_null() {
                        let error = io::Error::last_os_error();
                        // One that ended since the snapshot. The suspended
                        // primary thread cannot have.
                        if error.raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32) {
                            return Err(error);
                        }
                    } else {
                        let resumed = unsafe { ResumeThread(thread) };
                        let error = io::Error::last_os_error();
                        unsafe {
                            CloseHandle(thread);
                        }
                        if resumed == u32::MAX {
                            return Err(error);
                        }
                        resumed_any = true;
                    }
                }
                found = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
            }
            if resumed_any {
                Ok(())
            } else {
                Err(io::Error::other("Suspended process thread is unavailable"))
            }
        })();
        unsafe {
            CloseHandle(snapshot);
        }
        result
    }
    pub(super) fn terminate(&self) {
        let handle = self.0.replace(std::ptr::null_mut());
        if !handle.is_null() {
            // Explicit nonzero termination status distinguishes our kill
            // from a launcher that naturally exited zero before cancellation.
            // KILL_ON_JOB_CLOSE remains the fallback if termination fails.
            unsafe {
                if TerminateJobObject(handle, 1) == 0 {
                    log::warn!(
                        "Owned process job termination failed: {}",
                        io::Error::last_os_error()
                    );
                }
                CloseHandle(handle);
            }
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::{
        LibraryLoader::{GetModuleHandleA, GetProcAddress},
        Threading::{
            CreateRemoteThread, SuspendThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, INFINITE,
        },
    };

    fn powershell(script: &str) -> Child {
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()
            .unwrap()
    }

    /// The child's exit code once it ran in a job with `limits`.
    fn exit_code(script: &str, limits: JobLimits) -> i32 {
        let mut child = powershell(script);
        let job = Job::with_limits(limits).unwrap();
        job.attach_and_resume(&mut child).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status.code().unwrap();
            }
            assert!(Instant::now() < deadline, "{script:?} was never stopped");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_child_without_limits_runs_to_its_own_exit_code() {
        assert_eq!(exit_code("exit 7", JobLimits::default()), 7);
    }

    #[test]
    fn a_child_over_its_memory_limit_cannot_allocate() {
        let script = "$ErrorActionPreference='Stop'; \
                      try { $a = New-Object byte[] 1GB; exit 7 } catch { exit 8 }";
        assert_eq!(exit_code(script, JobLimits::default()), 7);
        let limits = JobLimits {
            memory_bytes: Some(512 << 20),
            ..Default::default()
        };
        assert_eq!(exit_code(script, limits), 8);
    }

    #[test]
    fn a_child_over_its_cpu_limit_is_ended() {
        let limits = JobLimits {
            cpu_seconds: Some(2),
            ..Default::default()
        };
        assert_ne!(exit_code("while ($true) {}", limits), 0);
    }

    /// #2095: a second thread added while the child is suspended.
    #[test]
    fn every_thread_of_the_child_is_resumed() {
        let mut child = powershell("Start-Sleep -Seconds 60");
        // SAFETY: kernel32 is mapped at one address in every process, so its
        // `Sleep`, a valid thread routine, is the child's too.
        let added = unsafe {
            let kernel = GetModuleHandleA(c"kernel32.dll".as_ptr().cast());
            let sleep = GetProcAddress(kernel, c"Sleep".as_ptr().cast()).unwrap();
            CreateRemoteThread(
                child.as_raw_handle(),
                std::ptr::null(),
                0,
                Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
                >(sleep)),
                INFINITE as usize as *const _,
                CREATE_SUSPENDED,
                std::ptr::null_mut(),
            )
        };
        assert!(!added.is_null(), "{}", io::Error::last_os_error());
        let job = Job::new().unwrap();
        job.attach_and_resume(&mut child).unwrap();
        // The count before this call: 0 for a thread that was running.
        let suspended = unsafe { SuspendThread(added) };
        unsafe { CloseHandle(added) };
        job.terminate();
        child.wait().unwrap();
        assert_eq!(suspended, 0, "the added thread was left suspended");
    }
}

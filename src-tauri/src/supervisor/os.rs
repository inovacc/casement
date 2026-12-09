//! The Windows calls: the job object of a runtime with its memory limit and the port that tells when the limit was
//! met, and the sample of a process's memory and time.

use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::sync::Arc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectAssociateCompletionPortInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, JOBOBJECT_ASSOCIATE_COMPLETION_PORT, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, CREATE_NO_WINDOW, INFINITE, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::IO::{CreateIoCompletionPort, GetQueuedCompletionStatus, PostQueuedCompletionStatus, OVERLAPPED};

/// The message a job object posts to its port when a process in it made the job pass its memory limit
/// (`JOB_OBJECT_MSG_JOB_MEMORY_LIMIT` of winnt.h; the crate keeps it under a feature this file needs nothing else of).
const MESSAGE_JOB_MEMORY_LIMIT: u32 = 10;
/// The key the job's own messages carry on the port.
const KEY_OF_THE_JOB: usize = 1;
/// The key of the one message this file posts itself: the job was closed, the watch ends.
const KEY_OF_THE_END: usize = 0;
/// One thread reads a port.
const PORT_READERS: u32 = 1;

/// A worker built for debugging is a console program; started by the shell it gets no console window.
pub(super) fn no_window(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW.0);
}

/// An I/O completion port, closed when the last holder drops it. The handle is kept as a number so the value can move
/// between threads.
struct Port(isize);

impl Port {
    fn handle(&self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        // SAFETY: the handle was made by `Job::new` and is closed only here, when neither the job nor the watch holds it.
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

/// What the watch of a job heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Heard {
    /// A process of the job made it pass its memory limit: the allocation failed, the process still runs.
    MemoryLimit,
    /// The job was closed, or the port cannot be read any more: nothing else will be heard.
    End,
}

/// The listening end of a job's port: `hear` blocks until the job says something this file knows, or is closed.
pub(super) struct Watch(Arc<Port>);

impl Watch {
    pub(super) fn hear(&self) -> Heard {
        loop {
            let (mut message, mut key, mut overlapped) = (0u32, 0usize, std::ptr::null_mut::<OVERLAPPED>());
            // SAFETY: the port is open while `self` holds it; the three places written to live across the call. For a
            // job's message the third is a process id, not a pointer, and is never read.
            let read = unsafe { GetQueuedCompletionStatus(self.0.handle(), &mut message, &mut key, &mut overlapped, INFINITE) };
            match (read, key, message) {
                (Err(_), _, _) | (Ok(()), KEY_OF_THE_END, _) => return Heard::End,
                (Ok(()), KEY_OF_THE_JOB, MESSAGE_JOB_MEMORY_LIMIT) => return Heard::MemoryLimit,
                // A process started or ended, or another message of the job: not this watch's business.
                (Ok(()), _, _) => {}
            }
        }
    }
}

/// A job object that ends every process in it when its last handle closes: when this value is dropped, or when the
/// shell ends in any way. It holds the runtime's memory limit. The handle is kept as a number so the value can move
/// between threads.
pub(super) struct Job {
    handle: isize,
    port: Arc<Port>,
}

impl Job {
    fn handle(&self) -> HANDLE {
        HANDLE(self.handle as *mut c_void)
    }

    /// A job whose processes together may commit `memory_limit` bytes and no more, with the watch that hears when one
    /// of them asked for more.
    pub(super) fn new(memory_limit: u64) -> Result<(Self, Watch), String> {
        // SAFETY: no file is given, so a new port is made; nothing of ours is pointed at.
        let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, None, KEY_OF_THE_END, PORT_READERS) }
            .map_err(|e| format!("CreateIoCompletionPort: {e}"))?;
        let port = Arc::new(Port(port.0 as isize));
        // SAFETY: no security attributes (so the handle is not inheritable) and no name; nothing of ours is pointed at.
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(|e| format!("CreateJobObjectW: {e}"))?;
        let job = Self { handle: handle.0 as isize, port: Arc::clone(&port) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.JobMemoryLimit = usize::try_from(memory_limit).unwrap_or(usize::MAX);
        // SAFETY: `limits` lives across the call and the length given is its own size, the class's structure.
        unsafe {
            SetInformationJobObject(
                job.handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|e| format!("SetInformationJobObject (limits): {e}"))?;
        let association =
            JOBOBJECT_ASSOCIATE_COMPLETION_PORT { CompletionKey: KEY_OF_THE_JOB as *mut c_void, CompletionPort: port.handle() };
        // SAFETY: `association` lives across the call and the length given is its own size; the port is open.
        unsafe {
            SetInformationJobObject(
                job.handle(),
                JobObjectAssociateCompletionPortInformation,
                std::ptr::from_ref(&association).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_ASSOCIATE_COMPLETION_PORT>() as u32,
            )
        }
        .map_err(|e| format!("SetInformationJobObject (port): {e}"))?;
        Ok((job, Watch(port)))
    }

    pub(super) fn assign(&self, child: &Child) -> Result<(), String> {
        // SAFETY: both handles are open: the job is `self`, the process handle is owned by `child`, borrowed here.
        unsafe { AssignProcessToJobObject(self.handle(), HANDLE(child.as_raw_handle())) }
            .map_err(|e| format!("AssignProcessToJobObject: {e}"))
    }

    /// The most memory the job's processes held committed together since it was made.
    pub(super) fn peak_bytes(&self) -> Option<u64> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: `limits` lives across the call and the length given is its own size, the class's structure.
        unsafe {
            QueryInformationJobObject(
                Some(self.handle()),
                JobObjectExtendedLimitInformation,
                std::ptr::from_mut(&mut limits).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                None,
            )
        }
        .ok()?;
        Some(limits.PeakJobMemoryUsed as u64)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the port is open while `self` holds it; no pointer is given. The watch reads this and ends.
        let _ = unsafe { PostQueuedCompletionStatus(self.port.handle(), 0, KEY_OF_THE_END, None) };
        // SAFETY: the handle was made by `new` and is closed only here.
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

pub(super) struct Usage {
    pub private_bytes: u64,
    pub cpu_ms: u64,
}

/// A process handle that closes when dropped.
struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle was opened in this file and is closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// The private bytes and the processor time of a process, or nothing when it cannot be asked (it ended).
pub(super) fn usage(pid: u32) -> Option<Usage> {
    // SAFETY: the call takes no pointer; the handle it returns is closed by `Process`.
    let process = Process(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: `memory` lives across the call; the size given is the extended structure's, which the call fills.
    unsafe { GetProcessMemoryInfo(process.0, std::ptr::from_mut(&mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), size) }.ok()?;
    let (mut created, mut exited, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: the four structures live across the call.
    unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    // Process times count in units of 100 nanoseconds.
    const TICKS_PER_MS: u64 = 10_000;
    Some(Usage { private_bytes: memory.PrivateUsage as u64, cpu_ms: (ticks(kernel) + ticks(user)) / TICKS_PER_MS })
}

/// Ends a process as Task Manager does, for the test that kills a real worker.
#[cfg(test)]
pub(super) fn end(pid: u32) -> Result<(), String> {
    use windows::Win32::System::Threading::{TerminateProcess, PROCESS_TERMINATE};
    // SAFETY: the call takes no pointer; the handle it returns is closed by `Process`.
    let process = Process(unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }.map_err(|e| format!("OpenProcess: {e}"))?);
    // SAFETY: the handle is open and was opened with the right to end the process.
    unsafe { TerminateProcess(process.0, 1) }.map_err(|e| format!("TerminateProcess: {e}"))
}

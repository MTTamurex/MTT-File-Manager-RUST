use super::protocol::{self, Frame, Request};
use crate::infrastructure::windows::OwnedHandle;
use crossbeam_channel::{bounded, RecvTimeoutError, SendTimeoutError, Sender};
use parking_lot::Mutex;
use std::io;
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::HANDLE,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_LIMIT_PROCESS_MEMORY,
        },
        Threading::CREATE_NO_WINDOW,
    },
};

const IDLE: Duration = Duration::from_secs(5);
const MEMORY_LIMIT: usize = 1024 * 1024 * 1024;

fn timeout() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "Rendering timed out")
}

fn assign(child: &Child) -> io::Result<OwnedHandle> {
    let raw = unsafe { CreateJobObjectW(None, None) }.map_err(io::Error::other)?;
    let job = OwnedHandle::new(raw).ok_or_else(|| io::Error::other("Invalid render job"))?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.ProcessMemoryLimit = MEMORY_LIMIT;
    unsafe {
        SetInformationJobObject(
            job.as_raw(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
        .and_then(|_| AssignProcessToJobObject(job.as_raw(), HANDLE(child.as_raw_handle())))
    }
    .map_err(io::Error::other)?;
    Ok(job)
}

// Also reaps the child when assigning the job or starting the transport fails.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Work {
    request: Request,
    deadline: Instant,
    reply: Sender<io::Result<Reply>>,
}

enum Reply {
    Rendered(Frame),
    // Only safe to retry before writing any part of the request to the pipe.
    Unsent(Request),
}

struct Session {
    // Closing the last handle stops the child, including during blocked pipe I/O.
    _job: OwnedHandle,
    send: Sender<Work>,
    #[cfg(test)]
    pid: u32,
}

impl Session {
    fn start(mut command: Command, idle: Duration) -> io::Result<Self> {
        let (mut output, writer) = io::pipe()?;
        command
            .stdin(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW.0);
        #[cfg(not(test))]
        command.stdout(writer).stderr(Stdio::null());
        // libtest writes its progress to stdout. Keep the protocol separate.
        #[cfg(test)]
        command.stderr(writer).stdout(Stdio::null());
        let mut child = ChildGuard(command.spawn()?);
        drop(command);
        let job = assign(&child.0)?;
        #[cfg(test)]
        let pid = child.0.id();
        let mut input = child
            .0
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("Missing render pipe"))?;
        // A rendezvous guarantees a timed-out idle receiver cannot lose work.
        let (send, receive) = bounded::<Work>(0);
        // The transport owns and reaps the child. Never join a blocked I/O
        // thread on the caller after its deadline has elapsed.
        std::thread::Builder::new()
            .name("render-ipc".into())
            .spawn(move || {
                for id in 1..=u64::MAX {
                    let Ok(work) = receive.recv_timeout(idle) else {
                        break;
                    };
                    if Instant::now() >= work.deadline {
                        let _ = work.reply.send(Err(timeout()));
                        break;
                    }
                    // The previous response may have been followed by an exit
                    // while the transport was waiting for another document.
                    if id > 1 && !matches!(child.0.try_wait(), Ok(None)) {
                        let _ = work.reply.send(Ok(Reply::Unsent(work.request)));
                        break;
                    }
                    let operation = work.request.operation;
                    let result = protocol::write_request(&mut input, id, work.request)
                        .and_then(|_| protocol::read_frame(&mut output, id, operation));
                    let failed = result.is_err();
                    if work.reply.send(result.map(Reply::Rendered)).is_err() || failed {
                        break;
                    }
                }
                drop(receive);
                drop(child);
            })?;
        Ok(Self {
            _job: job,
            send,
            #[cfg(test)]
            pid,
        })
    }

    fn exchange(&self, request: Request, deadline: Instant) -> io::Result<Reply> {
        let (reply, answer) = bounded(1);
        let work = Work {
            request,
            deadline,
            reply,
        };
        match self.send.send_deadline(work, deadline) {
            Ok(()) => {}
            Err(SendTimeoutError::Disconnected(work)) => return Ok(Reply::Unsent(work.request)),
            Err(SendTimeoutError::Timeout(_)) => return Err(timeout()),
        }
        // A ready channel can succeed even after its deadline.
        match answer.recv_deadline(deadline) {
            Ok(result) if Instant::now() < deadline => result,
            Ok(_) | Err(RecvTimeoutError::Timeout) => Err(timeout()),
            Err(RecvTimeoutError::Disconnected) => Err(io::Error::other("Render helper stopped")),
        }
    }
}

pub(super) struct Renderer(Mutex<Option<Session>>);

impl Renderer {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn render(&self, mut request: Request, budget: Duration) -> io::Result<Frame> {
        let deadline = Instant::now() + budget;
        let mut slot = self.0.try_lock_until(deadline).ok_or_else(timeout)?;
        loop {
            if Instant::now() >= deadline {
                return Err(timeout());
            }
            if slot.is_none() {
                let exe = std::env::current_exe()?;
                let mut command = Command::new(&exe);
                command.current_dir(exe.parent().ok_or_else(protocol::invalid)?);
                #[cfg(not(test))]
                command.arg(super::HELPER_FLAG);
                #[cfg(test)]
                super::tests::configure_peer(&mut command, "render");
                *slot = Some(Session::start(command, IDLE)?);
            }
            match slot.as_ref().unwrap().exchange(request, deadline) {
                Ok(Reply::Rendered(frame)) => return Ok(frame),
                Ok(Reply::Unsent(unsent)) => request = unsent,
                Err(error) => {
                    *slot = None;
                    return Err(error);
                }
            }
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{protocol::Operation, tests::configure_peer};
    use super::*;
    use windows::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };

    fn request() -> Request {
        Request {
            operation: Operation::Svg { panel: true, side: 32 },
            data: br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect width="1" height="1" fill="blue"/></svg>"#.to_vec(),
        }
    }

    fn peer(mode: &str, idle: Duration) -> (Renderer, OwnedHandle) {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        configure_peer(&mut cmd, mode);
        let session = Session::start(cmd, idle).unwrap();
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, session.pid) }.unwrap();
        (
            Renderer(Mutex::new(Some(session))),
            OwnedHandle::new(handle).unwrap(),
        )
    }

    fn assert_exit(process: &OwnedHandle) {
        assert_eq!(
            unsafe { WaitForSingleObject(process.as_raw(), 5_000) },
            WAIT_OBJECT_0
        );
    }

    #[test]
    fn job_limits_are_active_before_sending_a_document() {
        use windows::Win32::System::JobObjects::QueryInformationJobObject;
        let (renderer, process) = peer("blocked", IDLE);
        let session = renderer.0.lock().take().unwrap();
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        unsafe {
            QueryInformationJobObject(
                Some(session._job.as_raw()),
                JobObjectExtendedLimitInformation,
                std::ptr::from_mut(&mut limits).cast(),
                std::mem::size_of_val(&limits) as u32,
                None,
            )
        }
        .unwrap();
        assert!(limits.BasicLimitInformation.LimitFlags.contains(
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
        ));
        assert_eq!(limits.BasicLimitInformation.ActiveProcessLimit, 1);
        assert_eq!(limits.ProcessMemoryLimit, MEMORY_LIMIT);
        drop(session);
        assert_exit(&process);
    }

    #[test]
    fn timeout_interrupts_blocked_reads_and_writes_and_reaps_the_helper() {
        for large in [false, true] {
            let (renderer, process) = peer("blocked", IDLE);
            let mut message = request();
            if large {
                message.data.resize(4 << 20, b' ');
            }
            let error = renderer
                .render(message, Duration::from_millis(250))
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            assert_exit(&process);
            assert!(renderer.0.lock().is_none());
            assert_eq!(
                renderer.render(request(), IDLE).unwrap().rgba,
                [0, 0, 255, 255]
            );
        }
    }

    #[test]
    fn early_exit_is_not_replayed_and_a_fresh_request_recovers() {
        let (renderer, process) = peer("exit", IDLE);
        assert!(renderer.render(request(), IDLE).is_err());
        assert_exit(&process);
        assert!(renderer.0.lock().is_none());
        let frame = renderer.render(request(), IDLE).unwrap();
        assert_eq!(frame.rgba, [0, 0, 255, 255]);
    }

    #[test]
    fn exit_between_documents_does_not_lose_the_next_document() {
        let (renderer, process) = peer("one-frame", IDLE);
        let first = renderer.render(request(), IDLE).unwrap();
        assert_eq!(first.rgba, [0, 0, 255, 255]);
        assert_exit(&process);
        let second = renderer.render(request(), IDLE).unwrap();
        assert_eq!(second.rgba, first.rgba);
    }

    #[test]
    fn reuse_then_idle_exit_then_restart() {
        let (renderer, process) = peer("render", Duration::from_secs(1));
        let id = renderer.0.lock().as_ref().unwrap().pid;
        for _ in 0..2 {
            let frame = renderer.render(request(), IDLE).unwrap();
            assert_eq!(frame.rgba, [0, 0, 255, 255]);
            assert_eq!(renderer.0.lock().as_ref().unwrap().pid, id);
        }
        assert_exit(&process);
        assert!(renderer.render(request(), IDLE).is_ok());
        assert_ne!(renderer.0.lock().as_ref().unwrap().pid, id);
    }
}

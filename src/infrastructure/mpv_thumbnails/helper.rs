use super::metadata::StreamMetadata;
use super::protocol::{self, Failure, Frame, Operation, Output, Request, Response};
use crate::infrastructure::{
    io_priority::{IOPriority, ThreadPriorityGuard},
    onedrive,
    windows::{
        file_flags::{classify_file_read_safety, FileReadSafety},
        file_type::is_video_extension,
        mpeg_ts,
    },
};
use mtt_mpv_thumbnail::{Api, Session};
use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

pub fn run_helper() -> i32 {
    use windows::Win32::System::Diagnostics::Debug::{
        SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
    };
    // Native failures must return to the supervisor, not open a modal error box.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
    match serve(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => 0,
        Err(_) => 1, // No paths, titles, native diagnostic strings, or UI logging.
    }
}

fn serve(input: &mut impl io::Read, output: &mut impl io::Write) -> io::Result<()> {
    // Parent assigns the Job Object before sending this first request. If the
    // parent exits during spawn, EOF terminates us without initializing libmpv.
    let Some(mut request) = protocol::read_request(input)? else {
        return Ok(());
    };
    // Classify in the supervised child before loading any native media code.
    // A toolbar-only query, a text file or a failed read ends here.
    if request.operation == Operation::TsClassify {
        let path = Path::new(&request.path);
        let response = classify_ts(path);
        protocol::write_response(output, request.id, &response)?;
        if !matches!(response, Ok(Output::Classification(true))) {
            return Ok(());
        }
        let Some(next) = protocol::read_request(input)? else {
            return Ok(());
        };
        if next.operation != Operation::TsMetadata || next.path != request.path {
            return Err(io::Error::other("Unexpected transport stream request"));
        }
        request = next;
    } else if request.operation == Operation::TsMetadata {
        return Err(io::Error::other("Missing transport stream classification"));
    }
    let mut request_start = Instant::now();
    let dll = std::env::current_exe()?
        .parent()
        .ok_or_else(|| io::Error::other("No executable directory"))?
        .join("libmpv-2.dll");
    let Ok(api) = Api::load(&dll) else {
        protocol::write_response(output, request.id, &Err(Failure::Unavailable))?;
        return Ok(());
    };
    let Ok(mut session) = Session::new(&api) else {
        protocol::write_response(output, request.id, &Err(Failure::Unavailable))?;
        return Ok(());
    };
    // Only frame captures are background jobs. The selected TS file shares a
    // single deadline for classification, DLL startup and metadata extraction.
    let _priority = matches!(request.operation, Operation::Thumbnail(_))
        .then(|| ThreadPriorityGuard::new(IOPriority::Background));
    loop {
        let response = extract(&mut session, &request, request_start);
        let failed = response.is_err();
        protocol::write_response(output, request.id, &response)?;
        // A failed native session is not reused. Parent restarts on next request.
        if failed || request.operation == Operation::TsMetadata {
            return Ok(());
        }
        let Some(next) = protocol::read_request(input)? else {
            return Ok(());
        };
        if !matches!(next.operation, Operation::Thumbnail(_)) {
            return Err(io::Error::other("Unexpected thumbnail request"));
        }
        request = next;
        request_start = Instant::now();
    }
}

fn classify_ts(path: &Path) -> Response {
    // The helper has no copy of the parent's registered cloud roots.
    if !onedrive::is_locally_available(path) {
        return Err(Failure::Unavailable);
    }
    check_read_safety(path)?;
    mpeg_ts::probe(path)
        .map(Output::Classification)
        .map_err(|_| Failure::Unavailable)
}

fn check_read_safety(path: &Path) -> Result<(), Failure> {
    match classify_file_read_safety(path) {
        FileReadSafety::Safe => Ok(()),
        FileReadSafety::IncompleteDownload => Err(Failure::IncompleteDownload),
        FileReadSafety::WriteLocked => Err(Failure::WriteLocked),
        FileReadSafety::RecentlyChanging => Err(Failure::RecentlyChanging),
    }
}

fn extract(session: &mut Session<'_>, request: &Request, start: Instant) -> Response {
    let path = Path::new(&request.path);
    if request.operation == Operation::TsMetadata {
        let deadline = start + Duration::from_millis(request.budget_ms as u64);
        let (duration, tracks) = session.transport_stream_info(path, deadline).map_err(|_| {
            if Instant::now() >= deadline {
                Failure::Timeout
            } else {
                Failure::Decode
            }
        })?;
        return StreamMetadata::from_tracks(duration, &tracks)
            .map(Output::Metadata)
            .ok_or(Failure::Decode);
    }
    let Operation::Thumbnail(max_side) = request.operation else {
        return Err(Failure::Decode);
    };
    // A Windows association with an editor must not reject a confirmed TS
    // video. Check the bytes again at the boundary to the native decoder.
    if mpeg_ts::has_ts_extension(path) {
        if !matches!(classify_ts(path)?, Output::Classification(true)) {
            return Err(Failure::Decode);
        }
    } else if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(is_video_extension)
    {
        check_read_safety(path)?;
    } else {
        return Err(Failure::Decode);
    }
    // Account for initialization/safety probes as well as the parent's queue
    // wait. Optional quality retries may only spend the remaining request budget.
    let budget = Duration::from_millis(request.budget_ms as u64);
    let remaining = budget
        .checked_sub(start.elapsed())
        .filter(|left| !left.is_zero())
        .ok_or(Failure::Timeout)?;
    let capture = session
        .capture(path, None, max_side, remaining)
        .map_err(|_| {
            if start.elapsed() + Duration::from_millis(200) >= budget {
                Failure::Timeout
            } else {
                Failure::Decode
            }
        })?;
    Ok(Output::Frame(Frame {
        width: capture.image.width(),
        height: capture.image.height(),
        rgba: capture.image.into_raw(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_distinguishes_video_text_and_unavailable_without_loading_mpv() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("file.ts");
        let clip = dir.path().join("clip.ts");
        std::fs::write(&script, b"const value: number = 1;").unwrap();
        let mut packets = [0xff; 188 * 3];
        for packet in packets.as_chunks_mut::<188>().0 {
            packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
        }
        std::fs::write(&clip, packets).unwrap();

        for (path, expected) in [
            (script, Some(false)),
            (clip, Some(true)),
            (dir.path().join("missing.ts"), None),
        ] {
            let request = Request {
                id: 1,
                operation: Operation::TsClassify,
                budget_ms: 3000,
                path: path.to_str().unwrap().to_owned(),
            };
            let mut bytes = Vec::new();
            protocol::write_request(&mut bytes, &request).unwrap();
            let mut reply = Vec::new();
            serve(&mut bytes.as_slice(), &mut reply).unwrap();
            let response =
                protocol::read_response(&mut reply.as_slice(), 1, request.operation).unwrap();
            let actual = match response {
                Ok(Output::Classification(video)) => Some(video),
                Err(Failure::Unavailable) => None,
                _ => panic!("unexpected classification"),
            };
            assert_eq!(actual, expected);
        }
    }
}

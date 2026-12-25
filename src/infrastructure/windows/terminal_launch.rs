//! Opens a terminal (normal or elevated) in a folder.
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HWND,
        System::{Com::CoTaskMemFree, SystemInformation::GetSystemDirectoryW},
        UI::Shell::{
            FOLDERID_LocalAppData, SHGetKnownFolderPath, ShellExecuteExW, KF_FLAG_DONT_VERIFY,
            SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW,
        },
        UI::WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

#[derive(Debug, PartialEq)]
enum TerminalExecutable {
    WindowsTerminal(PathBuf),
    PowerShell(PathBuf),
}

fn windows_terminal_path_from_local_app_data(local_app_data: &Path) -> PathBuf {
    local_app_data
        .join("Microsoft")
        .join("WindowsApps")
        .join("wt.exe")
}

fn windows_terminal_path() -> Option<PathBuf> {
    let local_app_data = unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0 as *const _));
        path
    };

    Some(windows_terminal_path_from_local_app_data(&local_app_data))
}

fn terminal_executables(
    windows_terminal: Option<PathBuf>,
    powershell: Option<PathBuf>,
) -> Vec<TerminalExecutable> {
    windows_terminal
        .map(TerminalExecutable::WindowsTerminal)
        .into_iter()
        .chain(powershell.map(TerminalExecutable::PowerShell))
        .collect()
}

fn terminal_command(terminal: &TerminalExecutable, dir: &Path) -> Command {
    let mut command = match terminal {
        TerminalExecutable::WindowsTerminal(program) => {
            // wt parses semicolons even inside an argv element. Keep the
            // selected folder out of its command language entirely.
            let mut command = Command::new(program);
            command.args(["-d", "."]);
            command
        }
        TerminalExecutable::PowerShell(program) => {
            let mut command = Command::new(program);
            // Windows PowerShell 5.1 interprets brackets in its initial
            // location as wildcards. The process directory is still literal.
            command.args([
                "-NoExit",
                "-Command",
                "Set-Location -LiteralPath ([Environment]::CurrentDirectory)",
            ]);
            command
        }
    };
    command.current_dir(dir);
    command
}

/// Launches a terminal in the given directory.
/// Tries Windows Terminal (`wt.exe`) first; falls back to PowerShell.
pub fn open_terminal_at(path: &Path) {
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| path.to_path_buf())
    };

    for terminal in terminal_executables(windows_terminal_path(), system_powershell_path()) {
        if terminal_command(&terminal, &dir).spawn().is_ok() {
            return;
        }
    }
}

fn wide_null(value: &OsStr) -> Option<Vec<u16>> {
    let mut wide: Vec<u16> = value.encode_wide().collect();
    if wide.contains(&0) {
        return None;
    }
    wide.push(0);
    Some(wide)
}

/// Build a command line using the quoting rules consumed by CommandLineToArgvW/CRT.
fn windows_parameters(args: &[&OsStr]) -> Option<Vec<u16>> {
    let mut params = Vec::new();

    for (index, arg) in args.iter().enumerate() {
        let units: Vec<u16> = arg.encode_wide().collect();
        if units.contains(&0) {
            return None;
        }
        if index > 0 {
            params.push(b' ' as u16);
        }

        let needs_quotes = units.is_empty()
            || units
                .iter()
                .any(|unit| *unit == b' ' as u16 || *unit == b'\t' as u16 || *unit == b'"' as u16);
        if !needs_quotes {
            params.extend(units);
            continue;
        }

        params.push(b'"' as u16);
        let mut backslashes = 0usize;
        for unit in units {
            if unit == b'\\' as u16 {
                backslashes += 1;
                continue;
            }

            if unit == b'"' as u16 {
                params.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2 + 1));
                params.push(unit);
            } else {
                params.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
                params.push(unit);
            }
            backslashes = 0;
        }
        params.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2));
        params.push(b'"' as u16);
    }

    params.push(0);
    Some(params)
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        let value = ((first as u32) << 16) | ((second as u32) << 8) | third as u32;

        encoded.push(TABLE[((value >> 18) & 0x3f) as usize] as char);
        encoded.push(TABLE[((value >> 12) & 0x3f) as usize] as char);
        encoded.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        encoded.push(if chunk.len() > 2 {
            TABLE[(value & 0x3f) as usize] as char
        } else {
            '='
        });
    }

    encoded
}

fn utf16le_base64(units: impl IntoIterator<Item = u16>) -> String {
    let bytes: Vec<u8> = units.into_iter().flat_map(u16::to_le_bytes).collect();
    base64_encode(&bytes)
}

fn powershell_location_script(path: &Path) -> Option<String> {
    let path_units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if path_units.contains(&0) {
        return None;
    }
    let path_base64 = utf16le_base64(path_units);
    Some(format!(
        "$path=[System.Text.Encoding]::Unicode.GetString(\
         [System.Convert]::FromBase64String('{path_base64}'));\
         Set-Location -LiteralPath $path"
    ))
}

fn powershell_location_encoded_command(path: &Path) -> Option<String> {
    let script = powershell_location_script(path)?;
    Some(utf16le_base64(script.encode_utf16()))
}

/// Spawn a program elevated via UAC using `ShellExecuteExW` with the `"runas"` verb.
/// Returns `true` if the elevated process was launched successfully.
fn elevated_spawn(program: &OsStr, args: &[&OsStr]) -> bool {
    let Some(program_wide) = wide_null(program) else {
        return false;
    };
    let Some(params_wide) = windows_parameters(args) else {
        return false;
    };
    let verb_wide: Vec<u16> = "runas".encode_utf16().chain(std::iter::once(0)).collect();

    let mut exec_info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb_wide.as_ptr()),
        lpFile: PCWSTR(program_wide.as_ptr()),
        lpParameters: PCWSTR(params_wide.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    unsafe { ShellExecuteExW(&mut exec_info).is_ok() }
}

fn system_powershell_path() -> Option<PathBuf> {
    let mut system_directory = vec![0u16; 32_768];
    let len = unsafe { GetSystemDirectoryW(Some(&mut system_directory)) } as usize;
    if len == 0 || len >= system_directory.len() {
        return None;
    }
    system_directory.truncate(len);

    Some(
        PathBuf::from(OsString::from_wide(&system_directory))
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe"),
    )
}

/// Launches an elevated PowerShell terminal (UAC prompt) in the given directory.
pub fn open_terminal_admin_at(path: &Path) {
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| path.to_path_buf())
    };

    let Some(powershell) = system_powershell_path() else {
        log::error!("Failed to resolve the trusted Windows PowerShell path");
        return;
    };
    let Some(encoded_command) = powershell_location_encoded_command(&dir) else {
        log::error!("Failed to encode the PowerShell working directory");
        return;
    };
    elevated_spawn(
        powershell.as_os_str(),
        &[
            OsStr::new("-NoExit"),
            OsStr::new("-EncodedCommand"),
            OsStr::new(&encoded_command),
        ],
    );
}

#[cfg(test)]
mod tests;

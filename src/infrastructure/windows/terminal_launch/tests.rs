use super::{
    base64_encode, powershell_location_script, system_powershell_path, terminal_command,
    terminal_executables, utf16le_base64, wide_null, windows_parameters,
    windows_terminal_path_from_local_app_data, TerminalExecutable,
};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

fn parameters_text(args: &[&OsStr]) -> String {
    let mut encoded = windows_parameters(args).expect("arguments should be valid");
    assert_eq!(encoded.pop(), Some(0));
    String::from_utf16(&encoded).expect("test arguments should be valid UTF-16")
}

#[test]
fn elevated_parameters_quote_spaces_and_trailing_backslashes() {
    assert_eq!(
        parameters_text(&[OsStr::new("-d"), OsStr::new(r"C:\Folder Name\")]),
        r#"-d "C:\Folder Name\\""#
    );
}

#[test]
fn elevated_parameters_escape_embedded_quotes() {
    assert_eq!(
        parameters_text(&[OsStr::new("a\"b"), OsStr::new("")]),
        r#""a\"b" """#
    );
}

#[test]
fn powershell_metacharacters_remain_argument_data() {
    assert_eq!(
        parameters_text(&[OsStr::new("-d"), OsStr::new(r"C:\a'; calc; '")]),
        r#"-d "C:\a'; calc; '""#
    );
}

#[test]
fn wide_values_reject_interior_nul() {
    assert!(wide_null(OsStr::new("a\0b")).is_none());
    assert!(windows_parameters(&[OsStr::new("a\0b")]).is_none());
}

#[test]
fn elevated_powershell_uses_the_windows_system_directory() {
    let powershell = system_powershell_path().expect("Windows system directory should resolve");
    assert!(powershell.is_absolute());
    assert_eq!(powershell.file_name(), Some(OsStr::new("powershell.exe")));
    assert!(powershell
        .components()
        .any(|component| component.as_os_str() == OsStr::new("WindowsPowerShell")));
}

#[test]
fn windows_terminal_alias_path_preserves_local_app_data_path() {
    let local_app_data = PathBuf::from(r"C:\Usuários & Testes\AppData\Local");

    assert_eq!(
        windows_terminal_path_from_local_app_data(&local_app_data),
        local_app_data.join(r"Microsoft\WindowsApps\wt.exe")
    );
}

#[test]
fn terminal_paths_prefer_windows_terminal_and_fall_back_to_powershell() {
    let windows_terminal = PathBuf::from(r"C:\Local\Microsoft\WindowsApps\wt.exe");
    let powershell = PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");

    assert_eq!(
        terminal_executables(Some(windows_terminal.clone()), Some(powershell.clone())),
        vec![
            TerminalExecutable::WindowsTerminal(windows_terminal),
            TerminalExecutable::PowerShell(powershell.clone()),
        ]
    );
    assert_eq!(
        terminal_executables(None, Some(powershell.clone())),
        vec![TerminalExecutable::PowerShell(powershell)]
    );
}

#[test]
fn terminal_keeps_the_folder_in_the_child_working_directory_only() {
    let wt = TerminalExecutable::WindowsTerminal(PathBuf::from("wt.exe"));
    let fallback = TerminalExecutable::PowerShell(system_powershell_path().unwrap());
    for directory in [
        r"C:\",
        r"C:\Folder; teste ü [01]\",
        r"\\server\share\folder;a",
    ] {
        let dir = std::path::Path::new(directory);
        let command = terminal_command(&wt, dir);
        assert_eq!(command.get_current_dir(), Some(dir));
        assert!(command.get_args().eq(["-d", "."]));

        let command = terminal_command(&fallback, dir);
        assert_eq!(command.get_current_dir(), Some(dir));
        assert!(command.get_args().eq([
            "-NoExit",
            "-Command",
            "Set-Location -LiteralPath ([Environment]::CurrentDirectory)",
        ]));
    }
}

#[test]
fn powershell_fallback_starts_in_the_literal_directory() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("Folder [01]; ü ` $()");
    std::fs::create_dir(&directory).unwrap();
    let fallback = TerminalExecutable::PowerShell(system_powershell_path().unwrap());
    let command = terminal_command(&fallback, &directory);
    let output = std::process::Command::new(command.get_program())
        .current_dir(command.get_current_dir().unwrap())
        .arg("-NoProfile")
        .args(command.get_args())
        .arg(
            ";if ((Get-Location).Path -ceq [Environment]::CurrentDirectory) {exit 0} else {exit 1}",
        )
        .output()
        .unwrap();
    assert!(output.status.success());
}

#[test]
fn base64_encoder_uses_standard_padding() {
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"M"), "TQ==");
    assert_eq!(base64_encode(b"Ma"), "TWE=");
    assert_eq!(base64_encode(b"Man"), "TWFu");
}

#[test]
fn encoded_location_treats_metacharacters_as_path_data() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("Pasta ü'; $() & ` segura");
    std::fs::create_dir(&directory).unwrap();

    let mut script = powershell_location_script(&directory).unwrap();
    assert!(!script.contains(&directory.to_string_lossy().to_string()));
    script.push_str(
        ";[Console]::Out.Write([Convert]::ToBase64String(\
         [Text.Encoding]::Unicode.GetBytes((Get-Location).Path)))",
    );
    let encoded_command = utf16le_base64(script.encode_utf16());
    let powershell = system_powershell_path().unwrap();
    let output = std::process::Command::new(powershell)
        .args(["-NoProfile", "-EncodedCommand", &encoded_command])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "PowerShell failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected_path = utf16le_base64(directory.as_os_str().encode_wide());
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected_path);
}

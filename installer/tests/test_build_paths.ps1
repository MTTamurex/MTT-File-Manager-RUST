# Exercise the packaging checks with synthetic paths and in-memory binaries.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path (Split-Path -Parent $PSScriptRoot) 'build_paths.ps1')

$profileRoot = 'D:\Users\user'
$project = "$profileRoot\Example [1]; $([char]0x4f8b) $([char]0xfc)"
$cargoDir = "E:\Build Tools\$([char]0x4f8b) Cargo"
$testRoots = @($profileRoot, $cargoDir, $project)

function Test-Scan([byte[]]$Bytes, [int]$Offset, [bool]$Expected) {
    $stream = [IO.MemoryStream]::new()
    try {
        $stream.Position = $Offset
        $stream.Write($Bytes, 0, $Bytes.Length)
        $stream.Position = 0
        $detected = $false
        try {
            Assert-NoInstallerBuildPaths $stream $testRoots 'example.exe'
        } catch {
            if ($_.Exception.Message -notlike 'Local build path found in example.exe.*' -or
                $_.Exception.Message.Contains($profileRoot)) { throw }
            $detected = $true
        }
        if ($detected -ne $Expected) { throw "Incorrect scan result at offset $Offset." }
    } finally {
        $stream.Dispose()
    }
}

foreach ($encoding in @([Text.Encoding]::UTF8, [Text.Encoding]::Unicode)) {
    Test-Scan $encoding.GetBytes("$profileRoot\file.rs") 0 $true
    Test-Scan $encoding.GetBytes($cargoDir.Replace('\', '/').ToLowerInvariant()) 1 $true
    Test-Scan $encoding.GetBytes($cargoDir.Replace('\', '\\')) (1MB - 9) $true
    Test-Scan $encoding.GetBytes($project) (1MB - 2) $true
    Test-Scan $encoding.GetBytes('.\registry\src\example\file.rs') 1MB $false
}
Test-Scan ([byte[]]@(255)) 0 $false
Write-Output 'Build path scans passed for UTF-8, UTF-16LE, both alignments and split reads.'

# Use a stand-in to check argument boundaries and restoration on both exits.
function cargo {
    if ($args.Count -ne 3 -or $args[2] -cne $project) { throw 'Cargo arguments changed.' }
    $expected = @($initialFlags) + '--remap-path-scope=object'
    foreach ($root in $testRoots) { $expected += "--remap-path-prefix=$root=." }
    if ($env:CARGO_ENCODED_RUSTFLAGS -cne ($expected -join [char]31)) {
        throw 'Incorrect Rust flags or prefix order.'
    }
    $native = "/d1trimfile:`"$project`" /d1trimfile:`"$cargoDir`" /d1trimfile:`"$profileRoot`" /DTEST"
    if ($env:_CL_ -cne $native) { throw 'Incorrect native flags or prefix order.' }
    $script:LASTEXITCODE = $cargoResult
}

$oldRust = $env:RUSTFLAGS
$oldEncoded = $env:CARGO_ENCODED_RUSTFLAGS
$oldNative = $env:_CL_
$oldCargo = $env:CARGO_HOME
try {
    $env:CARGO_HOME = $cargoDir + '\'
    $roots = @(Get-InstallerBuildRoots $project)
    if ($roots -cnotcontains $cargoDir -or $roots -cnotcontains $project) {
        throw 'Custom Cargo or project directory missing.'
    }
    $env:CARGO_HOME = '..\cache'
    if ((Get-InstallerBuildRoots $project) -cnotcontains "$profileRoot\cache") {
        throw 'Relative Cargo home was not resolved from the project.'
    }

    $env:_CL_ = '/DTEST'
    $env:RUSTFLAGS = '-C opt-level=3'
    $env:CARGO_ENCODED_RUSTFLAGS = $null
    $initialFlags = @('-C', 'opt-level=3')
    $cargoResult = 0
    Invoke-InstallerCargo $testRoots @('build', '--target-dir', $project)
    if ($null -ne $env:CARGO_ENCODED_RUSTFLAGS -or $env:_CL_ -cne '/DTEST') {
        throw 'Compiler flags leaked after success.'
    }
    $initialFlags = @('--cfg', 'example="with spaces"')
    $env:CARGO_ENCODED_RUSTFLAGS = $initialFlags -join [char]31
    $cargoResult = 42
    try {
        Invoke-InstallerCargo $testRoots @('build', '--target-dir', $project)
        throw 'Expected the Cargo error to propagate.'
    } catch {
        if ($_.Exception.Message -cne 'cargo build failed (exit code 42)') { throw }
    }
    if ($env:CARGO_ENCODED_RUSTFLAGS -cne ($initialFlags -join [char]31) -or $env:_CL_ -cne '/DTEST') {
        throw 'Compiler flags leaked after failure.'
    }
    Write-Output 'Cargo roots, argument boundaries, flag precedence and restoration passed.'
} finally {
    $env:RUSTFLAGS = $oldRust
    $env:CARGO_ENCODED_RUSTFLAGS = $oldEncoded
    $env:_CL_ = $oldNative
    $env:CARGO_HOME = $oldCargo
}

# Keep source locations useful in diagnostics without shipping local build paths.
function Get-InstallerBuildRoots([string]$RepoRoot) {
    $profileDir = [Environment]::GetFolderPath('UserProfile')
    $cargoHome = if ($env:CARGO_HOME) {
        [IO.Path]::GetFullPath([IO.Path]::Combine($RepoRoot, $env:CARGO_HOME))
    } else {
        Join-Path $profileDir '.cargo'
    }

    @($profileDir, $env:USERPROFILE, $cargoHome, $RepoRoot) |
        Where-Object { $_ -and $_ -ne [IO.Path]::GetPathRoot($_) } |
        ForEach-Object { $_.TrimEnd('\', '/') } |
        Select-Object -Unique | Sort-Object Length
}

function Invoke-InstallerCargo([string[]]$Roots, [string[]]$CargoArguments) {
    $savedRustFlags = $env:CARGO_ENCODED_RUSTFLAGS
    $savedClFlags = $env:_CL_
    $flags = @()
    if ($savedRustFlags) {
        $flags += $savedRustFlags
    } elseif ($null -eq $savedRustFlags) {
        foreach ($value in @($env:RUSTFLAGS, $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS, $env:CARGO_BUILD_RUSTFLAGS)) {
            if ($null -ne $value) {
                if ($value.Trim()) { $flags += $value.Trim() -split '\s+' }
                break
            }
        }
    }
    $flags += '--remap-path-scope=object'
    $clFlags = $savedClFlags
    foreach ($root in $Roots) {
        # rustc uses the last matching prefix; MSVC uses the first. Trim the
        # most specific root in both, including __FILE__ in native assertions.
        $flags += "--remap-path-prefix=$root=."
        $clFlags = "/d1trimfile:`"$root`" " + $clFlags
    }
    try {
        # Unit separators preserve individual rustc arguments containing spaces.
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        $env:_CL_ = $clFlags
        cargo @CargoArguments
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit code $LASTEXITCODE)" }
    } finally {
        $env:CARGO_ENCODED_RUSTFLAGS = $savedRustFlags
        $env:_CL_ = $savedClFlags
    }
}

function Assert-NoInstallerBuildPaths([IO.Stream]$Stream, [string[]]$Roots, [string]$Name) {
    $prefixes = foreach ($root in $Roots) {
        $root.Replace('/', '\').Replace('\\', '\').ToUpperInvariant()
    }
    # Cover both escaped separators and multibyte characters across reads.
    [int]$overlap = 4 * ($Roots | Measure-Object -Property Length -Maximum).Maximum
    $buffer = [byte[]]::new(1MB + $overlap)
    $keep = 0
    while (($read = $Stream.Read($buffer, $keep, 1MB)) -gt 0) {
        $size = $keep + $read
        # A wide string in a binary can start at either byte alignment.
        $blocks = @(
            [Text.Encoding]::UTF8.GetString($buffer, 0, $size)
            [Text.Encoding]::Unicode.GetString($buffer, 0, $size)
            [Text.Encoding]::Unicode.GetString($buffer, 1, $size - 1)
        )
        foreach ($block in $blocks) {
            $text = $block.Replace('/', '\').Replace('\\', '\').ToUpperInvariant()
            foreach ($prefix in $prefixes) {
                if ($text.Contains($prefix)) {
                    throw "Local build path found in $Name. Check compiler flags and rebuild without -SkipBuild."
                }
            }
        }
        $keep = [Math]::Min($size, $overlap)
        [Array]::Copy($buffer, $size - $keep, $buffer, 0, $keep)
    }
}

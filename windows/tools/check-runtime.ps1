param([string]$Launcher = "$PSScriptRoot/../source/target/release/warp-unblock.exe",
      [string]$Bin = "$PSScriptRoot/../app/bin")
$ErrorActionPreference = 'Stop'

# Check regular and delay-loaded imports. System DLLs and bundled libraries
# such as cygwin1.dll and WinDivert.dll are part of the portable installation.
$files = @(Get-Item -LiteralPath $Launcher) + @(Get-ChildItem -LiteralPath $Bin -Recurse -File -Include *.exe,*.dll)
foreach ($file in $files) {
    $imports = & llvm-readobj --coff-imports $file.FullName
    if ($LASTEXITCODE -ne 0) { throw "Cannot inspect $($file.Name)" }
    $crt = $imports | Where-Object { $_ -match '^\s*Name:\s*(vcruntime\d|msvcp\d|msvcr\d|concrt\d|vcomp\d|ucrtbase|api-ms-win-crt-).*\.dll\s*$' }
    if ($crt) { throw "$($file.Name) requires a dynamic runtime: $($crt -join ', ')" }
    Write-Output "OK  $($file.Name)"
}

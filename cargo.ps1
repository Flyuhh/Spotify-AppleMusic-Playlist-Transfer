# Runs cargo with the Rust toolchain kept in .tools, e.g.  .\cargo.ps1 run
# If Visual Studio is not registered with Windows, its C++ tools are added by hand.
$ErrorActionPreference = 'Stop'
$tools = Join-Path $PSScriptRoot '.tools'
$env:RUSTUP_HOME = Join-Path $tools 'rustup'
$env:CARGO_HOME = Join-Path $tools 'cargo'
$env:PATH = "$env:CARGO_HOME\bin;$env:PATH"

if (-not (Get-Command link.exe -ErrorAction SilentlyContinue | Where-Object Source -like '*MSVC*')) {
    $msvc = Get-ChildItem "$env:ProgramFiles\Microsoft Visual Studio\*\*\VC\Tools\MSVC\*", "${env:ProgramFiles(x86)}\Microsoft Visual Studio\*\*\VC\Tools\MSVC\*" -ErrorAction SilentlyContinue |
        Where-Object { Test-Path "$($_.FullName)\bin\Hostx64\x64\link.exe" } | Sort-Object { [version]$_.Name } | Select-Object -Last 1
    $kit = "${env:ProgramFiles(x86)}\Windows Kits\10"
    $sdk = Get-ChildItem "$kit\Lib" -ErrorAction SilentlyContinue |
        Where-Object { Test-Path "$($_.FullName)\um\x64\kernel32.lib" } | Sort-Object { [version]$_.Name } | Select-Object -Last 1
    if ($msvc -and $sdk) {
        $v = $sdk.Name
        $env:PATH = "$($msvc.FullName)\bin\Hostx64\x64;$kit\bin\$v\x64;$env:PATH"
        $env:LIB = "$($msvc.FullName)\lib\x64;$kit\Lib\$v\ucrt\x64;$kit\Lib\$v\um\x64"
        $env:INCLUDE = "$($msvc.FullName)\include;$kit\Include\$v\ucrt;$kit\Include\$v\um;$kit\Include\$v\shared"
    }
}
& "$env:CARGO_HOME\bin\cargo.exe" @args
exit $LASTEXITCODE

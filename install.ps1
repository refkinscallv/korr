# Korr installer for Windows (PowerShell 5+).
#
#   irm https://raw.githubusercontent.com/refkinscallv/korr/main/install.ps1 | iex
#
# Downloads the latest release, installs korr.exe to
# %LOCALAPPDATA%\Programs\Korr, adds it to your user PATH and installs editor
# support (VS Code, VSCodium, Cursor, Windsurf, Sublime Text, Vim, Neovim).
# No administrator rights needed, and nothing else is required: korr.exe has no
# runtime dependencies. Git is optional (only the package manager uses it); the
# script offers to install it with winget.
#
# Options (when running the file directly):
#   .\install.ps1 -Version v0.8.0    a specific release
#   .\install.ps1 -NoEditors         binary only
#   .\install.ps1 -Uninstall         remove korr and the editor support

param(
    [string]$Version = "latest",
    [switch]$NoEditors,
    [switch]$Yes,
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
$repo = "refkinscallv/korr"

if ($Uninstall) {
    $korr = Join-Path $env:LOCALAPPDATA "Programs\Korr\korr.exe"
    if (Test-Path $korr) {
        & $korr setup --uninstall --editors-only
        Remove-Item -Force $korr
        Write-Host "  + removed $korr"
    } else {
        Write-Host "korr is not installed in $korr"
    }
    return
}

$asset = "korr-windows-x86_64.zip"
$url = if ($Version -eq "latest") {
    "https://github.com/$repo/releases/latest/download/$asset"
} else {
    "https://github.com/$repo/releases/download/$Version/$asset"
}

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("korr-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    Write-Host "Downloading $asset ($Version)"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile (Join-Path $tmp $asset)
    Expand-Archive -Force (Join-Path $tmp $asset) $tmp
    $setupArgs = @("setup")
    if ($NoEditors) { $setupArgs += "--no-editors" }
    & (Join-Path $tmp "korr.exe") @setupArgs
    if ($LASTEXITCODE -ne 0) { throw "korr setup failed" }
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}

# Optional: Git for packages (korr add / korr install).
if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
    Write-Host ""
    Write-Host "Optional: Git is not installed (needed for packages: korr add, korr install)."
    if (Get-Command winget -ErrorAction SilentlyContinue) {
        $answer = if ($Yes) { "y" } else { Read-Host "Install Git with winget? [Y/n]" }
        if ($answer -eq "" -or $answer -match "^[yY]") {
            winget install --id Git.Git -e --source winget --accept-package-agreements --accept-source-agreements
        }
    } else {
        Write-Host "  Install it from https://git-scm.com/download/win"
    }
}

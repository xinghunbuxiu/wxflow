param(
    [string]$ProjectRoot = "D:\wxflow",
    [string]$TargetRoot = "D:\wxflow-target",
    [switch]$ChecksOnly
)

$ErrorActionPreference = "Stop"
$env:Path = "D:\wxflow-tools\node;D:\wxflow-tools\strawberry-perl\perl\bin;$env:Path"
$env:CARGO_TARGET_DIR = $TargetRoot

function Invoke-Checked {
    param(
        [string]$Label,
        [scriptblock]$Command
    )

    Write-Output "--- $Label ---"
    & $Command
    if ($LASTEXITCODE -ne 0) {
        throw "$Label failed with exit code $LASTEXITCODE."
    }
}

Set-Location $ProjectRoot
Write-Output "Project: $ProjectRoot"
Write-Output "Target:  $TargetRoot"
Write-Output "Node:    $(node --version)"
Write-Output "npm:     $(npm.cmd --version)"
Write-Output "Rust:    $(rustc --version)"
Write-Output "Perl:    $((perl --version | Select-String 'This is perl').Line.Trim())"

Invoke-Checked "Install frontend dependencies" { npm.cmd install --no-audit --no-fund }
Invoke-Checked "Check frontend" { npm.cmd run build }
Invoke-Checked "Check desktop backend" { cargo check -p wxflow-desktop --all-targets }
Invoke-Checked "Check MCP server" { cargo check -p wxflow-mcp --all-targets }

if (-not $ChecksOnly) {
    Invoke-Checked "Build Windows installers" { npm.cmd run tauri build }
    Write-Output "--- INSTALLERS ---"
    Get-ChildItem `
        (Join-Path $TargetRoot "release\bundle\msi\*.msi"), `
        (Join-Path $TargetRoot "release\bundle\nsis\*.exe") `
        -ErrorAction SilentlyContinue |
        Select-Object FullName, Length, LastWriteTime |
        Format-Table -AutoSize
}

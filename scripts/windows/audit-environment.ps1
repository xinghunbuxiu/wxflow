$ErrorActionPreference = "SilentlyContinue"

Write-Output "--- SYSTEM ---"
Get-CimInstance Win32_OperatingSystem |
    Select-Object Caption, Version, OSArchitecture |
    Format-List
Get-PSDrive C | Select-Object Used, Free | Format-List

Write-Output "--- RUST ---"
rustc -vV
rustup show active-toolchain

Write-Output "--- BUILD TOOLS ---"
$vswhere = @(
    "C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe",
    "C:\Program Files\Microsoft Visual Studio\Installer\vswhere.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if ($vswhere) {
    & $vswhere -all -products * -format json
} else {
    Write-Output "vswhere=MISSING"
}

Get-ChildItem `
    "C:\Program Files\Microsoft Visual Studio", `
    "C:\Program Files (x86)\Microsoft Visual Studio" `
    -Recurse -Filter cl.exe -ErrorAction SilentlyContinue |
    Select-Object -ExpandProperty FullName

Write-Output "--- INSTALLED APPS ---"
$uninstallKeys = @(
    "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*"
)
Get-ItemProperty $uninstallKeys |
    Where-Object {
        $_.DisplayName -match "Visual Studio|Build Tools|Microsoft Visual C\+\+|微信|WeChat|Weixin|Node.js"
    } |
    Select-Object DisplayName, DisplayVersion, InstallLocation |
    Sort-Object DisplayName -Unique |
    Format-Table -AutoSize

Write-Output "--- WEBVIEW2 ---"
Get-ItemProperty "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\*" |
    Where-Object { $_.name -like "*WebView2*" } |
    Select-Object name, pv |
    Format-Table -AutoSize

Write-Output "--- WECHAT ---"
Get-Process WeChat, Weixin -ErrorAction SilentlyContinue |
    Select-Object Id, Path, MainWindowTitle |
    Format-Table -AutoSize
Get-ChildItem `
    "C:\Program Files", `
    "C:\Program Files (x86)", `
    "C:\Users\admin\AppData\Local", `
    "C:\Users\admin\AppData\Roaming" `
    -Recurse -Include WeChat.exe, Weixin.exe -ErrorAction SilentlyContinue |
    Select-Object -First 20 FullName, @{Name = "Version"; Expression = { $_.VersionInfo.FileVersion }} |
    Format-Table -AutoSize

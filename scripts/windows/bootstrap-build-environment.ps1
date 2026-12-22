param(
    [string]$ToolsRoot = "D:\wxflow-tools"
)

$ErrorActionPreference = "Stop"
$nodeRoot = Join-Path $ToolsRoot "node"
$nodeExe = Join-Path $nodeRoot "node.exe"
$perlRoot = Join-Path $ToolsRoot "strawberry-perl"
$perlBin = Join-Path $perlRoot "perl\bin"
$perlExe = Join-Path $perlBin "perl.exe"

if (Test-Path $nodeExe) {
    $installedVersion = & $nodeExe --version
    if ($installedVersion -like "v22.*") {
        Write-Output "Node.js $installedVersion is already installed at $nodeRoot"
    } else {
        throw "A non-Node.js-22 installation already exists at $nodeRoot ($installedVersion)."
    }
} else {
    New-Item -ItemType Directory -Force -Path $ToolsRoot | Out-Null
    $releases = Invoke-RestMethod "https://nodejs.org/dist/index.json"
    $release = @($releases) |
        Where-Object {
            $_.version -like "v22.*" -and $_.files -contains "win-x64-zip"
        } |
        Select-Object -First 1

    if (-not $release) {
        throw "Could not resolve the latest official Node.js 22 Windows x64 release."
    }

    $archiveName = "node-$($release.version)-win-x64.zip"
    $archivePath = Join-Path $env:TEMP $archiveName
    $extractRoot = Join-Path $env:TEMP "wxflow-node-$($release.version)"
    $downloadUrl = "https://nodejs.org/dist/$($release.version)/$archiveName"

    Write-Output "Downloading $downloadUrl"
    Invoke-WebRequest $downloadUrl -OutFile $archivePath
    if (Test-Path $extractRoot) {
        Remove-Item -Recurse -Force $extractRoot
    }
    Expand-Archive $archivePath -DestinationPath $extractRoot
    Move-Item (Join-Path $extractRoot "node-$($release.version)-win-x64") $nodeRoot
    Remove-Item -Force $archivePath
    Remove-Item -Recurse -Force $extractRoot
}

if (Test-Path $perlExe) {
    Write-Output "Strawberry Perl $(& $perlExe --version | Select-String 'This is perl') is already installed at $perlRoot"
} else {
    $perlReleases = Invoke-RestMethod "https://strawberryperl.com/releases.json"
    $perlRelease = @($perlReleases) |
        Where-Object {
            $_.archname -eq "MSWin32-x64-multi-thread" -and $_.edition.portable.url
        } |
        Select-Object -First 1

    if (-not $perlRelease) {
        throw "Could not resolve the latest official Strawberry Perl portable x64 release."
    }

    $perlArchive = Join-Path $ToolsRoot "strawberry-perl-portable.zip"
    $expectedHash = $perlRelease.edition.portable.sha256.ToLowerInvariant()
    $cachedHash = if (Test-Path $perlArchive) {
        (Get-FileHash $perlArchive -Algorithm SHA256).Hash.ToLowerInvariant()
    } else {
        ""
    }
    if ($cachedHash -ne $expectedHash) {
        Write-Output "Downloading Strawberry Perl $($perlRelease.version)"
        Invoke-WebRequest $perlRelease.edition.portable.url -OutFile $perlArchive
    } else {
        Write-Output "Using the verified cached Strawberry Perl $($perlRelease.version) archive"
    }
    $actualHash = (Get-FileHash $perlArchive -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "Strawberry Perl archive checksum mismatch."
    }
    New-Item -ItemType Directory -Force -Path $perlRoot | Out-Null
    & tar.exe -xf $perlArchive -C $perlRoot perl/bin perl/lib
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $perlExe)) {
        throw "Could not extract the minimal Strawberry Perl runtime."
    }
    Remove-Item -Force $perlArchive
}

$requiredPathEntries = @(
    $nodeRoot,
    $perlBin
)
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
$pathEntries = @($userPath -split ";" | Where-Object { $_ })
foreach ($requiredEntry in $requiredPathEntries) {
    if ($pathEntries -notcontains $requiredEntry) {
        $pathEntries = @($requiredEntry) + $pathEntries
    }
}
[Environment]::SetEnvironmentVariable("Path", ($pathEntries -join ";"), "User")

$env:Path = "$($requiredPathEntries -join ';');$env:Path"
node --version
npm --version
perl --version | Select-Object -First 2

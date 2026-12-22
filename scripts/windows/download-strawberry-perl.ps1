param(
    [string]$Destination = "D:\wxflow-tools\strawberry-perl-portable.zip",
    [string]$ProxyBase = "https://gh-proxy.com/",
    [int]$Parallelism = 8
)

$ErrorActionPreference = "Stop"
$sourceUrl = "https://github.com/StrawberryPerl/Perl-Dist-Strawberry/releases/download/SP_54051_64bit/strawberry-perl-5.40.5.1-64bit-portable.zip"
$downloadUrl = "$ProxyBase$sourceUrl"
$expectedLength = 304297789L
$expectedHash = "6619fe7eeef921ccddb4aac3972fb602a0c690a3074205b863ade998d7bc79a6"
$chunkSize = 8MB
$partsRoot = Join-Path $env:TEMP "wxflow-strawberry-perl-parts"

New-Item -ItemType Directory -Force (Split-Path $Destination) | Out-Null
New-Item -ItemType Directory -Force $partsRoot | Out-Null

$chunks = @()
for ($start = 0L; $start -lt $expectedLength; $start += $chunkSize) {
    $end = [Math]::Min($start + $chunkSize - 1, $expectedLength - 1)
    $index = [int]($start / $chunkSize)
    $chunks += [PSCustomObject]@{
        Index = $index
        Start = $start
        End = $end
        Length = $end - $start + 1
        Path = Join-Path $partsRoot ("part-{0:D4}" -f $index)
    }
}

$pending = @()
foreach ($chunk in $chunks) {
    if ((Test-Path $chunk.Path) -and (Get-Item $chunk.Path).Length -eq $chunk.Length) {
        Write-Output "Chunk $($chunk.Index + 1)/$($chunks.Count) already complete"
    } else {
        $pending += $chunk
    }
}

for ($offset = 0; $offset -lt $pending.Count; $offset += $Parallelism) {
    $last = [Math]::Min($offset + $Parallelism - 1, $pending.Count - 1)
    $batch = @($pending[$offset..$last])
    $jobs = @()

    foreach ($chunk in $batch) {
        Remove-Item -Force $chunk.Path -ErrorAction SilentlyContinue
        $job = Start-Job -ScriptBlock {
            param($Start, $End, $Path, $Url)
            & curl.exe -fL -sS --retry 10 --retry-all-errors --retry-delay 2 `
                --connect-timeout 20 --max-time 120 --speed-time 20 --speed-limit 1024 `
                -r "$Start-$End" -o $Path $Url
            if ($LASTEXITCODE -ne 0) {
                throw "curl.exe failed with exit code $LASTEXITCODE"
            }
        } -ArgumentList $chunk.Start, $chunk.End, $chunk.Path, $downloadUrl
        $jobs += [PSCustomObject]@{ Job = $job; Chunk = $chunk }
    }

    Wait-Job ($jobs | ForEach-Object { $_.Job }) | Out-Null
    foreach ($item in $jobs) {
        try {
            Receive-Job $item.Job -ErrorAction SilentlyContinue | Out-Null
        } finally {
            Remove-Job $item.Job -Force
        }
        if (-not (Test-Path $item.Chunk.Path) -or (Get-Item $item.Chunk.Path).Length -ne $item.Chunk.Length) {
            throw "Chunk $($item.Chunk.Index) has an unexpected length."
        }
        Write-Output "Chunk $($item.Chunk.Index + 1)/$($chunks.Count) complete"
    }
}

$output = [System.IO.File]::Create($Destination)
try {
    foreach ($chunk in $chunks) {
        $input = [System.IO.File]::OpenRead($chunk.Path)
        try {
            $input.CopyTo($output)
        } finally {
            $input.Dispose()
        }
    }
} finally {
    $output.Dispose()
}

$actualHash = (Get-FileHash $Destination -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualHash -ne $expectedHash) {
    throw "Combined Strawberry Perl archive checksum mismatch: $actualHash"
}

Remove-Item -Recurse -Force $partsRoot
Write-Output "Verified Strawberry Perl archive: $Destination"

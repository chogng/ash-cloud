# Windows PowerShell 5.1 and PowerShell 7. Run as the current user.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    if ($arch -ne 'AMD64') { throw "Ash Cloud requires Windows x64. Detected $arch." }
    $bin = if ($env:ASH_CLOUD_BIN_DIR) { $env:ASH_CLOUD_BIN_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\ash-cloud\bin' }
    if ($bin -notmatch '^[A-Za-z]:[\\/]' -or $bin.Contains(';')) { throw 'Expected an absolute local bin directory' }
    $exe = Join-Path $bin 'ash-cloud.exe'
    if (Test-Path -LiteralPath $exe) { throw "$exe already exists. Use ash-cloud update." }
    $null = [IO.Directory]::CreateDirectory($bin)
    $tmp = Join-Path $bin ('.staging-' + [Guid]::NewGuid().ToString('N'))
    $null = [IO.Directory]::CreateDirectory($tmp)
    try {
        $releases = 'https://github.com/chogng/ash-cloud/releases'
        $version = $env:ASH_CLOUD_VERSION
        if (!$version) {
            Invoke-WebRequest -UseBasicParsing -Uri "$releases/latest/download/version.txt" -OutFile "$tmp\version.txt"
            $version = (Get-Content -LiteralPath "$tmp\version.txt" -Raw).Trim()
        }
        $version = $version -creplace '^v', ''
        if ($version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+\z') { throw 'Expected X.Y.Z' }
        $base = "$releases/download/v$version"
        $name = 'ash-cloud-windows-x64.zip'
        Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile "$tmp\sums"
        Invoke-WebRequest -UseBasicParsing -Uri "$base/$name" -OutFile "$tmp\$name"
        $hasher = [Security.Cryptography.SHA256]::Create()
        try {
            $bytes = $hasher.ComputeHash([IO.File]::ReadAllBytes("$tmp\$name"))
            $sha = [BitConverter]::ToString($bytes).Replace('-', '')
        } finally {
            $hasher.Dispose()
        }
        $entries = @(Get-Content -LiteralPath "$tmp\sums" | Where-Object { $_.EndsWith("  $name") })
        if ($entries.Count -ne 1 -or $entries[0] -ne "$sha  $name") { throw 'SHA-256 verification failed' }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory("$tmp\$name", "$tmp\release")
        $candidate = "$tmp\release\ash-cloud.exe"
        $actual = & $candidate --version
        if ($LASTEXITCODE -ne 0 -or $actual -ne "ash-cloud $version") { throw 'Unexpected binary version' }
        [IO.File]::Move($candidate, $exe)
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (!$env:ASH_CLOUD_BIN_DIR -and ($userPath -split ';') -notcontains $bin) {
            [Environment]::SetEnvironmentVariable('Path', ("$userPath;$bin").TrimStart(';'), 'User')
        }
        if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$bin;$env:Path" }
        Write-Host "Installed ash-cloud $version at $exe"
        Write-Host 'Start on a trusted LAN with: ash-cloud up'
    } finally {
        Remove-Item -LiteralPath $tmp -Force -Recurse
    }
}

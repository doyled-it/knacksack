$ErrorActionPreference = 'Stop'
$installer = Join-Path $PSScriptRoot 'install.ps1'
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('knacksack-test-' + [Guid]::NewGuid())
$releaseRoot = Join-Path $scratch 'releases'
$shell = (Get-Process -Id $PID).Path

function New-Release($Version, $Target) {
    $name = "knacksack-$Version-$Target"
    $payload = Join-Path $scratch $name
    $release = Join-Path $releaseRoot "download/v$Version"
    $null = New-Item -ItemType Directory -Path $payload, $release -Force
    Set-Content -LiteralPath (Join-Path $payload 'ks.exe') -Value "ks $Version" -Encoding Ascii
    Set-Content -LiteralPath (Join-Path $payload 'knacksack.exe') -Value "knacksack $Version" -Encoding Ascii
    Set-Content -LiteralPath (Join-Path $payload 'LICENSE') -Value 'Test license' -Encoding Ascii
    Set-Content -LiteralPath (Join-Path $payload 'README.md') -Value 'Test release' -Encoding Ascii
    Set-Content -LiteralPath (Join-Path $payload 'THIRD-PARTY-NOTICES.md') -Value 'Test notices' -Encoding Ascii
    $archive = Join-Path $release "$name.zip"
    Compress-Archive -LiteralPath $payload -DestinationPath $archive
    $hash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath (Join-Path $release 'SHA256SUMS') -Value "$hash  $name.zip" -Encoding Ascii
    $archive
}

function Invoke-Installer($Destination, $Version = '1.2.3', $Architecture = 'AMD64', [switch]$OnPath,
    [switch]$WithoutHashTool, $Base = [Uri]::new($releaseRoot).AbsoluteUri, [switch]$ViaExpression) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $shell
    $info.Arguments = '-NoProfile -NonInteractive -File "' + $installer + '" -NoModifyPath'
    if ($WithoutHashTool) {
        $wrapper = Join-Path $scratch 'without-hash.ps1'
        Set-Content -LiteralPath $wrapper -Value @'
function Get-FileHash { throw 'Get-FileHash unavailable' }
& (Join-Path $env:KS_TEST_SCRIPT_DIR 'install.ps1') -NoModifyPath
exit $LASTEXITCODE
'@
        $info.Arguments = '-NoProfile -NonInteractive -File "' + $wrapper + '"'
    }
    if ($ViaExpression) {
        $wrapper = Join-Path $scratch 'via-expression.ps1'
        Set-Content -LiteralPath $wrapper -Value @'
$ErrorActionPreference = 'Continue'
Get-Content -LiteralPath (Join-Path $env:KS_TEST_SCRIPT_DIR 'install.ps1') -Raw | Invoke-Expression
if ($ErrorActionPreference -ne 'Continue' -or (Get-Variable defaultBase -ErrorAction Ignore) -or
    (Get-Command Write-Status -ErrorAction Ignore)) {
    [Console]::Error.WriteLine('The installer changed the caller scope.')
    exit 1
}
'@
        $info.Arguments = '-NoProfile -NonInteractive -File "' + $wrapper + '"'
    }
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.EnvironmentVariables.Clear()
    foreach ($name in 'SystemRoot', 'SystemDrive', 'ComSpec', 'WINDIR') {
        $value = [Environment]::GetEnvironmentVariable($name)
        if ($value) { $info.EnvironmentVariables[$name] = $value }
    }
    $info.EnvironmentVariables['HOME'] = $scratch
    $info.EnvironmentVariables['USERPROFILE'] = $scratch
    $info.EnvironmentVariables['APPDATA'] = $scratch
    $info.EnvironmentVariables['LOCALAPPDATA'] = $scratch
    $info.EnvironmentVariables['TEMP'] = $scratch
    $info.EnvironmentVariables['TMP'] = $scratch
    $info.EnvironmentVariables['TMPDIR'] = $scratch
    $info.EnvironmentVariables['NO_COLOR'] = '1'
    $info.EnvironmentVariables['PATH'] = if ($OnPath) { $Destination } else { $scratch }
    if ([IO.Path]::DirectorySeparatorChar -eq '/') {
        $info.EnvironmentVariables['Path'] = $info.EnvironmentVariables['PATH']
    }
    $info.EnvironmentVariables['PROCESSOR_ARCHITECTURE'] = $Architecture
    $info.EnvironmentVariables['KS_RELEASE_BASE_URL'] = $Base
    $info.EnvironmentVariables['KS_INSTALL_DIR'] = $Destination
    $info.EnvironmentVariables['KS_VERSION'] = $Version
    $info.EnvironmentVariables['KS_TEST_SCRIPT_DIR'] = $PSScriptRoot
    $process = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        [pscustomobject]@{ Code = $process.ExitCode; Out = $stdout.Result; Err = $stderr.Result }
    } finally {
        $process.Dispose()
    }
}

function Assert-Test($Condition, $Message) {
    if (!$Condition) { throw "FAIL: $Message`n$($result.Out)$($result.Err)" }
}

try {
    $archive = New-Release '1.2.3' 'x86_64-pc-windows-msvc'
    $null = New-Release '2.0.0' 'aarch64-pc-windows-msvc'
    $dest = Join-Path $scratch 'install space'
    $result = Invoke-Installer $dest
    Assert-Test ($result.Code -eq 0) 'success'
    foreach ($name in 'ks', 'knacksack') {
        $content = Get-Content -LiteralPath (Join-Path $dest "$name.exe")
        Assert-Test ($content -ceq "$name 1.2.3") "installed $name.exe"
    }
    Assert-Test (!$result.Out -and $result.Err -match '(?m)^Installed knacksack 1\.2\.3') 'success output'
    'PASS: success'

    Assert-Test ($result.Err -match '\$env:Path') 'PATH hint'
    $result = Invoke-Installer $dest -OnPath
    Assert-Test ($result.Code -eq 0 -and $result.Err -notmatch '\$env:Path') 'already on PATH'
    'PASS: PATH hint'

    $result = Invoke-Installer $dest 'v2.0.0' 'ARM64'
    Assert-Test ($result.Code -eq 0) 'version pin'
    Assert-Test ((Get-Content -LiteralPath (Join-Path $dest 'ks.exe')) -ceq 'ks 2.0.0') 'pinned version'
    'PASS: KS_VERSION pin'

    $dest = Join-Path $scratch "stale 'install"
    $null = New-Item -ItemType Directory -Path $dest
    $stale = Join-Path $dest '.knacksack-install.lock'
    $null = New-Item -ItemType File -Path $stale
    $result = Invoke-Installer $dest
    $quoted = $stale.Replace("'", "''")
    Assert-Test ($result.Code -eq 1 -and $result.Err.Contains("Remove-Item -LiteralPath '$quoted' -Force")) 'stale lock removal command'
    Assert-Test (Test-Path -LiteralPath $stale) 'stale lock was removed'
    'PASS: stale lock diagnostic names the removal command'

    foreach ($base in 'https://example.invalid/releases', 'http://localhost.example.invalid/releases',
        'http://localhost:80@example.invalid/releases', 'https://127.0.0.1:bad/releases') {
        $result = Invoke-Installer $dest -Base $base
        Assert-Test ($result.Code -eq 1 -and $result.Err -match '(?m)^error: unsupported release URL') "invalid fixture base: $base"
    }
    'PASS: invalid release base URLs are rejected'

    $result = Invoke-Installer $dest -Base 'http://localhost.example.invalid/releases' -ViaExpression
    Assert-Test ($result.Code -eq 0 -and $result.Err -match '(?m)^error: unsupported release URL') 'Invoke-Expression caller scope'
    'PASS: Invoke-Expression leaves the caller scope intact'

    Add-Content -LiteralPath $archive -Value 'tamper' -Encoding Ascii
    $dest = Join-Path $scratch 'mismatch'
    $result = Invoke-Installer $dest
    Assert-Test ($result.Code -eq 1 -and $result.Err -match '(?m)^error:.*checksum') 'checksum diagnostic'
    Assert-Test (!(Test-Path (Join-Path $dest 'ks.exe')) -and !(Test-Path (Join-Path $dest 'knacksack.exe'))) 'partial install'
    'PASS: checksum mismatch aborts without installing either binary'

    $result = Invoke-Installer $dest '1.2.3' 'RISCV64'
    Assert-Test ($result.Code -eq 1 -and $result.Err -match '(?m)^error:.*architecture') 'architecture diagnostic'
    'PASS: unknown architecture'

    $result = Invoke-Installer $dest 'v2.0.0' 'ARM64' -WithoutHashTool
    Assert-Test ($result.Code -eq 1 -and $result.Err -match '(?m)^error:.*SHA-256') 'missing hash tool diagnostic'
    Assert-Test (!(Test-Path -LiteralPath $dest)) 'missing hash tool changed the destination'
    'PASS: missing hash tool'

    $dest = Join-Path $scratch 'blocked'
    $null = New-Item -ItemType Directory -Path (Join-Path $dest 'knacksack.exe') -Force
    Set-Content -LiteralPath (Join-Path $dest 'ks.exe') -Value 'previous install' -Encoding Ascii
    $result = Invoke-Installer $dest 'v2.0.0' 'ARM64'
    Assert-Test ($result.Code -eq 1) 'blocked replacement succeeded'
    Assert-Test ((Get-Content -LiteralPath (Join-Path $dest 'ks.exe')) -ceq 'previous install') 'previous install changed'
    Assert-Test (Test-Path -LiteralPath (Join-Path $dest 'knacksack.exe') -PathType Container) 'existing directory removed'
    'PASS: blocked replacement preserves existing files'

    $dest = Join-Path $scratch 'rollback'
    $null = New-Item -ItemType Directory -Path (Join-Path $dest 'knacksack.exe.old') -Force
    Set-Content -LiteralPath (Join-Path $dest 'ks.exe') -Value 'previous ks' -Encoding Ascii
    Set-Content -LiteralPath (Join-Path $dest 'knacksack.exe') -Value 'previous knacksack' -Encoding Ascii
    $result = Invoke-Installer $dest 'v2.0.0' 'ARM64'
    Assert-Test ($result.Code -eq 1) 'failed move succeeded'
    Assert-Test ((Get-Content -LiteralPath (Join-Path $dest 'ks.exe')) -ceq 'previous ks') 'ks was not restored'
    Assert-Test ((Get-Content -LiteralPath (Join-Path $dest 'knacksack.exe')) -ceq 'previous knacksack') 'knacksack was not restored'
    Assert-Test (!(Test-Path -LiteralPath (Join-Path $dest '.knacksack-install.lock'))) 'installation lock was not removed'
    'PASS: failed second move rolls back both binaries'
} finally {
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}

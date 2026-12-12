[CmdletBinding()]
param(
    [switch]$NoModifyPath,
    [Alias('h')][switch]$Help
)

# The call operator gives Invoke-Expression the same isolation as running this file.
& {
    param($NoModifyPath, $Help, $ScriptPath)

    $previousErrorActionPreference = $ErrorActionPreference
    $defaultBase = 'https://github.com/doyled-it/knacksack/releases'
    $color = -not [Console]::IsOutputRedirected -and -not [Console]::IsErrorRedirected -and
        ![Environment]::GetEnvironmentVariable('NO_COLOR') -and $Host.UI.SupportsVirtualTerminal
    $green = $red = $reset = ''
    if ($color) {
        $escape = [char]27
        $green = "$escape[1;32m"
        $red = "$escape[1;31m"
        $reset = "$escape[0m"
    }

    function Write-Status($Verb, $Message) {
        [Console]::Error.WriteLine("$green$Verb$reset $Message")
    }

    function Stop-Install($Headline, $Cause, $NextStep) {
        $message = "${red}error:${reset} $Headline"
        if ($Cause) { $message += "`n  cause: $Cause" }
        if ($NextStep) { $message += "`n  help: $NextStep" }
        throw $message
    }

    function Assert-RequestUri([Uri]$Uri) {
        if (!$Uri.IsAbsoluteUri -or ($Uri.Scheme -ne 'https' -and
            !($allowLoopback -and $Uri.Scheme -eq 'http' -and $Uri.Host -in '127.0.0.1', 'localhost' -and !$Uri.UserInfo))) {
            Stop-Install 'unsupported release URL' "$Uri must use HTTPS or a local fixture URL" `
                'run Remove-Item Env:KS_RELEASE_BASE_URL to restore the default release URL'
        }
    }

    # Inspect each redirect before issuing another request.
    function Invoke-ReleaseRequest([Uri]$Uri) {
        Assert-RequestUri $Uri
        $client.GetAsync($Uri).GetAwaiter().GetResult()
    }

    function Get-Redirect($Response, [Uri]$Source) {
        if ([int]$Response.StatusCode -notin 301, 302, 303, 307, 308 -or !$Response.Headers.Location) {
            throw "HTTP $([int]$Response.StatusCode) from $Source"
        }
        $uri = [Uri]::new($Source, $Response.Headers.Location)
        Assert-RequestUri $uri
        $uri
    }

    function Save-ReleaseAsset([Uri]$Uri, $Destination) {
        if ($fileBase -and $Uri.IsFile -and !$Uri.IsUnc -and !$Uri.Host) {
            [IO.File]::Copy($Uri.LocalPath, $Destination)
            return
        }
        for ($i = 0; $i -lt 10; $i++) {
            $response = Invoke-ReleaseRequest $Uri
            try {
                if ($response.IsSuccessStatusCode) {
                    $stream = [IO.File]::Create($Destination)
                    try { $null = $response.Content.CopyToAsync($stream).GetAwaiter().GetResult() }
                    finally { $stream.Dispose() }
                    return
                }
                $Uri = Get-Redirect $response $Uri
            } finally {
                $response.Dispose()
            }
        }
        throw "Too many redirects while downloading $Uri"
    }

    function Test-PathEntry($PathValue, $Directory) {
        foreach ($entry in $PathValue -split ';') {
            if ([Environment]::ExpandEnvironmentVariables($entry.Trim('"')).TrimEnd('\', '/') -eq $Directory.TrimEnd('\', '/')) {
                return $true
            }
        }
        return $false
    }

    function Add-UserPath($Directory) {
        # Read and write the raw value to preserve references such as %USERPROFILE%.
        $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
        try {
            $value = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            if (Test-PathEntry $value $Directory) { return }
            $kind = if ($key.GetValueNames() -icontains 'Path') {
                $key.GetValueKind('Path')
            } else {
                [Microsoft.Win32.RegistryValueKind]::ExpandString
            }
            $value = if ($value) { $value.TrimEnd(';') + ';' + $Directory } else { $Directory }
            $key.SetValue('Path', $value, $kind)
        } finally {
            $key.Dispose()
        }

        try {
            if (!('KnacksackInstall.NativeMethods' -as [type])) {
                Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace KnacksackInstall {
    public static class NativeMethods {
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        public static extern IntPtr SendMessageTimeout(IntPtr window, uint message, UIntPtr wParam,
            string lParam, uint flags, uint timeout, out UIntPtr result);
    }
}
'@
            }
            $result = [UIntPtr]::Zero
            $null = [KnacksackInstall.NativeMethods]::SendMessageTimeout(
                [IntPtr]0xffff, 0x001a, [UIntPtr]::Zero, 'Environment', 2, 1000, [ref]$result)
        } catch {
            [Console]::Error.WriteLine('  Sign out and back in to refresh PATH.')
        }
    }

    if ($Help) {
        'Install ks and knacksack for the current user.'
        'Usage: .\install.ps1 [-NoModifyPath]'
        'Example: $env:KS_VERSION = "1.2.3"; .\install.ps1'
        'Set KS_INSTALL_DIR to choose a destination (default: %LOCALAPPDATA%\knacksack\bin).'
        return
    }

    $client = $null
    $previousTls = $null
    $temp = $null
    $stage = $null
    $lock = $null
    $lockPath = $null
    $committed = $false
    $movedOld = @()
    $movedNew = @()
    $binaries = 'ks.exe', 'knacksack.exe'
    $exitCode = 0

    try {
        $ErrorActionPreference = 'Stop'
        $base = if ($env:KS_RELEASE_BASE_URL) { $env:KS_RELEASE_BASE_URL.TrimEnd('/') } else { $defaultBase }
        $baseUri = $null
        $validBase = [Uri]::TryCreate($base, [UriKind]::Absolute, [ref]$baseUri)
        $fileBase = $validBase -and $base.StartsWith('file:///', [StringComparison]::OrdinalIgnoreCase) -and
            $baseUri.IsFile -and !$baseUri.IsUnc -and !$baseUri.Host
        $allowLoopback = $validBase -and $base -match '\Ahttps?://(?:127\.0\.0\.1|localhost)(?::[0-9]+)?(?:/|\z)'
        if ($base -cne $defaultBase -and !$fileBase -and !$allowLoopback) {
            Stop-Install 'unsupported release URL' 'KS_RELEASE_BASE_URL must use file:/// or HTTP(S) to 127.0.0.1 or localhost' `
                'run Remove-Item Env:KS_RELEASE_BASE_URL to restore the default release URL'
        }

        $arch = $env:PROCESSOR_ARCHITEW6432
        if (!$arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
        if (!$arch) { $arch = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() }
        $target = switch ($arch) {
            { $_ -in 'AMD64', 'X64' } { 'x86_64-pc-windows-msvc'; break }
            'ARM64' { 'aarch64-pc-windows-msvc'; break }
            default { Stop-Install "unsupported architecture: $arch" '' 'run .\install.ps1 on x64 or arm64 Windows' }
        }
        $installDir = if ($env:KS_INSTALL_DIR) { $env:KS_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'knacksack/bin' }
        $installDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($installDir)
        $version = $env:KS_VERSION
        Write-Status Preparing "knacksack for $target"
        if ($fileBase) {
            if (!$version) {
                Stop-Install 'a version is required for a file release URL' 'file URLs do not redirect' `
                    'set $env:KS_VERSION to a version present in the fixture and run .\install.ps1'
            }
        } else {
            Assert-RequestUri $baseUri
            if ($PSVersionTable.PSVersion.Major -eq 5 -and $PSVersionTable.PSVersion.Minor -eq 1) {
                $previousTls = [Net.ServicePointManager]::SecurityProtocol
                [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
            }
            Add-Type -AssemblyName System.Net.Http
            $handler = New-Object Net.Http.HttpClientHandler
            $handler.AllowAutoRedirect = $false
            if ($allowLoopback) { $handler.UseProxy = $false }
            $client = [Net.Http.HttpClient]::new($handler)
            $client.Timeout = [TimeSpan]::FromSeconds(120)
            $client.DefaultRequestHeaders.UserAgent.ParseAdd('knacksack-install')
            if (!$version) {
                try {
                    $response = Invoke-ReleaseRequest "$base/latest"
                    try {
                        $tagUri = Get-Redirect $response "$base/latest"
                        if ($tagUri.AbsolutePath -notmatch '/tag/(v[^/]+)$') { throw "Expected a version tag at $tagUri" }
                        $version = $Matches[1]
                    } finally { $response.Dispose() }
                } catch {
                    Stop-Install 'could not resolve the latest release' $_.Exception.Message `
                        'set $env:KS_VERSION to a published version and run .\install.ps1'
                }
            }
        }
        $version = $version -creplace '^v', ''
        if ($version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?\z') {
            Stop-Install 'invalid release version' $version 'set $env:KS_VERSION to a published version and run .\install.ps1'
        }

        $temp = Join-Path ([IO.Path]::GetTempPath()) ('knacksack-' + [Guid]::NewGuid())
        $null = [IO.Directory]::CreateDirectory($temp)
        $package = "knacksack-$version-$target"
        $archiveName = "$package.zip"
        $archive = Join-Path $temp $archiveName
        $sums = Join-Path $temp 'SHA256SUMS'
        $release = "$base/download/v$version"
        Write-Status Downloading $archiveName
        try {
            Save-ReleaseAsset "$release/$archiveName" $archive
            Save-ReleaseAsset "$release/SHA256SUMS" $sums
        } catch {
            Stop-Install 'could not download the release' $_.Exception.Message `
                'run .\install.ps1 again or set $env:KS_VERSION to a published version'
        }
        $pattern = '^([0-9a-fA-F]{64})  ' + [Regex]::Escape($archiveName) + '$'
        $expected = @(foreach ($line in [IO.File]::ReadLines($sums)) {
            if ($line -cmatch $pattern) { $Matches[1] }
        })
        if ($expected.Count -ne 1) {
            Stop-Install 'could not find a unique checksum' "$archiveName in SHA256SUMS" 'run .\install.ps1 again'
        }
        try {
            $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
        } catch {
            Stop-Install 'could not compute SHA-256' $_.Exception.Message 'run Get-Command Get-FileHash to check the hash tool'
        }
        if ($actual -ne $expected[0]) {
            Stop-Install 'checksum mismatch' "$archiveName did not match SHA256SUMS" `
                'run .\install.ps1 again to download a fresh archive'
        }

        try {
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            $zip = [IO.Compression.ZipFile]::OpenRead($archive)
            try {
                $allowed = "$package/", "$package/ks.exe", "$package/knacksack.exe", "$package/LICENSE",
                    "$package/README.md", "$package/THIRD-PARTY-NOTICES.md"
                $seen = @()
                foreach ($entry in $zip.Entries) {
                    $name = $entry.FullName.Replace('\', '/')
                    if ($name -cnotin $allowed -or $name -cin $seen) { throw "Unexpected archive entry: $name" }
                    $seen += $name
                }
                foreach ($binary in $binaries) {
                    if ("$package/$binary" -cnotin $seen) { throw "Missing archive entry: $package/$binary" }
                }
            } finally { $zip.Dispose() }
            Expand-Archive -LiteralPath $archive -DestinationPath (Join-Path $temp 'unpacked')
        } catch {
            Stop-Install 'could not extract knacksack' $_.Exception.Message 'run .\install.ps1 again'
        }

        try {
            $null = [IO.Directory]::CreateDirectory($installDir)
            $lockPath = Join-Path $installDir '.knacksack-install.lock'
            $lock = [IO.File]::Open($lockPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
            $stage = Join-Path $installDir ('.knacksack-install-' + [Guid]::NewGuid())
            $null = [IO.Directory]::CreateDirectory($stage)
            foreach ($binary in $binaries) {
                $source = Join-Path $temp "unpacked/$package/$binary"
                if ([IO.Directory]::Exists((Join-Path $installDir $binary))) { throw "$binary is a directory" }
                [IO.File]::Copy($source, (Join-Path $stage $binary))
            }
            foreach ($binary in $binaries) {
                $destination = Join-Path $installDir $binary
                $backup = "$destination.old"
                if ([IO.File]::Exists($destination)) {
                    [IO.File]::Delete($backup)
                    # A running executable can be renamed even when it cannot be overwritten.
                    [IO.File]::Move($destination, $backup)
                    $movedOld += $binary
                }
                [IO.File]::Move((Join-Path $stage $binary), $destination)
                $movedNew += $binary
            }
            if (!$NoModifyPath) { Add-UserPath $installDir }
            $committed = $true
        } catch {
            if (!$lock -and $lockPath -and (Test-Path -LiteralPath $lockPath)) {
                $quoted = $lockPath.Replace("'", "''")
                Stop-Install 'could not finish the installation' "$lockPath already exists" `
                    "after any other installer finishes, run Remove-Item -LiteralPath '$quoted' -Force"
            }
            Stop-Install 'could not finish the installation' $_.Exception.Message `
                'set $env:KS_INSTALL_DIR to a writable directory and run .\install.ps1 again'
        }

        Write-Status Installed "knacksack $version in $installDir"
        if (!(Test-PathEntry $env:Path $installDir)) {
            if ($NoModifyPath) {
                $quoted = $installDir.Replace("'", "''")
                [Console]::Error.WriteLine("  Run `$env:Path = '$quoted;' + `$env:Path to use ks in this shell")
            } else {
                [Console]::Error.WriteLine('  Open a new terminal and run ks --version')
            }
        } else {
            [Console]::Error.WriteLine('  Run ks --version')
        }
    } catch {
        $message = $_.Exception.Message
        if ($message -notmatch 'error: ') { $message = "${red}error:${reset} $message" }
        [Console]::Error.WriteLine($message)
        $exitCode = 1
    } finally {
        $ErrorActionPreference = $previousErrorActionPreference
        if ($committed) {
            foreach ($binary in $binaries) {
                try { [IO.File]::Delete((Join-Path $installDir "$binary.old")) } catch { }
            }
        } else {
            foreach ($binary in $binaries) {
                $destination = if ($lock) { Join-Path $installDir $binary }
                try {
                    if ($binary -in $movedNew) { [IO.File]::Delete($destination) }
                    if ($binary -in $movedOld) { [IO.File]::Move("$destination.old", $destination) }
                } catch {
                    [Console]::Error.WriteLine("error: could not restore $binary`n  cause: $($_.Exception.Message)")
                }
            }
        }
        if ($stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
        if ($lock) {
            $lock.Dispose()
            Remove-Item -LiteralPath $lockPath -Force -ErrorAction SilentlyContinue
        }
        if ($temp) { Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue }
        if ($client) { $client.Dispose() }
        if ($null -ne $previousTls) { [Net.ServicePointManager]::SecurityProtocol = $previousTls }
    }

    # Leave the interactive shell open when the installer is evaluated with Invoke-Expression.
    if ($ScriptPath) { exit $exitCode }
} $NoModifyPath $Help $PSCommandPath

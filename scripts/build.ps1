<#
.SYNOPSIS
    Builds LanguaLinker for Android (APK) or the desktop (Windows installer) on this PC and can
    install the APK on a connected phone.

.DESCRIPTION
    The repository lives on an exFAT drive, where `tauri android build` cannot create its jniLibs
    symlink and Cargo fingerprints get locked. So the script builds from an NTFS git worktree
    (default C:\ll-build) that it mirrors from this checkout, with its own Cargo target directory
    (default C:\ll-target):

      1. creates the worktree when it is missing and mirrors the working tree into it (uncommitted
         changes included; .git, target, node_modules and build outputs are left alone);
      2. adds the local dev profile (`opt-level = 1` for the shell crate) to its .cargo/config.toml
         and runs `npm ci` when frontend/package-lock.json changed;
      3. sets up the toolchain environment (JDK 17, Android SDK/NDK, CMake + Ninja and LLVM for
         llama.cpp, limited parallelism for the tight commit limit of this PC);
      4. builds with frontend/scripts/tauri-variant.mjs and copies the result to
         target\builds\ in this checkout;
      5. with -Install (Android): backs up the app's collection from the phone, installs the APK
         with `adb install -r` (progress stays) and checks that the first install time did not
         change.

.PARAMETER Target
    android (debug-signed APK for arm64 phones) or desktop (Windows MSI/NSIS installers).

.PARAMETER Variant
    App variant: dev, beta (default) or release. Variants install side by side.

.PARAMETER Mode
    debug or release. Default: debug for Android (the installed beta is signed with the local
    debug key, a release APK needs a signing config) and release for the desktop.

.PARAMETER Install
    Android only: install the APK on the connected phone after the build.

.PARAMETER InstallOnly
    Android only: skip the build and install the newest APK from target\builds.

.PARAMETER Device
    adb serial of the phone, needed when more than one device is connected.

.PARAMETER SkipBackup
    Do not copy the collection from the phone before installing.

.PARAMETER NoSync
    Build the worktree as it is, without mirroring this checkout into it first.

.PARAMETER Jobs
    Cargo jobs (default 2; more runs out of commit memory on this PC).

.EXAMPLE
    .\scripts\build.ps1 android -Install
    Beta debug APK, installed over the app on the connected phone.

.EXAMPLE
    .\scripts\build.ps1 desktop
    Beta desktop installers (release profile) in target\builds.

.EXAMPLE
    .\scripts\build.ps1 android -InstallOnly -Device RZCY60JXWTM
    Installs the last built APK on the Galaxy.
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet('android', 'desktop')]
    [string]$Target = 'android',
    [ValidateSet('dev', 'beta', 'release')]
    [string]$Variant = 'beta',
    [ValidateSet('debug', 'release')]
    [string]$Mode,
    [switch]$Install,
    [switch]$InstallOnly,
    [string]$Device,
    [switch]$SkipBackup,
    [switch]$NoSync,
    [int]$Jobs = 2,
    [string]$Worktree = 'C:\ll-build',
    [string]$TargetDir = 'C:\ll-target'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$Repo = Split-Path -Parent $PSScriptRoot
$Builds = Join-Path $Repo 'target\builds'
if (-not $Mode) { $Mode = if ($Target -eq 'android') { 'debug' } else { 'release' } }
if (($Install -or $InstallOnly) -and $Target -ne 'android') { throw '-Install and -InstallOnly are for Android only.' }

function Write-Step([string]$Text) { Write-Host "`n==> $Text" -ForegroundColor Cyan }

function Invoke-Native {
    param([string]$File, [string[]]$Arguments, [string]$WorkingDirectory = (Get-Location).Path)
    Push-Location $WorkingDirectory
    try {
        # Out-Host: the tool's output streams to the console instead of becoming a return value.
        & $File @Arguments | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "$File $($Arguments -join ' ') failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

function Get-Git { param([string[]]$Arguments) & git -c safe.directory=* @Arguments 2>$null }

# ------------------------------------------------------------------ worktree

function Sync-Worktree {
    if (-not (Test-Path (Join-Path $Worktree '.git'))) {
        Write-Step "Creating the build worktree $Worktree"
        Push-Location $Repo
        try {
            & git -c safe.directory=* worktree prune
            & git -c safe.directory=* worktree add --detach $Worktree HEAD
            if ($LASTEXITCODE -ne 0) { throw "git worktree add $Worktree failed" }
        } finally { Pop-Location }
    }
    if (-not $NoSync) {
        Write-Step "Mirroring $Repo -> $Worktree"
        $excludeDirs = @(
            '.git', 'target', 'node_modules', 'dist', 'dist-beta', 'dist-release', 'test-results',
            (Join-Path $Repo 'src-tauri\gen\android\.gradle'),
            (Join-Path $Repo 'src-tauri\gen\android\app\build'),
            (Join-Path $Repo 'src-tauri\gen\android\buildSrc\build'),
            (Join-Path $Repo 'src-tauri\gen\android\buildSrc\.gradle')
        )
        # .git in the worktree is a file pointing at the main repository: never mirror over it.
        & robocopy $Repo $Worktree /MIR /NFL /NDL /NJH /NJS /NP /R:1 /W:1 /XD @excludeDirs /XF '.git' | Out-Null
        # robocopy: 0-7 = success (files copied, extra files removed), 8+ = failures.
        if ($LASTEXITCODE -ge 8) { throw "robocopy failed with exit code $LASTEXITCODE" }
        $global:LASTEXITCODE = 0
    }
    # The shell crate at opt-level 3 runs out of memory here; the rest of a debug build is fast.
    $config = Join-Path $Worktree '.cargo\config.toml'
    if (-not (Select-String -Path $config -Pattern '^\[profile\.dev\.package\.langualinker\]' -Quiet)) {
        Add-Content -Path $config -Value "`n[profile.dev.package.langualinker]`nopt-level = 1"
    }
    if (-not (Test-Path (Join-Path $Worktree '.env')) -and (Test-Path (Join-Path $Repo '.env'))) {
        Copy-Item (Join-Path $Repo '.env') (Join-Path $Worktree '.env')
    }
    $lock = Join-Path $Worktree 'frontend\package-lock.json'
    $stamp = Join-Path $Worktree 'frontend\node_modules\.package-lock.sha256'
    $hash = (Get-FileHash $lock -Algorithm SHA256).Hash
    if (-not (Test-Path $stamp) -or (Get-Content $stamp -Raw).Trim() -ne $hash) {
        Write-Step 'npm ci (frontend dependencies changed)'
        Invoke-Native 'npm' @('ci', '--no-audit', '--no-fund') (Join-Path $Worktree 'frontend')
        Set-Content -Path $stamp -Value $hash
    }
}

# ------------------------------------------------------------------ environment

function Find-First([string[]]$Candidates) {
    foreach ($candidate in $Candidates) { if ($candidate -and (Test-Path $candidate)) { return $candidate } }
    return $null
}

function Set-BuildEnvironment {
    $env:CARGO_TARGET_DIR = $TargetDir
    $env:CARGO_BUILD_JOBS = "$Jobs"
    $llvm = Find-First @($env:LIBCLANG_PATH, 'C:\Program Files\LLVM\bin')
    if ($llvm) { $env:LIBCLANG_PATH = $llvm }
    if ($Target -ne 'android') { return }

    $sdk = Find-First @($env:ANDROID_HOME, [Environment]::GetEnvironmentVariable('ANDROID_HOME', 'User'), "$env:LOCALAPPDATA\Android\Sdk")
    if (-not $sdk) { throw 'Android SDK not found: set ANDROID_HOME.' }
    $env:ANDROID_HOME = $sdk
    if (-not $env:NDK_HOME) {
        $ndk = Get-ChildItem (Join-Path $sdk 'ndk') -Directory -ErrorAction SilentlyContinue | Sort-Object Name -Descending | Select-Object -First 1
        if (-not $ndk) { throw "No NDK in $sdk\ndk." }
        $env:NDK_HOME = $ndk.FullName
    }
    $jdk = Find-First @(
        (Get-ChildItem "$env:LOCALAPPDATA\Programs\Temurin" -Directory -Filter 'jdk-17*' -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName),
        (Get-ChildItem "$env:USERPROFILE\.jdks" -Directory -Filter '*17*' -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName),
        $env:JAVA_HOME
    )
    if (-not $jdk) { throw 'JDK 17 not found: set JAVA_HOME.' }
    $env:JAVA_HOME = $jdk
    # llama.cpp (the on-device association engine) needs CMake with Ninja; Visual Studio
    # generators fail for the Android target.
    $cmake = Get-ChildItem (Join-Path $sdk 'cmake') -Directory -ErrorAction SilentlyContinue | Sort-Object Name -Descending | Select-Object -First 1
    $paths = @("$jdk\bin")
    if ($cmake) { $paths += (Join-Path $cmake.FullName 'bin') }
    $env:PATH = ($paths -join ';') + ';' + $env:PATH
    $env:CMAKE_GENERATOR = 'Ninja'
    $env:GRADLE_OPTS = '-Dorg.gradle.daemon=false -Dkotlin.compiler.execution.strategy=in-process'
    if ($Mode -eq 'debug') { $env:CARGO_PROFILE_DEV_OPT_LEVEL = '3' }
}

# ------------------------------------------------------------------ build

function Get-AppVersion {
    (Get-Content (Join-Path $Repo 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json).version
}

function Build-Android {
    Write-Step "Android APK: variant $Variant, profile $Mode"
    $cliArgs = @('scripts/tauri-variant.mjs', $Variant, 'android', 'build', '--apk', '--target', 'aarch64')
    if ($Mode -eq 'debug') { $cliArgs += '--debug' }
    $started = Get-Date
    Invoke-Native 'node' $cliArgs (Join-Path $Worktree 'frontend')
    $apk = Get-ChildItem (Join-Path $Worktree 'src-tauri\gen\android\app\build\outputs\apk') -Recurse -Filter '*.apk' |
        Where-Object { $_.LastWriteTime -ge $started } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $apk) { throw 'The build finished but produced no APK.' }
    New-Item -ItemType Directory -Force $Builds | Out-Null
    $out = Join-Path $Builds ("langualinker-{0}-{1}-{2}-{3}.apk" -f $Variant, (Get-AppVersion), $Mode, (Get-Date -Format 'yyyyMMdd-HHmm'))
    Copy-Item $apk.FullName $out
    # Gradle daemons hold memory after the build even when disabled for the build itself.
    $gradlew = Join-Path $Worktree 'src-tauri\gen\android\gradlew.bat'
    if (Test-Path $gradlew) { & $gradlew --stop 2>$null | Out-Null }
    Write-Host "APK: $out" -ForegroundColor Green
    return $out
}

function Build-Desktop {
    Write-Step "Desktop app: variant $Variant, profile $Mode"
    $cliArgs = @('scripts/tauri-variant.mjs', $Variant, 'build')
    if ($Mode -eq 'debug') { $cliArgs += '--debug' }
    $started = Get-Date
    Invoke-Native 'node' $cliArgs (Join-Path $Worktree 'frontend')
    $bundle = Join-Path $TargetDir "$Mode\bundle"
    $files = Get-ChildItem $bundle -Recurse -Include '*.msi', '*.exe' -ErrorAction SilentlyContinue |
        Where-Object { $_.LastWriteTime -ge $started }
    if (-not $files) { throw "The build finished but left no installer in $bundle." }
    New-Item -ItemType Directory -Force $Builds | Out-Null
    foreach ($file in $files) {
        Copy-Item $file.FullName (Join-Path $Builds $file.Name)
        Write-Host "Installer: $(Join-Path $Builds $file.Name)" -ForegroundColor Green
    }
}

# ------------------------------------------------------------------ install

function Get-PackageName {
    switch ($Variant) { 'dev' { 'com.mila.langualinker.dev' } 'beta' { 'com.mila.langualinker.beta' } default { 'com.mila.langualinker' } }
}

function Select-Device {
    $devices = @(& adb devices | Select-Object -Skip 1 | Where-Object { $_ -match '\tdevice$' } | ForEach-Object { ($_ -split '\t')[0] })
    if ($Device) {
        if ($devices -notcontains $Device) { throw "Device $Device is not connected (connected: $($devices -join ', '))." }
        return $Device
    }
    if ($devices.Count -eq 0) { throw 'No phone connected (adb devices is empty; is USB debugging on?).' }
    if ($devices.Count -gt 1) { throw "Several devices connected ($($devices -join ', ')): pass -Device." }
    return $devices[0]
}

function Get-PackageInfo([string]$Serial, [string]$Package) {
    $dump = & adb -s $Serial shell dumpsys package $Package
    $version = ($dump | Select-String 'versionName=(.+)' | Select-Object -First 1)
    $first = ($dump | Select-String 'firstInstallTime=(.+)' | Select-Object -First 1)
    [pscustomobject]@{
        Version = if ($version) { $version.Matches[0].Groups[1].Value.Trim() } else { $null }
        FirstInstall = if ($first) { $first.Matches[0].Groups[1].Value.Trim() } else { $null }
    }
}

function Backup-Collection([string]$Serial, [string]$Package) {
    $dir = Join-Path $Repo ("target\device-backup-{0}-{1}" -f (Get-Date -Format 'yyyyMMdd-HHmmss'), $Serial)
    New-Item -ItemType Directory -Force $dir | Out-Null
    foreach ($file in 'collection.sqlite', 'collection.sqlite-wal', 'collection.sqlite-shm') {
        # Through cmd: PowerShell redirection would re-encode the binary stream.
        $target = Join-Path $dir $file
        cmd /c "adb -s $Serial exec-out run-as $Package cat $file > `"$target`" 2>nul"
        if ((Test-Path $target) -and (Get-Item $target).Length -eq 0) { Remove-Item $target }
    }
    if (-not (Test-Path (Join-Path $dir 'collection.sqlite'))) {
        Write-Warning "No collection copied from $Package (first install or not debuggable)."
    } else {
        Write-Host "Backup: $dir" -ForegroundColor Green
    }
}

function Install-Apk([string]$Apk) {
    $serial = Select-Device
    $package = Get-PackageName
    $before = Get-PackageInfo $serial $package
    Write-Step "Installing on $serial ($package, installed: $(if ($before.Version) { $before.Version } else { 'none' }))"
    if ($before.Version -and -not $SkipBackup) { Backup-Collection $serial $package }
    Write-Host 'On Xiaomi/MIUI: turn on "Install via USB" and tap Install on the phone within 10 s.' -ForegroundColor Yellow
    Invoke-Native 'adb' @('-s', $serial, 'install', '-r', $Apk)
    $after = Get-PackageInfo $serial $package
    if ($before.FirstInstall -and $before.FirstInstall -ne $after.FirstInstall) {
        Write-Warning 'firstInstallTime changed: the app was reinstalled and its data is gone. Restore from the backup above.'
    }
    Write-Host "Installed $($after.Version) on $serial." -ForegroundColor Green
}

# ------------------------------------------------------------------ main

if ($InstallOnly) {
    $apk = Get-ChildItem $Builds -Filter "langualinker-$Variant-*.apk" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $apk) { throw "No $Variant APK in ${Builds}: build one first." }
    Install-Apk $apk.FullName
    return
}

Sync-Worktree
Set-BuildEnvironment
if ($Target -eq 'android') {
    $apk = Build-Android
    if ($Install) { Install-Apk $apk }
} else {
    Build-Desktop
}

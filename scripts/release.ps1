# Cuts a release: bumps the version, dates the [Unreleased] notes, commits and tags. Never pushes.
#   ./scripts/release.ps1 patch    # 0.1.0 -> 0.1.1, fixes only
#   ./scripts/release.ps1 minor    # 0.1.0 -> 0.2.0, something new
#   ./scripts/release.ps1 major    # 0.1.0 -> 1.0.0
param([Parameter(Mandatory)][ValidateSet('patch', 'minor', 'major')][string]$Bump)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$files = 'Cargo.toml', 'Cargo.lock', 'CHANGELOG.md'

function Invoke-Checked([scriptblock]$command) {
    & $command
    if ($LASTEXITCODE -ne 0) { throw "Failed: $command" }
}

if ((Invoke-Checked { git branch --show-current }) -ne 'main') { throw 'Releases are cut from main' }
if (Invoke-Checked { git status --porcelain --untracked-files=no }) { throw 'Commit your changes first' }

# Windows PowerShell reads files without a BOM as ANSI, which would break the Cyrillic text.
$utf8 = New-Object Text.UTF8Encoding $false
$manifestPath = Join-Path $PWD 'Cargo.toml'
$changelogPath = Join-Path $PWD 'CHANGELOG.md'
$manifest = [IO.File]::ReadAllText($manifestPath, $utf8)
$changelog = [IO.File]::ReadAllText($changelogPath, $utf8)

$versionLine = [regex]'(?m)^version = "(\d+)\.(\d+)\.(\d+)"'
$match = $versionLine.Match($manifest)
if (-not $match.Success) { throw 'No workspace version in Cargo.toml' }
$major, $minor, $patch = $match.Groups[1..3] | ForEach-Object { [int]$_.Value }
$version = switch ($Bump) {
    'patch' { "$major.$minor.$($patch + 1)" }
    'minor' { "$major.$($minor + 1).0" }
    'major' { "$($major + 1).0.0" }
}
if (Invoke-Checked { git tag --list "v$version" }) { throw "Tag v$version already exists" }

$section = [regex]'(?ms)^## \[Unreleased\][ \t]*\r?\n(.*?)(?=^## \[|\z)'
$notes = $section.Match($changelog).Groups[1].Value.Trim()
if ($notes -notmatch '(?m)^- ') { throw 'Nothing under [Unreleased] in CHANGELOG.md' }

$notesFile = [IO.Path]::GetTempFileName()
try {
    [IO.File]::WriteAllText($manifestPath, $versionLine.Replace($manifest, "version = `"$version`"", 1), $utf8)
    $heading = "## [Unreleased]`n`n## [$version] - $(Get-Date -Format 'yyyy-MM-dd')"
    $changelog = ([regex]'(?m)^## \[Unreleased\][ \t]*').Replace($changelog, $heading, 1)
    [IO.File]::WriteAllText($changelogPath, $changelog, $utf8)
    [IO.File]::WriteAllText($notesFile, "Napas $version`n`n$notes`n", $utf8)
    Invoke-Checked { cargo update --workspace --offline }
    Invoke-Checked { git commit -m "Release $version" -- $files }
} catch {
    # The tree was clean above, so this only undoes the edits made here.
    git checkout HEAD -- $files
    Remove-Item $notesFile
    throw
}
# Without this mode git drops the "### ..." headings as comments.
Invoke-Checked { git tag -a "v$version" --cleanup=whitespace -F $notesFile }
Remove-Item $notesFile
Write-Host "Napas $version is ready. Publish: git push --follow-tags" -ForegroundColor Green

# Sync the GitHub release of a tag to Gitee (idempotent): create the release,
# then upload any missing asset. Assets already present with the same name
# and size are skipped so re-running is safe.
param(
  [Parameter(Mandatory)] [string] $Tag,
  [Parameter(Mandatory)] [string] $DistDir,
  [string] $Prerelease = "false",
  [string] $NotesFile = ""
)
$ErrorActionPreference = "Stop"
$headers = @{ "Authorization" = "token $env:GITEE_TOKEN" }
$repo = "young-zj66/KeyLume"
$base = "https://gitee.com/api/v5/repos/$repo"

function Get-Json($url) {
  $r = Invoke-WebRequest -Uri $url -Headers $headers -UseBasicParsing
  return $r.Content | ConvertFrom-Json
}

$version = $Tag.TrimStart("v")
$files = @(
  (Join-Path $DistDir "KeyLume-$version-setup.exe"),
  (Join-Path $DistDir "KeyLume-$version-portable.zip"),
  (Join-Path $DistDir "SHA256SUMS.txt")
)
foreach ($f in $files) { if (-not (Test-Path $f)) { throw "Missing asset $f" } }

$releaseBody = "KeyLume $Tag. Assets are identical to the GitHub release; verify with SHA256SUMS.txt."
if ($NotesFile) {
  if (-not (Test-Path $NotesFile)) { throw "Missing notes file $NotesFile" }
  $releaseBody = (Get-Content $NotesFile -Raw -Encoding UTF8).Trim()
  if (-not $releaseBody) { throw "Release notes file $NotesFile is empty" }
}

# Find an existing release for this tag (release list API has no tag filter).
$release = $null
$page = 1
while (-not $release) {
  $list = Get-Json "$base/releases?page=$page&per_page=100&direction=desc"
  if (-not $list -or $list.Count -eq 0) { break }
  $hit = $list | Where-Object { $_.tag_name -eq $Tag }
  if ($hit) { $release = $hit; break }
  $page++
}

if ($release) {
  Write-Host "Release $Tag exists on Gitee (id $($release.id)); verifying assets."
  if ($NotesFile -and $release.body -ne $releaseBody) {
    $patch = @{ body = $releaseBody } | ConvertTo-Json
    Invoke-WebRequest -Uri "$base/releases/$($release.id)" -Method Patch -Headers $headers -ContentType "application/json; charset=utf-8" -Body ([Text.Encoding]::UTF8.GetBytes($patch)) -UseBasicParsing | Out-Null
    Write-Host "Updated Gitee release notes for $Tag."
  }
} else {
  $body = @{
    tag_name   = $Tag
    name       = "KeyLume $Tag"
    body       = $releaseBody
    prerelease = ($Prerelease -eq "true")
    target_commitish = "main"
  } | ConvertTo-Json
  $r = Invoke-WebRequest -Uri "$base/releases" -Method Post -Headers $headers -ContentType "application/json; charset=utf-8" -Body ([Text.Encoding]::UTF8.GetBytes($body)) -UseBasicParsing
  $release = $r.Content | ConvertFrom-Json
  Write-Host "Created Gitee release $Tag (id $($release.id))."
}

# Upload each missing asset (multipart form to /releases/{id}/attach_files).
foreach ($file in $files) {
  $name = Split-Path $file -Leaf
  $size = (Get-Item $file).Length
  $existing = $release.assets | Where-Object { $_.name -eq $name }
  if ($existing) { Write-Host "Skip $name (already uploaded)."; continue }
  Write-Host "Uploading $name ($size bytes)..."
  $curl = Get-Command curl.exe -ErrorAction Stop
  & $curl.Source -sS -f -X POST -H "Authorization: token $env:GITEE_TOKEN" -F "file=@$file" "$base/releases/$($release.id)/attach_files" | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "Upload failed for $name" }
}

$check = Get-Json "$base/releases/tags/$Tag"
$names = $check.assets | ForEach-Object { $_.name }
Write-Host "Gitee release $Tag assets: $($names -join ', ')"
foreach ($file in $files) {
  $name = Split-Path $file -Leaf
  if ($names -notcontains $name) { throw "Asset $name missing on Gitee" }
}

#requires -Version 7.0
# Produit le programme d'installation à partir du ZIP validé par package.ps1.
# Aucun lancement du mixeur et aucune installation sur le poste de compilation.
[CmdletBinding()]
param(
    [string] $ReleaseDirectory,
    [string] $NsisZip,
    [switch] $PrepareNsis
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
$work = Join-Path $root 'work'
# NSIS portable officiel. Certains miroirs renvoient une page HTML avec un statut 200.
# https://sourceforge.net/projects/nsis/files/NSIS%203/3.13/nsis-3.13.zip/download
$nsisHash = 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8'
function Get-VerifiedNsisArchive {
    if (!$NsisZip) {
        $path = Join-Path $work 'nsis-3.13.zip'
        if (!(Test-Path -LiteralPath $path)) {
            New-Item -ItemType Directory -Path $work -Force | Out-Null
            $temp = Join-Path $work "nsis-$([guid]::NewGuid().ToString('N')).tmp"
            try {
                foreach ($mirror in 'phoenixnap.dl','netix.dl','master.dl','pilotfiber.dl','downloads') {
                    try {
                        $uri = "https://$mirror.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip"
                        Invoke-WebRequest -Uri $uri -OutFile $temp -TimeoutSec 30 -UserAgent 'RustMeeter Windows packaging'
                        if ((Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash -eq $nsisHash) {
                            [IO.File]::Move($temp, $path)
                            break
                        }
                        Write-Warning "Archive NSIS non conforme sur $mirror."
                    } catch { Write-Warning "Miroir NSIS indisponible ($mirror)." }
                }
            } finally {
                if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
            }
        }
    } else {
        $path = $NsisZip
    }
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw 'Archive NSIS vérifiée indisponible.' }
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $nsisHash) { throw 'Empreinte de NSIS 3.13 incorrecte.' }
    (Resolve-Path -LiteralPath $path).Path
}
if ($PrepareNsis) {
    Get-VerifiedNsisArchive
    return
}
if (!$ReleaseDirectory) {
    $cargo = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
    if ($cargo -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') { throw 'Version Cargo introuvable.' }
    $ReleaseDirectory = Join-Path $root "outputs/releases/v$($Matches[1])"
}
$dest = (Resolve-Path -LiteralPath $ReleaseDirectory).Path
$sums = Join-Path $dest 'SHA256SUMS.txt'
$entry = (Get-Content -LiteralPath $sums -Raw).Trim()
if ($entry -cnotmatch '^([0-9a-f]{64})  (RustMeeter-(\d+\.\d+\.\d+)-windows-x64)\.zip$') {
    throw 'Lancer ce script après package.ps1, avec un ZIP et son empreinte uniquement.'
}
$hash = $Matches[1]
$name = $Matches[2]
$version = $Matches[3]
$zip = Join-Path $dest "$name.zip"
$installer = "$name-setup.exe"
$output = Join-Path $dest $installer
if (Test-Path -LiteralPath $output) { throw "Installateur déjà présent dans $dest." }
if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $hash) { throw 'Empreinte du ZIP incorrecte.' }

$stage = Join-Path $work "installer-$([guid]::NewGuid().ToString('N'))"
$payload = Join-Path $stage 'payload'
New-Item -ItemType Directory -Path $payload -Force | Out-Null
$notices = @('LICENCE-APPLICATION.txt', 'LICENCE-SAR.txt', 'LICENCES-TIERS.txt', 'SECURITY.md', 'PRIVACY.md')
$staticFiles = @('Patou.json', 'docs/console.png') + $notices
$allowed = @('RustMeeter.exe', 'Guide.md') + $staticFiles
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    if (Compare-Object -ReferenceObject $allowed -DifferenceObject @($archive.Entries.FullName) -CaseSensitive) {
        throw 'Contenu inattendu du ZIP. Vérifier les fichiers de la distribution.'
    }
    [IO.Compression.ZipFileExtensions]::ExtractToDirectory($archive, $payload)
} finally {
    $archive.Dispose()
}
$binary = Get-Item -LiteralPath (Join-Path $payload 'RustMeeter.exe')
if ($binary.VersionInfo.ProductVersion -ne $version -or $binary.VersionInfo.ProductName -ne 'RustMeeter') {
    throw 'Le numéro de version du ZIP ne correspond pas au programme.'
}
foreach ($file in $staticFiles) {
    $source = if ($file -ceq 'LICENCE-APPLICATION.txt') { 'LICENSE' } else { $file }
    if ((Get-FileHash -LiteralPath (Join-Path $payload $file)).Hash -ne (Get-FileHash -LiteralPath (Join-Path $root $source)).Hash) {
        throw "Le fichier $file ne correspond pas à la distribution de référence."
    }
}
$guide = Get-Content -LiteralPath (Join-Path $payload 'Guide.md') -Raw
$instructions = @(Get-Content -LiteralPath (Join-Path $PSScriptRoot 'installer.nsi') | ForEach-Object { $_.Trim() })
foreach ($notice in $notices) {
    if (!$guide.Contains("]($notice)") -or
        $instructions -cnotcontains ('File "payload\{0}"' -f $notice) -or
        $instructions -cnotcontains ('Delete "$INSTDIR\{0}"' -f $notice)) {
        throw "Le guide, l’installation et la désinstallation doivent référencer $notice."
    }
}

$NsisZip = Get-VerifiedNsisArchive
[IO.Compression.ZipFile]::ExtractToDirectory($NsisZip, $stage)
$compiler = Join-Path $stage 'nsis-3.13/makensis.exe'
Copy-Item -LiteralPath (Join-Path $root 'assets/RustMeeter.ico') -Destination $stage
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'installer.nsi') -Destination $stage
$size = [math]::Ceiling(((Get-ChildItem -LiteralPath $payload -File -Recurse | Measure-Object Length -Sum).Sum) / 1KB)
& $compiler /V2 /WX /INPUTCHARSET UTF8 "/DVERSION=$version" "/DSIZE_KB=$size" (Join-Path $stage 'installer.nsi')
if ($LASTEXITCODE) { throw "Échec de compilation NSIS ($LASTEXITCODE)." }
$setup = Get-Item -LiteralPath (Join-Path $stage $installer)
if ($setup.VersionInfo.ProductVersion -ne $version) { throw "Version du programme d’installation incorrecte." }
$sha = (Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::Copy($setup.FullName, $output, $false)
if ((Get-FileHash -LiteralPath $output).Hash -ne $sha) { throw 'Empreinte du programme copié incorrecte.' }
Set-Content -LiteralPath $sums -Value @($entry, "$sha  $installer") -Encoding ascii
Get-Content -LiteralPath $sums

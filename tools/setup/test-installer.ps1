#requires -Version 7.0
# Après package.ps1, par exemple
# ./tools/setup/test-installer.ps1 -ReleaseDirectory ./outputs/releases/v1.0.0 -PrepareOnly
# -PrepareOnly exige NSIS en local et s’arrête avant tout lancement de l’installateur.
# L'essai compile une variante dans work, sans registre ni menu ni dossier réels.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $ReleaseDirectory,
    [string] $NsisZip,
    [switch] $Legacy,
    [switch] $PrepareOnly
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = (Get-Item -LiteralPath $PSScriptRoot).Parent.Parent.FullName
if (!$NsisZip -and (Test-Path -LiteralPath "$root/work/nsis-3.13.zip" -PathType Leaf)) {
    $NsisZip = "$root/work/nsis-3.13.zip"
}
if ($PrepareOnly -and (!$NsisZip -or !(Test-Path -LiteralPath $NsisZip -PathType Leaf))) {
    throw "Préparation hors ligne. Fournissez l’archive locale NSIS 3.13 avec -NsisZip."
}
$release = (Resolve-Path -LiteralPath $ReleaseDirectory).Path
$sums = Get-Content -LiteralPath (Join-Path $release 'SHA256SUMS.txt') -TotalCount 1
if ($sums -cnotmatch '^([0-9a-f]{64})  (RustMeeter-\d+\.\d+\.\d+-windows-x64)\.zip$') {
    throw 'Empreinte de la distribution introuvable.'
}
$name = $Matches[2]
$token = [guid]::NewGuid().ToString('N')
$box = Join-Path $root "work/test-installer-$token"
$modern = Join-Path $box 'Test de mise à jour'
$old = Join-Path $box 'Ancienne installation'
$app = if ($Legacy) { $old } else { $modern }
$menu = Join-Path $box 'Menu factice'
$mutex = "Local\RustMeeter.Test.$token"
if ($box -match '[!$"]') { throw 'Chemin de test incompatible avec NSIS.' }
New-Item -ItemType Directory -Path "$box/tools","$box/assets","$box/docs" -Force | Out-Null
Copy-Item -LiteralPath "$root/tools/installer.ps1" -Destination "$box/tools"
Copy-Item -LiteralPath "$root/Patou.json","$root/LICENCES-TIERS.txt","$root/LICENCE-SAR.txt" -Destination $box
Copy-Item -LiteralPath "$root/LICENSE","$root/SECURITY.md","$root/PRIVACY.md" -Destination $box
Copy-Item -LiteralPath "$root/docs/console.png" -Destination "$box/docs"
Copy-Item -LiteralPath "$root/assets/RustMeeter.ico" -Destination "$box/assets"
Copy-Item -LiteralPath "$release/$name.zip" -Destination $box
Set-Content -LiteralPath "$box/SHA256SUMS.txt" -Value $sums -Encoding ascii
$template = Get-Content -LiteralPath "$root/tools/installer.nsi" -Raw
$template = $template.Replace('Local\RustMeeter.Console.1', $mutex)
$template = $template.Replace('$LOCALAPPDATA\Programs\RustMeeter', $modern).Replace('$SMPROGRAMS\RustMeeter', $menu)
$template = $template.Replace('$LOCALAPPDATA\Programs\Ondes', $old)
$template = $template.Replace('ReadRegStr $0 HKCU "${ARP}" "InstallLocation"', ('StrCpy $0 "' + $app + '"'))
$template = $template.Replace('ReadRegDWORD $0 HKCU "${ARP}" "MenuShortcut"', 'StrCpy $0 1')
$template = $template -replace '(?m)^[ \t]*(WriteReg\w+|DeleteReg\w+)\b.*$', ''
if ($template -match 'HKCU|HKLM|WriteReg|DeleteReg|\$LOCALAPPDATA|\$SMPROGRAMS|Console\.1|\bExec\w*\b' -or
    !$template.Contains("!define DEST ""$modern""") -or !$template.Contains("!define LEGACY ""$old""") -or
    !$template.Contains("!define MENU ""$menu""") -or
    !$template.Contains($mutex)) {
    throw "Le modèle a changé. Vérifier son isolation avant tout essai."
}
Set-Content -LiteralPath "$box/tools/installer.nsi" -Value $template -Encoding utf8NoBOM
& "$box/tools/installer.ps1" -ReleaseDirectory $box -NsisZip $NsisZip
if ($PrepareOnly) {
    "Installateur de test préparé hors ligne. Aucun essai d’installation effectué."
    return
}
$setup = "$box/$name-setup.exe"
$payload = (Get-Item -Path "$box/work/installer-*/payload").FullName
function Invoke-IsolatedSetup([string] $File, [int] $Expected = 0) {
    $process = Start-Process -FilePath $File -ArgumentList '/S' -Wait -WindowStyle Hidden -PassThru
    if ($process.ExitCode -ne $Expected) { throw "Code inattendu $($process.ExitCode) pour $File" }
}
$busy = [Threading.Mutex]::new($false, $mutex)
try {
    Invoke-IsolatedSetup $setup 32
    if (Test-Path -LiteralPath $app) { throw 'Installation malgré une instance active.' }
} finally {
    $busy.Dispose()
}

Invoke-IsolatedSetup $setup
foreach ($file in 'RustMeeter.exe','Patou.json','Guide.md','LICENCE-APPLICATION.txt','LICENCE-SAR.txt',
                  'LICENCES-TIERS.txt','SECURITY.md','PRIVACY.md','docs/console.png') {
    if ((Get-FileHash -LiteralPath "$app/$file").Hash -ne (Get-FileHash -LiteralPath "$payload/$file").Hash) {
        throw "Fichier incorrect après installation $file"
    }
}
if (!(Test-Path -LiteralPath "$menu/RustMeeter.lnk")) { throw 'Raccourci absent.' }
$private = @{}
foreach ($file in 'Patou.json','Session.json','Profils.json','Preferences.json','RoutagesEnAttente.json','Disposition.json',
                  'IconesApplications.json','RepliWindows.json','notes.txt','docs/personnel.txt') {
    Set-Content -LiteralPath "$app/$file" -Value '{"essai":"personnalisé"}' -Encoding utf8NoBOM
    $private[$file] = (Get-FileHash -LiteralPath "$app/$file").Hash
}
function Assert-PrivateFiles {
    foreach ($file in $private.Keys) {
        if ((Get-FileHash -LiteralPath "$app/$file").Hash -ne $private[$file]) { throw "Fichier modifié $file" }
    }
}
Set-Content -LiteralPath "$app/RustMeeter.exe" -Value 'Version factice'
# L'assistant intégré laisse uniquement l'accès en lecture aux JSON pendant la mise à jour.
$locks = [Collections.Generic.List[IO.FileStream]]::new()
try {
    foreach ($file in $private.Keys) {
        if ($file.EndsWith('.json')) {
            $locks.Add([IO.File]::Open("$app/$file", 'Open', 'Read', 'Read'))
        }
    }
    $locks.Add([IO.File]::Open($setup, 'Open', 'Read', 'Read'))
    Invoke-IsolatedSetup $setup
    Assert-PrivateFiles
} finally {
    foreach ($lock in $locks) { $lock.Dispose() }
}
if ((Get-FileHash -LiteralPath "$app/RustMeeter.exe").Hash -ne (Get-FileHash -LiteralPath "$payload/RustMeeter.exe").Hash) {
    throw 'Mise à jour incomplète.'
}
Invoke-IsolatedSetup "$app/Uninstall-RustMeeter.exe"
Assert-PrivateFiles
if ((Test-Path -LiteralPath "$app/RustMeeter.exe") -or (Test-Path -LiteralPath "$menu/RustMeeter.lnk")) {
    throw 'Désinstallation incomplète.'
}
'Installation, blocage en cours de mix, mise à jour, désinstallation et préservation des données vérifiés en isolation.'

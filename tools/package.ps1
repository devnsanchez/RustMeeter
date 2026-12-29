#requires -Version 7.0
# Paquet local. Aucune opération Git, installation de pilote ou ouverture de flux.
[CmdletBinding()]
param([string] $ReleaseDirectory)

$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
$savedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$savedTarget = $env:CARGO_TARGET_DIR
try {
    $metadata = cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Métadonnées Cargo indisponibles.' }
    $version = ($metadata.packages | Where-Object name -eq 'rustmeeter').version
    if (!$version -or !((Get-Content LICENCES-TIERS.txt -TotalCount 1).StartsWith("RustMeeter $version "))) {
        throw 'Vérifier la version et les notices de LICENCES-TIERS.txt.'
    }
    $name = "RustMeeter-$version-windows-x64"
    $dest = if ($ReleaseDirectory) {
        [IO.Path]::GetFullPath($ReleaseDirectory, $PWD.Path)
    } else {
        Join-Path $PWD "outputs/releases/v$version"
    }
    if (Test-Path -LiteralPath $dest) { throw "Dossier de publication déjà présent dans $dest" }
    $hostInfo = rustc -vV
    if ($hostInfo -notcontains 'host: x86_64-pc-windows-msvc') {
        throw 'Utiliser la chaîne Rust x86_64-pc-windows-msvc.'
    }
    $env:CARGO_TARGET_DIR = Join-Path $PWD 'target/distribution'
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        "--remap-path-prefix=$env:USERPROFILE=/build"
        "--remap-path-prefix=$PWD=/source"
    ) -join [char]31
    cargo build --release --locked --workspace
    if ($LASTEXITCODE) { throw 'La compilation a échoué.' }
    $exe = Get-Item -LiteralPath "$env:CARGO_TARGET_DIR/release/rustmeeter.exe"
    if ($exe.VersionInfo.ProductVersion -ne $version) { throw 'Version du binaire inattendue.' }
    $binary = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe.FullName))
    if ($binary.Contains($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Chemin de profil local trouvé dans le binaire.'
    }

    # Liste fermée pour exclure les sessions, les diagnostics et les autres binaires.
    $stage = Join-Path $PWD "work/paquet-$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path "$stage/docs" -Force | Out-Null
    Copy-Item -LiteralPath $exe.FullName -Destination "$stage/RustMeeter.exe"
    Copy-Item -LiteralPath 'LICENSE' -Destination "$stage/LICENCE-APPLICATION.txt"
    Copy-Item -LiteralPath 'Patou.json', 'LICENCE-SAR.txt', 'LICENCES-TIERS.txt', 'SECURITY.md', 'PRIVACY.md' -Destination $stage
    Copy-Item -LiteralPath 'docs/console.png' -Destination "$stage/docs"
    $guide = (Get-Content README.md -Raw) -split '(?m)^## Compilation\s*$', 2
    if ($guide.Count -ne 2) { throw 'Section utilisateur du README introuvable.' }
    $intro = $guide[0] -replace '(?m)^\[\*\*Télécharger la version Windows.*$', "Guide Windows x64 · $version"
    $licenseGuide = @'
## Licences

La [licence MIT](LICENCE-APPLICATION.txt) couvre le code original de devnsanchez dans RustMeeter.
Les bibliothèques, polices, pilotes, marques, logos et autres éléments de tiers restent soumis à leurs propres conditions.
Consultez les [notices des composants tiers](LICENCES-TIERS.txt) et la [licence SAR](LICENCE-SAR.txt).
'@
    Set-Content -LiteralPath "$stage/Guide.md" -Value @($intro.TrimEnd(), '', $licenseGuide) -Encoding utf8NoBOM

    New-Item -ItemType Directory -Path $dest | Out-Null
    $zip = Join-Path $dest "$name.zip"
    [IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip)
    $sha = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath "$dest/SHA256SUMS.txt" -Value "$sha  $name.zip" -Encoding ascii
    Get-ChildItem -LiteralPath $dest
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $savedFlags
    $env:CARGO_TARGET_DIR = $savedTarget
    Pop-Location
}

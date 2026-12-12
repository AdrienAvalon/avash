# Vérifie qu'aucun binaire Windows livré ne dépend du runtime Visual C++
# redistribuable (VCRUNTIME140*.dll, MSVCP140*.dll), absent d'un Windows neuf.
#
# avash.exe lie ce runtime statiquement (tauri-build appelle
# static_vcruntime), mais avash-rdp.exe, construit hors de l'espace de travail,
# peut l'importer : sans le redistribuable, le processus RDP mourrait au
# lancement (0xC0000135, STATUS_DLL_NOT_FOUND). Les machines d'intégration ont
# ce runtime : le défaut ne s'y voit pas à l'exécution, seulement en lisant
# les imports.
#
# Usage : scripts/verifier-runtime-windows.ps1 <binaire.exe> [<binaire.exe> ...]
param([Parameter(Mandatory = $true, ValueFromRemainingArguments = $true)][string[]]$Binaires)
$ErrorActionPreference = "Stop"

$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$dumpbin = & $vswhere -latest -products * -find "VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe" | Select-Object -First 1
if (-not $dumpbin) { throw "dumpbin introuvable : les outils MSVC sont-ils installés ?" }

$echecs = 0
foreach ($b in $Binaires) {
  if (-not (Test-Path $b)) { throw "binaire absent : $b" }
  $sortie = & $dumpbin /nologo /dependents $b
  if ($LASTEXITCODE -ne 0) { throw "dumpbin a échoué sur $b (code $LASTEXITCODE)" }
  $dependances = @($sortie | ForEach-Object { $_.Trim() } | Where-Object { $_ -match '\.dll$' })
  # Un exécutable Windows importe toujours au moins KERNEL32.dll : aucune DLL
  # lue est une lecture ratée (sortie de dumpbin changée), pas un succès.
  if (-not ($dependances | Where-Object { $_ -match '^kernel32\.dll$' })) {
    throw "aucun import de KERNEL32.dll lu dans $b : sortie de dumpbin inattendue, contrôle impossible"
  }
  $redistribuable = $dependances | Where-Object { $_ -match '^(vcruntime|msvcp)\d' }
  if ($redistribuable) {
    Write-Output "✗ $b dépend du runtime Visual C++ redistribuable : $($redistribuable -join ', ')"
    $echecs++
  } else {
    Write-Output "✓ $b ne dépend que de Windows ($($dependances.Count) DLL)"
  }
}
if ($echecs -gt 0) { exit 1 }

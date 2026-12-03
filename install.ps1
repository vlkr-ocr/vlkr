# Instala vlkr en Windows, con PP-OCRv6 y VLKR Studio:
#
#   irm https://raw.githubusercontent.com/vlkr-ocr/vlkr/main/install.ps1 | iex
#
# Qué hace: baja el .zip de la última versión, comprueba su SHA-256, lo deja en
# %LOCALAPPDATA%\Programs\vlkr, lo añade a tu PATH de usuario y descarga los modelos de
# PP-OCRv6 (unos 30 MB). No pide permisos de administrador.
#
# Variables opcionales:
#   VLKR_VERSION       versión a instalar (p. ej. v0.1.0); por defecto, la última
#   VLKR_INSTALL_DIR   dónde dejarlo
#   VLKR_NO_PREPARE=1  no descargar los modelos ahora (se bajan en la primera lectura)
#   VLKR_NO_MODIFY_PATH=1  no tocar el PATH de usuario
#   VLKR_ARCHIVE       instalar desde un .zip ya descargado (sin red)
#
# Funciona en Windows PowerShell 5.1 y en PowerShell 7.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest es 10 veces más lento con la barra
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$repo = 'vlkr-ocr/vlkr'
$target = 'x86_64-pc-windows-msvc'
$dir = if ($env:VLKR_INSTALL_DIR) { $env:VLKR_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\vlkr' }

function Write-Vlkr([string]$texto) { Write-Host "vlkr: $texto" }
function Stop-Vlkr([string]$texto) { Write-Host "vlkr: $texto" -ForegroundColor Red; throw "vlkr: $texto" }

if (-not [Environment]::Is64BitOperatingSystem) { Stop-Vlkr 'hace falta Windows de 64 bits' }
if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { Write-Vlkr 'Windows ARM: se instala la versión x64, que corre emulada' }

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("vlkr-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    # ── Archivo ───────────────────────────────────────────────────────────────
    if ($env:VLKR_ARCHIVE) {
        $archivo = $env:VLKR_ARCHIVE
        if (-not (Test-Path $archivo)) { Stop-Vlkr "no existe $archivo" }
        if (Test-Path "$archivo.sha256") {
            $esperada = ((Get-Content "$archivo.sha256" -Raw).Trim() -split '\s+')[0]
            if ((Get-FileHash $archivo -Algorithm SHA256).Hash -ne $esperada.ToUpper()) { Stop-Vlkr "la suma SHA-256 de $archivo no coincide" }
        }
        Write-Vlkr "instalando desde $archivo"
    } else {
        $version = $env:VLKR_VERSION
        if (-not $version) {
            try {
                $version = (Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest" -Headers @{ 'User-Agent' = 'vlkr-install' }).tag_name
            } catch {
                Stop-Vlkr "todavía no hay ninguna versión publicada en https://github.com/$repo/releases (o GitHub no respondió)"
            }
        }
        $nombre = "vlkr-$version-$target.zip"
        $base = "https://github.com/$repo/releases/download/$version"
        $archivo = Join-Path $tmp $nombre
        Write-Vlkr "descargando vlkr $version"
        Invoke-WebRequest "$base/$nombre" -OutFile $archivo -UseBasicParsing
        Invoke-WebRequest "$base/$nombre.sha256" -OutFile "$archivo.sha256" -UseBasicParsing
        $esperada = ((Get-Content "$archivo.sha256" -Raw).Trim() -split '\s+')[0]
        if ((Get-FileHash $archivo -Algorithm SHA256).Hash -ne $esperada.ToUpper()) {
            Stop-Vlkr 'la suma SHA-256 no coincide: el archivo llegó dañado o alterado'
        }
    }

    # ── Instalación ───────────────────────────────────────────────────────────
    $extraido = Join-Path $tmp 'x'
    Expand-Archive -Path $archivo -DestinationPath $extraido -Force
    $origen = Get-ChildItem $extraido -Directory | Where-Object { $_.Name -like 'vlkr-*' } | Select-Object -First 1
    if (-not $origen -or -not (Test-Path (Join-Path $origen.FullName 'vlkr.exe'))) { Stop-Vlkr 'el archivo no trae vlkr.exe' }

    if (Get-Process vlkr -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dir*" }) {
        Stop-Vlkr "vlkr está corriendo desde ${dir}: ciérralo (Ctrl+C en su ventana) y vuelve a instalar"
    }
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
    if (Test-Path (Join-Path $dir 'studio')) { Remove-Item (Join-Path $dir 'studio') -Recurse -Force }
    Copy-Item (Join-Path $origen.FullName '*') $dir -Recurse -Force
    # Lo descargado de internet lleva la marca "Mark of the Web"; se quita para que SmartScreen no lo frene.
    Get-ChildItem $dir -Recurse -File | Unblock-File

    # PATH de usuario (no del sistema): sin administrador, y para las terminales nuevas.
    if ($env:VLKR_NO_MODIFY_PATH -ne '1') {
        $rutaUsuario = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not $rutaUsuario) { $rutaUsuario = '' }
        if (($rutaUsuario -split ';') -notcontains $dir) {
            [Environment]::SetEnvironmentVariable('Path', ($rutaUsuario.TrimEnd(';') + ";$dir").TrimStart(';'), 'User')
        }
    }
    if (($env:Path -split ';') -notcontains $dir) { $env:Path = "$env:Path;$dir" }

    $exe = Join-Path $dir 'vlkr.exe'
    Write-Vlkr "instalado en $dir ($(& $exe --version))"

    if ($env:VLKR_NO_PREPARE -ne '1') {
        Write-Vlkr 'descargando los modelos de PP-OCRv6 (unos 30 MB, solo esta vez)...'
        & $exe doctor --prepare
        if ($LASTEXITCODE -ne 0) { Write-Vlkr 'no se pudieron bajar ahora; se bajarán en la primera lectura' }
    }

    Write-Host ''
    Write-Host 'Listo. Abre una terminal nueva (o usa esta) y:'
    Write-Host '  vlkr serve                         # y abre http://127.0.0.1:8015/studio/'
    Write-Host '  vlkr run foto-de-cedula.jpg        # o lee un documento desde la terminal'
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

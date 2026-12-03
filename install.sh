#!/bin/sh
# Instala vlkr en Linux o macOS, con PP-OCRv6 y VLKR Studio:
#
#   curl -fsSL https://raw.githubusercontent.com/vlkr-ocr/vlkr/main/install.sh | sh
#
# Qué hace: baja el archivo de la última versión para esta máquina, comprueba su SHA-256, lo deja
# en ~/.vlkr, pone `vlkr` en ~/.local/bin y descarga los modelos de PP-OCRv6 (unos 30 MB).
# No pide sudo ni toca nada fuera de tu carpeta personal.
#
# Variables opcionales:
#   VLKR_VERSION       versión a instalar (p. ej. v0.1.0); por defecto, la última
#   VLKR_INSTALL_DIR   dónde dejarlo (por defecto ~/.vlkr)
#   VLKR_BIN_DIR       dónde poner el comando `vlkr` (por defecto ~/.local/bin)
#   VLKR_NO_PREPARE=1  no descargar los modelos ahora (se bajan en la primera lectura)
#   VLKR_ARCHIVE       instalar desde un archivo .tar.gz ya descargado (sin red)
set -eu

REPO="vlkr-ocr/vlkr"
DIR="${VLKR_INSTALL_DIR:-$HOME/.vlkr}"
BIN="${VLKR_BIN_DIR:-$HOME/.local/bin}"

dice() { printf '%s\n' "vlkr: $*"; }
falla() { printf '%s\n' "vlkr: $*" >&2; exit 1; }

# ── Plataforma ────────────────────────────────────────────────────────────────
so="$(uname -s)"
arq="$(uname -m)"
case "$so/$arq" in
  Linux/x86_64 | Linux/amd64) target="x86_64-unknown-linux-gnu" ;;
  Linux/aarch64 | Linux/arm64) target="aarch64-unknown-linux-gnu" ;;
  Darwin/arm64 | Darwin/aarch64) target="aarch64-apple-darwin" ;;
  Darwin/x86_64) falla "no hay binario para Mac con Intel. Usa Docker: docker run -p 8015:8015 ghcr.io/vlkr-ocr/vlkr" ;;
  *) falla "no hay binario para $so/$arq. Usa Docker (ghcr.io/vlkr-ocr/vlkr) o compílalo: cargo install --git https://github.com/$REPO vlkr --features oar" ;;
esac

# ONNX Runtime pide glibc 2.38 o más nueva (Ubuntu 24.04, Debian 13).
if [ "$so" = "Linux" ] && command -v ldd > /dev/null 2>&1; then
  glibc="$(ldd --version 2>&1 | head -n1 | grep -oE '[0-9]+\.[0-9]+$' || true)"
  if [ -n "$glibc" ]; then
    mayor="${glibc%%.*}"
    menor="${glibc#*.}"
    if [ "$mayor" -lt 2 ] || { [ "$mayor" -eq 2 ] && [ "$menor" -lt 38 ]; }; then
      falla "este sistema tiene glibc $glibc y vlkr pide 2.38 o más nueva (Ubuntu 24.04, Debian 13). Usa Docker: docker run -p 8015:8015 ghcr.io/vlkr-ocr/vlkr"
    fi
  fi
fi

baja() {
  if command -v curl > /dev/null 2>&1; then curl -fsSL "$1" -o "$2"
  elif command -v wget > /dev/null 2>&1; then wget -q "$1" -O "$2"
  else falla "hace falta curl o wget"
  fi
}

suma() {
  if command -v sha256sum > /dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# ── Archivo ───────────────────────────────────────────────────────────────────
if [ -n "${VLKR_ARCHIVE:-}" ]; then
  archivo="$VLKR_ARCHIVE"
  [ -f "$archivo" ] || falla "no existe $archivo"
  if [ -f "$archivo.sha256" ]; then
    esperada="$(cut -d' ' -f1 < "$archivo.sha256")"
    [ "$(suma "$archivo")" = "$esperada" ] || falla "la suma SHA-256 de $archivo no coincide"
  fi
  dice "instalando desde $archivo"
else
  version="${VLKR_VERSION:-}"
  if [ -z "$version" ]; then
    # /releases/latest redirige a /releases/tag/<versión>: sin la API de GitHub ni su límite.
    if command -v curl > /dev/null 2>&1; then
      url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest")"
    else
      url="$(wget -q --max-redirect=5 -S -O /dev/null "https://github.com/$REPO/releases/latest" 2>&1 | grep -i '^ *location:' | tail -n1 | awk '{print $2}' | tr -d '\r')"
    fi
    version="${url##*/}"
    case "$version" in v*) ;; *) falla "todavía no hay ninguna versión publicada en https://github.com/$REPO/releases" ;; esac
  fi
  nombre="vlkr-$version-$target.tar.gz"
  dice "descargando vlkr $version para $target"
  archivo="$tmp/$nombre"
  baja "https://github.com/$REPO/releases/download/$version/$nombre" "$archivo" || falla "no se pudo descargar $nombre"
  baja "https://github.com/$REPO/releases/download/$version/$nombre.sha256" "$archivo.sha256" || falla "no se pudo descargar la suma de $nombre"
  [ "$(suma "$archivo")" = "$(cut -d' ' -f1 < "$archivo.sha256")" ] || falla "la suma SHA-256 no coincide: el archivo llegó dañado o alterado"
fi

# ── Instalación ───────────────────────────────────────────────────────────────
tar -xzf "$archivo" -C "$tmp"
origen="$(find "$tmp" -mindepth 1 -maxdepth 1 -type d -name 'vlkr-*' | head -n1)"
[ -n "$origen" ] && [ -x "$origen/vlkr" ] || falla "el archivo no trae el binario vlkr"

mkdir -p "$DIR" "$BIN"
rm -rf "$DIR/studio"
cp -R "$origen/." "$DIR/"
chmod +x "$DIR/vlkr"
# macOS marca lo descargado como "de internet"; sin esto, Gatekeeper puede bloquearlo.
[ "$so" = "Darwin" ] && xattr -dr com.apple.quarantine "$DIR" 2> /dev/null || true

# Un lanzador, no un enlace: así vlkr encuentra `studio/` junto al binario real.
cat > "$BIN/vlkr" <<EOF
#!/bin/sh
exec "$DIR/vlkr" "\$@"
EOF
chmod +x "$BIN/vlkr"

dice "instalado en $DIR ($("$DIR/vlkr" --version))"

if [ "${VLKR_NO_PREPARE:-0}" != "1" ]; then
  dice "descargando los modelos de PP-OCRv6 (unos 30 MB, solo esta vez)…"
  "$DIR/vlkr" doctor --prepare || dice "no se pudieron bajar ahora; se bajarán en la primera lectura"
fi

echo
case ":$PATH:" in
  *":$BIN:"*) ;;
  *)
    dice "añade $BIN a tu PATH para usar \`vlkr\` desde cualquier carpeta:"
    echo "  echo 'export PATH=\"$BIN:\$PATH\"' >> ~/.profile && . ~/.profile"
    echo
    ;;
esac
echo "Listo. Para empezar:"
echo "  vlkr serve                         # y abre http://127.0.0.1:8015/studio/"
echo "  vlkr run foto-de-cedula.jpg        # o lee un documento desde la terminal"

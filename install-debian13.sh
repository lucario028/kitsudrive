#!/usr/bin/env bash
# Instalador de kitsuDrive para Debian 13 (Trixie).
# Uso: sudo bash install-debian13.sh [opciones]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
DEPLOY="$ROOT/deploy/debian13"
PORT=8090
NAS_ROOT=/srv/hdds
BINARY=""
WITH_DESKTOP=0
WITH_WYSE=0
WITH_SAMBA=1
WITH_DLNA=1
FORCE=0

say() { printf '%s\n' "$*"; }
die() { printf 'Error: %s\n' "$*" >&2; exit 1; }

usage() {
  cat <<'EOF'
Instala kitsuDrive en Debian 13 (Trixie).

  sudo bash install-debian13.sh
  sudo bash install-debian13.sh --binary /ruta/openlist-descargas
  sudo bash install-debian13.sh --port 8090 --nas-root /srv/hdds
  sudo bash install-debian13.sh --with-desktop --with-wyse-reboot-fix
  sudo bash install-debian13.sh --no-samba --no-dlna
  sudo bash install-debian13.sh --force

Opciones:
  --binary <ruta>          Instala un binario ya compilado
  --port <puerto>          Puerto HTTP (por defecto 8090)
  --nas-root <dir>         Raíz de los discos (por defecto /srv/hdds)
  --with-desktop           Instala XFCE y XRDP
  --with-wyse-reboot-fix   Añade reboot=efi al GRUB (Dell Wyse 3040)
  --no-samba               No instala ni configura Samba
  --no-dlna                No instala ni configura MiniDLNA
  --force                  Omite la comprobación de Debian 13
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --binary)
      [[ $# -ge 2 ]] || die "Falta la ruta de --binary"
      BINARY="$2"
      shift 2
      ;;
    --port)
      [[ $# -ge 2 ]] || die "Falta el valor de --port"
      PORT="$2"
      shift 2
      ;;
    --nas-root)
      [[ $# -ge 2 ]] || die "Falta el valor de --nas-root"
      NAS_ROOT="$2"
      shift 2
      ;;
    --with-desktop) WITH_DESKTOP=1; shift ;;
    --with-wyse-reboot-fix) WITH_WYSE=1; shift ;;
    --no-samba) WITH_SAMBA=0; shift ;;
    --no-dlna) WITH_DLNA=0; shift ;;
    --force) FORCE=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "Opción desconocida: $1" ;;
  esac
done

[[ "$PORT" =~ ^[0-9]+$ ]] || die "El puerto debe ser un número"
[[ "$NAS_ROOT" == /* ]] || die "La raíz del NAS debe ser una ruta absoluta"

if [[ "${EUID}" -ne 0 ]]; then
  die "Ejecuta este instalador como root: sudo bash install-debian13.sh"
fi

if [[ ! -f /etc/os-release ]]; then
  die "No se encontró /etc/os-release"
fi
# shellcheck disable=SC1091
. /etc/os-release
if [[ "${ID:-}" != "debian" || ( "${VERSION_CODENAME:-}" != "trixie" && "${VERSION_ID:-}" != "13" ) ]]; then
  if [[ "$FORCE" -eq 1 ]]; then
    say "Aviso: este sistema no es Debian 13 (Trixie). Se continúa por --force."
  else
    say "Este instalador está pensado para Debian 13 (Trixie)."
    say "Sistema detectado: ${PRETTY_NAME:-desconocido}"
    die "Vuelve a ejecutarlo con --force si quieres continuar de todos modos."
  fi
fi

[[ -d "$DEPLOY" ]] || die "No se encontró $DEPLOY. Ejecuta el script desde el repositorio."

export DEBIAN_FRONTEND=noninteractive

say "Actualizando la lista de paquetes…"
apt-get update

PACKAGES=(
  ffmpeg
  7zip
  unar
  unzip
  smartmontools
  hdparm
  sdparm
  sg3-utils
  wireguard-tools
  openresolv
  ntfs-3g
  exfatprogs
  curl
  git
  ca-certificates
  build-essential
  pkg-config
  libssl-dev
  libxkbcommon-dev
  libxkbcommon-x11-dev
  libgl1-mesa-dev
  libx11-dev
  libwayland-dev
  util-linux
  mount
)

if [[ "$WITH_SAMBA" -eq 1 ]]; then
  PACKAGES+=(samba)
fi
if [[ "$WITH_DLNA" -eq 1 ]]; then
  PACKAGES+=(minidlna)
fi
if [[ "$WITH_DESKTOP" -eq 1 ]]; then
  PACKAGES+=(xfce4 xfce4-goodies xrdp)
fi

say "Instalando paquetes de Debian 13…"
apt-get install -y "${PACKAGES[@]}"

if apt-get install -y unrar; then
  say "unrar instalado."
else
  say "unrar no está disponible (hace falta el repositorio non-free). Se instala unrar-free."
  apt-get install -y unrar-free
fi

ARCH="$(dpkg --print-architecture)"
if [[ "$ARCH" == "amd64" ]]; then
  if apt-cache show i965-va-driver >/dev/null 2>&1; then
    say "Instalando i965-va-driver para Intel…"
    apt-get install -y i965-va-driver || say "Aviso: no se pudo instalar i965-va-driver."
  else
    say "i965-va-driver no está disponible en este sistema."
  fi
fi

install_binary() {
  local src="$1"
  [[ -f "$src" ]] || die "No existe el binario: $src"
  install -m 755 "$src" /usr/local/bin/openlist-descargas
  say "Binario instalado en /usr/local/bin/openlist-descargas"
}

if [[ -n "$BINARY" ]]; then
  say "Instalando el binario indicado…"
  install_binary "$BINARY"
else
  if ! command -v cargo >/dev/null 2>&1; then
    say "No se encontró cargo. Instalando la cadena de Rust con rustup…"
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
    # shellcheck disable=SC1091
    . "$HOME/.cargo/env"
  fi
  command -v cargo >/dev/null 2>&1 || die "cargo sigue sin estar disponible"
  say "Compilando kitsuDrive desde el código fuente…"
  (cd "$ROOT" && cargo build --release)
  install_binary "$ROOT/target/release/openlist-descargas"
fi

say "Instalando el montaje automático de discos…"
mkdir -p "$NAS_ROOT" /usr/local/sbin /etc/udev/rules.d
install -m 755 "$DEPLOY/hdd-automount" /usr/local/sbin/hdd-automount
if [[ "$NAS_ROOT" != "/srv/hdds" ]]; then
  sed -i "s|^ROOT=/srv/hdds|ROOT=${NAS_ROOT}|" /usr/local/sbin/hdd-automount
fi
install -m 644 "$DEPLOY/99-hdd-automount.rules" /etc/udev/rules.d/99-hdd-automount.rules
install -m 644 "$DEPLOY/hdd-automount.service" /etc/systemd/system/hdd-automount.service

say "Instalando el servicio de kitsuDrive…"
sed \
  -e "s|--bind 0.0.0.0:8090|--bind 0.0.0.0:${PORT}|" \
  -e "s|--nas-root /srv/hdds|--nas-root ${NAS_ROOT}|" \
  "$DEPLOY/openlist-descargas.service" > /etc/systemd/system/openlist-descargas.service
chmod 644 /etc/systemd/system/openlist-descargas.service

if [[ "$WITH_SAMBA" -eq 1 ]]; then
  say "Configurando el recurso Samba [hdds]…"
  SMB_CONF=/etc/samba/smb.conf
  [[ -f "$SMB_CONF" ]] || die "No existe $SMB_CONF"
  if grep -qE '^\[hdds\]' "$SMB_CONF"; then
    say "El recurso [hdds] ya está en $SMB_CONF."
    if [[ "$NAS_ROOT" != "/srv/hdds" ]]; then
      cp -a "$SMB_CONF" "${SMB_CONF}.bak.$(date +%Y%m%d%H%M%S)"
      sed -i "/^\[hdds\]/,/^\[/{s|^[[:space:]]*path = .*|   path = ${NAS_ROOT}|}" "$SMB_CONF"
    fi
  else
    cp -a "$SMB_CONF" "${SMB_CONF}.bak.$(date +%Y%m%d%H%M%S)"
    {
      printf '\n'
      sed "s|path = /srv/hdds|path = ${NAS_ROOT}|" "$DEPLOY/smb-hdds.conf"
      printf '\n'
    } >> "$SMB_CONF"
    say "Se añadió [hdds] y se guardó una copia de seguridad de smb.conf."
  fi
  if ! grep -qE '^[[:space:]]*map to guest' "$SMB_CONF"; then
    if grep -qE '^\[global\]' "$SMB_CONF"; then
      sed -i '/^\[global\]/a\   map to guest = Bad User' "$SMB_CONF"
    fi
  fi
fi

primary_iface() {
  local iface=""
  iface="$(ip -4 route show default 2>/dev/null | awk '{for (i=1;i<=NF;i++) if ($i=="dev") {print $(i+1); exit}}')"
  if [[ -z "$iface" ]]; then
    iface="$(ip -o link show | awk -F': ' '$2!="lo"{print $2; exit}')"
  fi
  printf '%s' "$iface"
}

if [[ "$WITH_DLNA" -eq 1 ]]; then
  say "Configurando MiniDLNA…"
  IFACE="$(primary_iface)"
  [[ -n "$IFACE" ]] || IFACE="eth0"
  sed \
    -e "s|^network_interface=.*|network_interface=${IFACE}|" \
    -e "s|^media_dir=.*|media_dir=${NAS_ROOT}|" \
    "$DEPLOY/minidlna.conf" > /etc/minidlna.conf
  chmod 644 /etc/minidlna.conf
  say "MiniDLNA usará la interfaz ${IFACE} y la carpeta ${NAS_ROOT}."
fi

if [[ "$WITH_WYSE" -eq 1 ]]; then
  say "Aplicando el arreglo de reinicio para Dell Wyse 3040…"
  GRUB=/etc/default/grub
  [[ -f "$GRUB" ]] || die "No existe $GRUB"
  if grep -q 'reboot=efi' "$GRUB"; then
    say "reboot=efi ya está en $GRUB."
  else
    cp -a "$GRUB" "${GRUB}.bak.$(date +%Y%m%d%H%M%S)"
    if grep -qE '^GRUB_CMDLINE_LINUX_DEFAULT=' "$GRUB"; then
      sed -i -E '/^GRUB_CMDLINE_LINUX_DEFAULT="/ s/"$/ reboot=efi"/' "$GRUB"
      sed -i -E '/^GRUB_CMDLINE_LINUX_DEFAULT="/ s/"[[:space:]]+reboot=efi"/ "reboot=efi"/' "$GRUB"
    else
      printf '\nGRUB_CMDLINE_LINUX_DEFAULT="reboot=efi"\n' >> "$GRUB"
    fi
    update-grub
    say "GRUB actualizado. Reinicia para aplicar reboot=efi."
  fi
fi

say "Recargando udev y systemd…"
udevadm control --reload-rules
udevadm trigger --subsystem-match=block || true
systemctl daemon-reload

systemctl enable --now hdd-automount.service
/usr/local/sbin/hdd-automount scan || true

if [[ "$WITH_SAMBA" -eq 1 ]]; then
  systemctl enable --now smbd.service
  systemctl enable --now nmbd.service || systemctl enable --now nmb.service || true
  systemctl reload smbd.service || systemctl restart smbd.service
fi

if [[ "$WITH_DLNA" -eq 1 ]]; then
  systemctl enable --now minidlna.service
  systemctl restart minidlna.service
fi

if [[ "$WITH_DESKTOP" -eq 1 ]]; then
  systemctl enable --now xrdp.service
fi

systemctl enable --now openlist-descargas.service
systemctl restart openlist-descargas.service

LAN_IP="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for (i=1;i<=NF;i++) if ($i=="src") {print $(i+1); exit}}')"
if [[ -z "$LAN_IP" ]]; then
  LAN_IP="$(hostname -I 2>/dev/null | awk '{print $1}')"
fi
[[ -n "$LAN_IP" ]] || LAN_IP="127.0.0.1"

TOKEN_PATH=""
for candidate in \
  /root/.config/openlist-descargas/api_token \
  /root/.config/mx/OpenListDescargas/openlist-descargas/api_token \
  /root/.config/OpenListDescargas/openlist-descargas/api_token
do
  if [[ -f "$candidate" ]]; then
    TOKEN_PATH="$candidate"
    break
  fi
done
if [[ -z "$TOKEN_PATH" ]]; then
  TOKEN_PATH="$(find /root/.config /root/.local -name api_token 2>/dev/null | head -1 || true)"
fi

say ""
say "kitsuDrive quedó instalado."
say "  Web:    http://${LAN_IP}:${PORT}"
if [[ "$WITH_SAMBA" -eq 1 ]]; then
  say "  Samba:  \\\\${LAN_IP}\\hdds"
fi
if [[ "$WITH_DLNA" -eq 1 ]]; then
  say "  DLNA:   puerto 8200"
fi
say "  Discos: ${NAS_ROOT}"
if [[ -n "$TOKEN_PATH" ]]; then
  say "  Token:  ${TOKEN_PATH}"
  say "          Léelo en el equipo con: sudo cat ${TOKEN_PATH}"
else
  say "  Token:  se crea al arrancar el servicio. Búscalo con:"
  say "          sudo find /root -name api_token"
fi
say ""
say "WireGuard es opcional. Si quieres la VPN:"
say "  sudo cp ${DEPLOY}/wg0.conf.example /etc/wireguard/wg0.conf"
say "  Edita las claves de marcador y luego: sudo systemctl enable --now wg-quick@wg0"
say "No copies claves reales al repositorio."

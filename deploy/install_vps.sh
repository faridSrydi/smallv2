#!/usr/bin/env bash
set -euo pipefail

# ==============================================================================
# Cilik SmallUbot v2 — 1-Command Auto-Installer & Migrator (Ubuntu 22.04+ / Debian 12+)
#
# Install / Pindah VPS Baru (Repo Public):
#   curl -fsSL https://raw.githubusercontent.com/faridSrydi/smallv2/main/deploy/install_vps.sh | sudo bash
#
# Install / Pindah VPS Baru (Repo Private — sertakan GitHub Token):
#   curl -fsSL -H "Authorization: Bearer ghp_TOKEN" \
#     https://raw.githubusercontent.com/faridSrydi/smallv2/main/deploy/install_vps.sh \
#     | sudo GH_TOKEN="ghp_TOKEN" bash
# ==============================================================================

if [ "${EUID:-$(id -u)}" -ne 0 ]; then
  echo "❌ Jalankan sebagai root (pakai sudo)."
  exit 1
fi

REPO="${CILIK_REPO:-faridSrydi/smallv2}"
TAG="${CILIK_TAG:-v2-latest}"
GH_TOKEN="${GH_TOKEN:-}"
INSTALL_DIR="/opt/cilik-v2"

mkdir -p "$INSTALL_DIR/bin" "$INSTALL_DIR/vc-sidecar" "$INSTALL_DIR/resources" "$INSTALL_DIR/templates"

echo "[1/7] Menginstall paket OS (git, redis, ffmpeg, poppler-utils, fonts, python3, cloudflared)..."
apt-get update -qq
apt-get install -y -qq git redis-server ffmpeg poppler-utils fonts-dejavu-core python3 python3-venv curl ca-certificates
systemctl enable --now redis-server

if ! command -v cloudflared >/dev/null 2>&1; then
  ARCH=$(dpkg --print-architecture)
  curl -fsSL -o /tmp/cloudflared.deb "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-${ARCH}.deb"
  dpkg -i /tmp/cloudflared.deb || apt-get install -f -y -qq
  rm -f /tmp/cloudflared.deb
fi

# Deteksi apakah dijalankan dari folder lokal atau langsung via `curl | bash`
SCRIPT_PATH="${BASH_SOURCE[0]:-}"
V2_DIR=""
if [ -n "$SCRIPT_PATH" ] && [ -f "$SCRIPT_PATH" ]; then
  CANDIDATE="$(cd "$(dirname "$SCRIPT_PATH")/.." && pwd)"
  if [ -d "$CANDIDATE/vc-sidecar" ] && [ -d "$CANDIDATE/deploy" ]; then
    V2_DIR="$CANDIDATE"
  fi
fi

echo "[2/7] Mengambil file konfigurasi, vc-sidecar, dan assets dari GitHub ($REPO)..."
if [ -z "$V2_DIR" ]; then
  V2_DIR="$INSTALL_DIR/repo"
  if [ -n "$GH_TOKEN" ]; then
    CLONE_URL="https://x-access-token:${GH_TOKEN}@github.com/${REPO}.git"
  else
    CLONE_URL="https://github.com/${REPO}.git"
  fi
  if [ -d "$V2_DIR/.git" ]; then
    git -C "$V2_DIR" remote set-url origin "$CLONE_URL"
    git -C "$V2_DIR" fetch --depth 1 origin main
    git -C "$V2_DIR" reset --hard origin/main
  else
    rm -rf "$V2_DIR"
    git clone --depth 1 "$CLONE_URL" "$V2_DIR"
  fi
fi

echo "[3/7] Mengunduh binary Linux terbaru (cilik-server @ $TAG)..."
download_binary() {
  local tmp_bin="$INSTALL_DIR/bin/cilik-server.tmp"
  rm -f "$tmp_bin"
  if [ -n "$GH_TOKEN" ]; then
    local asset_url
    asset_url=$(curl -fsSL \
      -H "Authorization: Bearer ${GH_TOKEN}" \
      -H "Accept: application/vnd.github+json" \
      "https://api.github.com/repos/${REPO}/releases/tags/${TAG}" \
      | python3 -c 'import sys, json; data=json.load(sys.stdin); print(next((a["url"] for a in data.get("assets", []) if a.get("name")=="cilik-server"), ""))')
    if [ -z "$asset_url" ]; then
      echo "❌ Asset 'cilik-server' tidak ditemukan pada release '$TAG' ($REPO)."
      return 1
    fi
    curl -fsSL \
      -H "Authorization: Bearer ${GH_TOKEN}" \
      -H "Accept: application/octet-stream" \
      -o "$tmp_bin" "$asset_url"
  else
    curl -fsSL -o "$tmp_bin" "https://github.com/${REPO}/releases/download/${TAG}/cilik-server"
  fi

  local fsize
  fsize=$(stat -c%s "$tmp_bin" 2>/dev/null || echo 0)
  if [ "$fsize" -lt 1000000 ]; then
    echo "❌ File binary terlalu kecil (${fsize} bytes) — cek status repo/release '$TAG'."
    rm -f "$tmp_bin"
    return 1
  fi
  chmod +x "$tmp_bin"
  mv -f "$tmp_bin" "$INSTALL_DIR/bin/cilik-server"
}
download_binary

echo "[4/7] Membuat user non-root 'cilik' & menyiapkan Python venv (ntgcalls sidecar)..."
id -u cilik >/dev/null 2>&1 || useradd -r -m -s /usr/sbin/nologin cilik
cp -r "$V2_DIR/vc-sidecar/"* "$INSTALL_DIR/vc-sidecar/"
if [ ! -d "$INSTALL_DIR/vc-sidecar/.venv" ]; then
  python3 -m venv "$INSTALL_DIR/vc-sidecar/.venv"
fi
"$INSTALL_DIR/vc-sidecar/.venv/bin/pip" install -q --upgrade pip
"$INSTALL_DIR/vc-sidecar/.venv/bin/pip" install -q -r "$INSTALL_DIR/vc-sidecar/requirements.txt"

echo "[5/7] Menyalin resources (audio/font) & templates..."
if [ -d "$V2_DIR/resources" ]; then
  cp -r "$V2_DIR/resources/"* "$INSTALL_DIR/resources/" 2>/dev/null || true
fi
if [ -d "$V2_DIR/templates" ]; then
  cp -r "$V2_DIR/templates/"* "$INSTALL_DIR/templates/" 2>/dev/null || true
fi

echo "[6/7] Memasang systemd services & perintah cepat 'cilik-v2'..."
cp "$V2_DIR/deploy/cilik-vc.service" /etc/systemd/system/
cp "$V2_DIR/deploy/cilik-server.service" /etc/systemd/system/

cat >/usr/local/bin/cilik-v2 <<EOF
#!/usr/bin/env bash
set -euo pipefail
REPO="\${CILIK_REPO:-${REPO}}"
TAG="\${CILIK_TAG:-${TAG}}"
case "\${1:-help}" in
  start)   systemctl start cilik-vc cilik-server ;;
  stop)    systemctl stop cilik-server cilik-vc ;;
  restart) systemctl restart cilik-vc cilik-server && echo "✅ Cilik v2 di-restart!" ;;
  status)  systemctl status cilik-vc cilik-server --no-pager ;;
  logs)    journalctl -f -u cilik-server ;;
  vclogs)  journalctl -f -u cilik-vc ;;
  env)
    \${EDITOR:-nano} /opt/cilik-v2/.env
    chown cilik:cilik /opt/cilik-v2/.env
    chmod 600 /opt/cilik-v2/.env
    echo "💡 Ketik 'sudo cilik-v2 restart' untuk menerapkan perubahan .env."
    ;;
  update)
    echo "⬇️ Mengunduh binary terbaru dari \$REPO (\$TAG)..."
    if [ -n "\${GH_TOKEN:-}" ]; then
      ASSET_URL=\$(curl -fsSL -H "Authorization: Bearer \${GH_TOKEN}" -H "Accept: application/vnd.github+json" "https://api.github.com/repos/\${REPO}/releases/tags/\${TAG}" | python3 -c 'import sys,json; d=json.load(sys.stdin); print(next((a["url"] for a in d.get("assets",[]) if a.get("name")=="cilik-server"),""))')
      curl -fsSL -H "Authorization: Bearer \${GH_TOKEN}" -H "Accept: application/octet-stream" -o /opt/cilik-v2/bin/cilik-server.tmp "\$ASSET_URL"
    else
      curl -fsSL -o /opt/cilik-v2/bin/cilik-server.tmp "https://github.com/\${REPO}/releases/download/\${TAG}/cilik-server"
    fi
    chmod +x /opt/cilik-v2/bin/cilik-server.tmp
    mv -f /opt/cilik-v2/bin/cilik-server.tmp /opt/cilik-v2/bin/cilik-server
    chown cilik:cilik /opt/cilik-v2/bin/cilik-server
    echo "🔄 Memperbarui vc-sidecar & templates..."
    curl -fsSL "https://raw.githubusercontent.com/\${REPO}/main/vc-sidecar/app.py" -o /opt/cilik-v2/vc-sidecar/app.py || true
    curl -fsSL "https://raw.githubusercontent.com/\${REPO}/main/vc-sidecar/manager.py" -o /opt/cilik-v2/vc-sidecar/manager.py || true
    curl -fsSL "https://raw.githubusercontent.com/\${REPO}/main/vc-sidecar/requirements.txt" -o /opt/cilik-v2/vc-sidecar/requirements.txt || true
    /opt/cilik-v2/vc-sidecar/.venv/bin/pip install -q --upgrade yt-dlp gallery-dl || true
    curl -fsSL "https://raw.githubusercontent.com/\${REPO}/main/templates/login.html" -o /opt/cilik-v2/templates/login.html || true
    curl -fsSL "https://raw.githubusercontent.com/\${REPO}/main/templates/dashboard.html" -o /opt/cilik-v2/templates/dashboard.html || true
    chown -R cilik:cilik /opt/cilik-v2/vc-sidecar/app.py /opt/cilik-v2/vc-sidecar/manager.py /opt/cilik-v2/templates/ 2>/dev/null || true
    systemctl restart cilik-vc cilik-server
    echo "✅ Update selesai & Cilik v2 sudah jalan kembali!"
    ;;
  *)
    echo "Penggunaan: sudo cilik-v2 {start|stop|restart|status|logs|vclogs|env|update}"
    ;;
esac
EOF
chmod +x /usr/local/bin/cilik-v2

# Simpan konfigurasi .env (auto-create dari .env.example jika belum ada)
ENV_READY=1
if [ ! -f "$INSTALL_DIR/.env" ]; then
  cp "$V2_DIR/.env.example" "$INSTALL_DIR/.env"
  ENV_READY=0
elif grep -q "replace_with_" "$INSTALL_DIR/.env" 2>/dev/null; then
  ENV_READY=0
fi

chown -R cilik:cilik "$INSTALL_DIR"
chmod 600 "$INSTALL_DIR/.env"
systemctl daemon-reload
systemctl enable cilik-vc.service cilik-server.service

if [ "$ENV_READY" -eq 0 ]; then
  echo ""
  echo "=================================================================="
  echo "✅ Instalasi Cilik SmallUbot v2 SELESAI!"
  echo ""
  echo "Tinggal 1 langkah lagi — isi file .env lalu nyalakan:"
  echo "  1. sudo cilik-v2 env"
  echo "  2. sudo cilik-v2 restart"
  echo "  3. sudo cilik-v2 logs"
  echo "=================================================================="
  exit 0
fi

echo "[7/7] Menyalakan Cilik SmallUbot v2..."
systemctl restart cilik-vc.service
systemctl restart cilik-server.service

echo ""
echo "=================================================================="
echo "✅ Cilik SmallUbot v2 SUDAH AKTIF!"
echo "   Perintah harian:"
echo "   • sudo cilik-v2 logs     (lihat log real-time)"
echo "   • sudo cilik-v2 status   (cek status service)"
echo "   • sudo cilik-v2 update   (update binary terbaru 5 detik)"
echo "   • sudo cilik-v2 env      (edit .env)"
echo "=================================================================="

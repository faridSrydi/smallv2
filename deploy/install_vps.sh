#!/usr/bin/env bash
set -euo pipefail

# 1-Command Fresh VPS Setup / Recovery Script for Cilik SmallUbot v2
# Works on Ubuntu 22.04 / 24.04 & Debian 12 (x86_64)
#
# Usage:
#   1. Place prebuilt binary at /opt/cilik-v2/bin/cilik-server
#   2. Place your .env at /opt/cilik-v2/.env
#   3. Run: sudo bash deploy/install_vps.sh

if [ "$EUID" -ne 0 ]; then
  echo "Jalankan sebagai root: sudo bash v2/deploy/install_vps.sh"
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
V2_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$V2_DIR/.." && pwd)"
INSTALL_DIR="/opt/cilik-v2"

mkdir -p "$INSTALL_DIR/bin" "$INSTALL_DIR/vc-sidecar" "$INSTALL_DIR/resources" "$INSTALL_DIR/templates"

echo "[1/6] Installing runtime OS packages (redis, ffmpeg, poppler-utils, python3-venv, cloudflared)..."
apt-get update -qq
apt-get install -y -qq redis-server ffmpeg poppler-utils fonts-dejavu-core python3 python3-venv curl ca-certificates
systemctl enable --now redis-server

if ! command -v cloudflared >/dev/null 2>&1; then
  ARCH=$(dpkg --print-architecture)
  curl -fsSL -o /tmp/cloudflared.deb "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-${ARCH}.deb"
  dpkg -i /tmp/cloudflared.deb || apt-get install -f -y
  rm -f /tmp/cloudflared.deb
fi

echo "[2/6] Creating dedicated non-root user 'cilik'..."
id -u cilik >/dev/null 2>&1 || useradd -r -m -s /usr/sbin/nologin cilik

echo "[3/6] Setting up isolated Python virtualenv for ntgcalls sidecar..."
cp -r "$V2_DIR/vc-sidecar/"* "$INSTALL_DIR/vc-sidecar/"
python3 -m venv "$INSTALL_DIR/vc-sidecar/.venv"
"$INSTALL_DIR/vc-sidecar/.venv/bin/pip" install -q --upgrade pip
"$INSTALL_DIR/vc-sidecar/.venv/bin/pip" install -q -r "$INSTALL_DIR/vc-sidecar/requirements.txt"

echo "[4/6] Copying audio, font, and web dashboard templates..."
if [ -d "$V2_DIR/resources" ]; then
  cp -r "$V2_DIR/resources/"* "$INSTALL_DIR/resources/" 2>/dev/null || true
elif [ -d "$REPO_ROOT/cilik/resources" ]; then
  cp -r "$REPO_ROOT/cilik/resources/"* "$INSTALL_DIR/resources/" 2>/dev/null || true
fi
if [ -d "$V2_DIR/templates" ]; then
  cp -r "$V2_DIR/templates/"* "$INSTALL_DIR/templates/" 2>/dev/null || true
elif [ -d "$REPO_ROOT/cilik/web/templates" ]; then
  cp -r "$REPO_ROOT/cilik/web/templates/"* "$INSTALL_DIR/templates/" 2>/dev/null || true
fi

echo "[5/6] Installing systemd services..."
cp "$V2_DIR/deploy/cilik-vc.service" /etc/systemd/system/
cp "$V2_DIR/deploy/cilik-server.service" /etc/systemd/system/
if [ -f "$INSTALL_DIR/bin/cilik-server" ]; then
  chmod +x "$INSTALL_DIR/bin/cilik-server"
fi
chown -R cilik:cilik "$INSTALL_DIR"
systemctl daemon-reload
systemctl enable cilik-vc.service cilik-server.service

if [ ! -f "$INSTALL_DIR/bin/cilik-server" ]; then
  echo "⚠️  Binary /opt/cilik-v2/bin/cilik-server belum ditemukan!"
  echo "    Unduh dulu dari GitHub Releases (v2-latest) atau Actions artifact, lalu jalankan:"
  echo "    chmod +x /opt/cilik-v2/bin/cilik-server && systemctl restart cilik-vc cilik-server"
  exit 0
fi

if [ ! -f "$INSTALL_DIR/.env" ]; then
  echo "⚠️  File /opt/cilik-v2/.env belum ditemukan!"
  echo "    Salin $V2_DIR/.env.example ke /opt/cilik-v2/.env, isi kredensial, lalu jalankan:"
  echo "    chown cilik:cilik /opt/cilik-v2/.env && chmod 600 /opt/cilik-v2/.env && systemctl restart cilik-vc cilik-server"
  exit 0
fi

echo "[6/6] Starting services..."
chmod 600 "$INSTALL_DIR/.env"
systemctl restart cilik-vc.service
systemctl restart cilik-server.service

echo "✅ Cilik SmallUbot v2 running! Check logs:"
echo "  journalctl -f -u cilik-server"
echo "  journalctl -f -u cilik-vc"

# Cilik SmallUbot v2 — Hybrid Rust Core + Python `ntgcalls` Sidecar

Arsitektur generasi baru untuk **Cilik SmallUbot** yang dirancang menampung **200–500+ userbot aktif** di 1 VPS Linux 4 GB RAM (Region Singapura):

* **Single Rust Binary (`cilik-server`)**: Menjalankan semua userbot (`grammers`), Bot Manager, Axum Web Dashboard, Telegram Mini App (verifikasi HMAC-SHA256 `initData`), dan engine `.copy` pipelined dalam 1 proses Tokio.
* **Isolated Python Voice Sidecar (`vc-sidecar`)**: Hanya menjalankan **`ntgcalls`** murni tanpa login Telegram/Kurigram → **0% risiko `AUTH_KEY_DUPLICATED`** dan crash WebRTC tidak mematikan userbot.
* **Stateless VPS & Anti-Tabrakan Pindah VPS**: Semua data di MongoDB Atlas (100% kompatibel dengan 6 DB v1 + decoder `session_string` Kurigram tanpa OTP ulang) + **Distributed `InstanceLock`** + **Staggered Cold-Boot**.
* **Login Bebas Gagal OTP**: Tab **QR Code Login (`auth.ExportLoginToken`)** sebagai jalur utama + dukungan penuh **Email OTP (`email_pattern`)**, **`SETUP_EMAIL_REQUIRED`**, tombol **`ResendCode`**, dan input OTP di dalam Mini App.

## Struktur Direktori

* `rust-core/crates/cilik-config` — Konfigurasi ketat via `.env` (tanpa secret ter-hardcode).
* `rust-core/crates/cilik-db` — Koneksi MongoDB (6 DB eksisting + `InstanceLock`) & Redis cache.
* `rust-core/crates/cilik-session` — Decoder biner `session_string` Pyrogram/Kurigram (v1/v2) → `grammers-session`.
* `rust-core/crates/cilik-auth` — QR Login, Phone/Email OTP, Setup Email, `ResendCode`, dan 2FA.
* `rust-core/crates/cilik-copy` — Engine `.copy`/`.mcopy`/`.scopy` pipelined streaming (8 MiB RAM cap, timeout 30s/chunk, retry, `FILE_MIGRATE`, `ffprobe` + RAII temp cleanup).
* `rust-core/crates/cilik-vc-client` — Raw MTProto Voice Chat signaling + IPC client ke `vc-sidecar`.
* `rust-core/crates/cilik-plugins` — `ClientManager` multi-tenant + live `UpdateStream` + **110+ perintah userbot (100% parity fitur v1)**: Copy, VC, CilikAI, Downloader Sosmed/YT, Stiker/Quotly/Converter/OCR/RMBG/Carbon/Write, Gcast, Admin, Locks, AFK, PM Permit, AutoReact, Logger/LogDel, Auto-Post, Secret Msg, Notes, Filter, SUDO, AI, Translate, QR, Font, Kalkulator, Reminders, Crypto, Adzan, Telegraph, Suit, UNO, Fun & Animasi.
* `rust-core/crates/cilik-bot` — Cron expiry/reminder/revoke + RBAC ketat + Bot API long-polling penuh (`/start`, `/buatbot`, `/control`, `/small`, `/smallpro`, `/upgradepro`, `/onsmall`, `/ceksmall`, `/set`, `/setup`, `/delubot`, `/broadcast`, `/getid`, `/saran`, `/stats`, plus callback `restart_client`, secret whisper, Suit & UNO).
* `rust-core/crates/cilik-web` — Axum Dashboard (`/proc` metrics ringan), Mini App (`/webapp` HMAC-SHA256 `initData`), Authenticated WS `/ws/logs`, `cloudflared` supervisor.
* `vc-sidecar/` — Sidecar Python `ntgcalls`-only dengan batas memori `MemoryMax=1024M`.

## Menjalankan Tests

```bash
# Rust Workspace Tests
cd v2
cargo test --workspace

# Python Voice Sidecar Tests
cd v2/vc-sidecar
python -m unittest discover -s tests -v
```

## Deploy Cepat (VPS Baru / Recovery)

1. Copy `.env.example` menjadi `.env` dan isi seluruh kredensial (rotasi semua secret lama!).
2. **Opsi Docker:** `docker compose up -d --build`
3. **Opsi Binary Prebuilt (Disarankan untuk VPS 4 GB):** Ambil binary `cilik-server` dari artifact GitHub Actions (`deploy/github-actions-release.yml`), taruh di `/opt/cilik-v2/bin/cilik-server`, lalu jalankan `sudo bash deploy/install_vps.sh`.

#!/usr/bin/env bash
set -euo pipefail
umask 077
[ -d /run/systemd/system ] || { echo 'На VPS требуется systemd.'; exit 1; }
if ! command -v curl >/dev/null || ! command -v sudo >/dev/null ||
   ! command -v openssl >/dev/null || ! python3 -c 'import ensurepip' 2>/dev/null; then
  echo 'LALUNE_PROGRESS|10|Устанавливаем зависимости…'
  command -v apt-get >/dev/null || { echo 'Нужны curl, sudo, openssl и Python с venv.'; exit 1; }
  export DEBIAN_FRONTEND=noninteractive
  apt-get -o DPkg::Lock::Timeout=60 update
  apt-get -o DPkg::Lock::Timeout=60 install -y curl ca-certificates sudo openssl python3-venv
fi
exec 9>/run/lock/lalune-panel-install.lock
flock -n 9 || { echo 'Панель уже устанавливается.'; exit 1; }
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
echo 'LALUNE_PROGRESS|30|Скачиваем LaLune Panel…'
curl -fLsS --proto '=https' --max-time 240 --retry 2 'https://github.com/mikhail384/LaLune1/releases/download/lalune-panel-preview-3/LaLune-Panel-vps-preview-3.tar.gz' -o "$work/panel.tar.gz"
printf '%s  %s\n' 'e73150063d7424831c4396a6e110910414e40e3f23253bc7e51538690cae0cfd' "$work/panel.tar.gz" | sha256sum -c
tar -xzf "$work/panel.tar.gz" -C "$work"
mode=install
[ ! -f /etc/lalune-panel/server.env ] || mode=update
echo 'LALUNE_PROGRESS|65|Настраиваем службу панели…'
bash "$work/LaLune-Panel/install-host.sh"
echo 'LALUNE_PROGRESS|90|Проверяем ответ панели…'
curl -fsS --retry 5 --retry-connrefused --max-time 5 http://127.0.0.1:8080/health >/dev/null
token=$(sed -n 's/^PANEL_TOKEN=//p' /etc/lalune-panel/server.env)
[ "${#token}" -ge 24 ] || { echo 'Не удалось прочитать токен панели.'; exit 1; }
printf 'LALUNE_PANEL||%s|\n' "$(printf '%s' "$token" | base64 -w0)"
printf 'LALUNE_RESULT|%s|8080\n' "$mode"

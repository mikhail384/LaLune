#!/usr/bin/env bash
set -euo pipefail
umask 077
[ "$(id -u)" -eq 0 ] || { echo 'Запусти установщик через sudo.' >&2; exit 1; }
gateway=$(command -v ttyd) || { echo 'Установи пакет ttyd.' >&2; exit 1; }
test -x /usr/bin/ssh
test -f /etc/lalune-panel/server.env
case "$gateway" in
  /usr/bin/ttyd|/usr/local/bin/ttyd) ;;
  *) echo 'ttyd должен быть установлен в системный каталог.' >&2; exit 1 ;;
esac
account=lalune-terminal
id "$account" >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin "$account"
known=/etc/lalune-terminal-hosts
temporary=$(mktemp)
trap 'rm -f -- "$temporary"' EXIT
for key in /etc/ssh/ssh_host_*_key.pub; do
  [ -r "$key" ] || continue
  read -r algo data _ < "$key"
  printf '127.0.0.1 %s %s\n' "$algo" "$data" >> "$temporary"
done
test -s "$temporary"
install -m 644 "$temporary" "$known"
cat > /etc/systemd/system/lalune-terminal.service <<UNIT
[Unit]
Description=LaLune loopback SSH terminal
After=network-online.target

[Service]
User=$account
WorkingDirectory=/tmp
ExecStart=$gateway -i 127.0.0.1 -p 7681 -m 4 -W /usr/bin/ssh -tt -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$known root@127.0.0.1
NoNewPrivileges=true
Restart=on-failure

[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now lalune-terminal.service
systemctl is-active --quiet lalune-terminal.service
echo 'SSH-терминал запущен на 127.0.0.1:7681. Требуется закрытый HTTPS reverse proxy с авторизацией.'

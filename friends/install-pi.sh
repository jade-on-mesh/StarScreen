#!/bin/sh
# Sets the StarScreen friends server up on a Raspberry Pi (64-bit) or any Linux with systemd: it starts
# with the machine and comes back by itself. Run it from the folder with the downloaded server:
#   sh install-pi.sh
set -eu
case "$(uname -m)" in
  aarch64) B=starscreen-friends-linux-arm64 ;;
  x86_64) B=starscreen-friends-linux-x86_64 ;;
  *) echo "This needs a 64-bit system (this one is $(uname -m))."; exit 1 ;;
esac
[ -f "$B" ] || { echo "Download $B from StarScreen's latest release into this folder first."; exit 1; }
sudo install -m 755 "$B" /usr/local/bin/starscreen-friends
sudo tee /etc/systemd/system/starscreen-friends.service >/dev/null <<'U'
[Unit]
Description=StarScreen friends server
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=/usr/local/bin/starscreen-friends --data /var/lib/starscreen-friends
DynamicUser=yes
StateDirectory=starscreen-friends
Restart=always
RestartSec=5
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
MemoryMax=128M

[Install]
WantedBy=multi-user.target
U
sudo systemctl daemon-reload
sudo systemctl enable --now starscreen-friends
sleep 1
systemctl --no-pager --lines=3 status starscreen-friends
echo
echo "Running. On your network it's at $(hostname -I | cut -d' ' -f1)"

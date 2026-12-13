#!/usr/bin/env bash
# Install microrack as a per-user systemd service so it plays on boot.
#
# No root is needed to install or run the service. For TRUE power-on start
# (before anyone logs in) one privileged command is printed at the end.
#
# Usage:  deploy/install-pi.sh
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
UNIT_SRC="$SCRIPT_DIR/microrack.service"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
BIN="$HOME/microrack/target/release/microrack"

if [ ! -x "$BIN" ]; then
    echo "microrack release binary not found at:"
    echo "    $BIN"
    echo
    echo "Build it first (live audio + MIDI + web control surface):"
    echo "    cd ~/microrack && cargo build --release --features \"live midi web\""
    exit 1
fi

echo "Installing user service -> $UNIT_DIR/microrack.service"
mkdir -p "$UNIT_DIR"
cp "$UNIT_SRC" "$UNIT_DIR/microrack.service"

systemctl --user daemon-reload
systemctl --user enable --now microrack.service

echo
echo "Done. Current status:"
systemctl --user --no-pager status microrack.service || true

cat <<EOF

microrack is now enabled and will start whenever you log in.

For it to start at POWER-ON, before any login (the real "black box" story),
run this ONE command once (it needs sudo):

    sudo loginctl enable-linger "$USER"

Handy commands:
    journalctl --user -u microrack -f        # follow the logs
    systemctl --user restart microrack       # restart (after editing config)
    systemctl --user stop microrack          # stop (graceful; no hung notes)
    systemctl --user disable --now microrack # turn off autostart

Change what it plays by editing:
    $UNIT_DIR/microrack.service
then:  systemctl --user daemon-reload && systemctl --user restart microrack
EOF

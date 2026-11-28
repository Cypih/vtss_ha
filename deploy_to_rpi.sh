#!/bin/sh
# Copy the Raspberry Pi build and config.xml to the Pi.
# Usage: RPI_HOST=pi@raspberrypi ./deploy_to_rpi.sh
set -e

RPI_HOST="${RPI_HOST:-pi@raspberrypi}"
RPI_DIR="${RPI_DIR:-/home/pi/vtss_ha}"
BINARY="target/arm-unknown-linux-musleabihf/release/vtss_ha"
cd "$(dirname "$0")"

[ -f "$BINARY" ] || { echo "ERROR: $BINARY not found, run ./build_for_rpi.sh first" >&2; exit 1; }
[ -f config.xml ] || { echo "ERROR: config.xml not found, copy it from config.xml.example" >&2; exit 1; }

echo "Deploying to $RPI_HOST:$RPI_DIR"
ssh "$RPI_HOST" "mkdir -p '$RPI_DIR'"
scp "$BINARY" config.xml "$RPI_HOST:$RPI_DIR/"
ssh "$RPI_HOST" "chmod +x '$RPI_DIR/vtss_ha'"
echo "Done. Restart the service with: ssh $RPI_HOST sudo systemctl restart vtss_ha"

#!/bin/bash
set -e

RPI_HOST="${RPI_HOST:-pi@raspberrypi}"
RPI_DIR="/home/pi/vtss_ha"
BINARY="target/arm-unknown-linux-musleabihf/release/vtss_ha"

echo "=== Deploying to Raspberry Pi ==="
echo ""

# Check if binary exists
if [ ! -f "$BINARY" ]; then
    echo "ERROR: Binary not found at $BINARY"
    echo "Please build first: ./build_for_rpi.sh"
    exit 1
fi

# Check if config.xml exists
if [ ! -f "config.xml" ]; then
    echo "ERROR: config.xml not found"
    echo "Please create it: cp config.xml.example config.xml"
    exit 1
fi

echo "[+] Creating directory on Raspberry Pi..."
ssh $RPI_HOST "mkdir -p $RPI_DIR"

echo "[+] Copying binary..."
scp $BINARY $RPI_HOST:$RPI_DIR/

echo "[+] Copying configuration..."
scp config.xml $RPI_HOST:$RPI_DIR/

echo "[+] Making binary executable..."
ssh $RPI_HOST "chmod +x $RPI_DIR/vtss_ha"

echo ""
echo "=== Deployment complete! ==="
echo ""
echo "To test on Raspberry Pi:"
echo "  ssh $RPI_HOST"
echo "  cd $RPI_DIR"
echo "  RUST_LOG=info ./vtss_ha"
echo ""

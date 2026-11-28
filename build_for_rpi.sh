#!/bin/sh
# Build a static binary for Raspberry Pi v1 (ARMv6, works with any glibc version).
set -e

TARGET="arm-unknown-linux-musleabihf"
cd "$(dirname "$0")"

if command -v rustup >/dev/null 2>&1; then
    rustup target list --installed | grep -qx "$TARGET" || rustup target add "$TARGET"
    cargo build --release --target "$TARGET"
elif command -v cross >/dev/null 2>&1; then
    cross build --release --target "$TARGET"
else
    echo "ERROR: install rustup (https://rustup.rs) or cross" >&2
    exit 1
fi

BINARY="target/$TARGET/release/vtss_ha"
echo
echo "Built: $BINARY ($(du -h "$BINARY" | cut -f1))"
echo "Deploy with: RPI_HOST=pi@<host> ./deploy_to_rpi.sh"

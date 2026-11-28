#!/bin/bash
set -e

echo "=== Building for Raspberry Pi v1 (ARMv6) ==="
echo ""
echo "Using musl target for static linking (no GLIBC dependencies)"
echo ""

TARGET="arm-unknown-linux-musleabihf"

# Check if 'cross' is available (preferred method)
if command -v cross &> /dev/null; then
    echo "[+] Using 'cross' for cross-compilation..."
    cross build --release --target=$TARGET
elif [ -f "$HOME/.cargo/bin/cross" ]; then
    echo "[+] Using 'cross' from ~/.cargo/bin for cross-compilation..."
    ~/.cargo/bin/cross build --release --target=$TARGET

elif command -v rustup &> /dev/null; then
    echo "[+] Using rustup/cargo for cross-compilation..."

    # Check if cross-compilation tools are installed
    if ! command -v arm-linux-gnueabihf-gcc &> /dev/null; then
        echo "ERROR: Cross-compilation toolchain not found!"
        echo "Please install it first:"
        echo "  sudo apt-get install gcc-arm-linux-gnueabihf"
        exit 1
    fi

    # Add Rust target if not already added
    if ! rustup target list | grep -q "arm-unknown-linux-gnueabihf (installed)"; then
        echo "[+] Adding Rust target for ARM..."
        rustup target add arm-unknown-linux-gnueabihf
    fi

    # Build for Raspberry Pi
    echo "[+] Building release binary for Raspberry Pi..."
    cargo build --release --target=$TARGET

else
    echo "ERROR: Neither 'cross' nor 'rustup' found!"
    echo ""
    echo "Option 1 (Recommended): Install 'cross' for easy cross-compilation:"
    echo "  cargo install cross --git https://github.com/cross-rs/cross"
    echo ""
    echo "Option 2: Install rustup to manage Rust toolchains:"
    echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    echo ""
    exit 1
fi

echo ""
echo "=== Build completed successfully! ==="
echo ""
echo "Binary location:"
echo "  target/$TARGET/release/vtss_ha"
echo ""
echo "Binary info:"
file target/$TARGET/release/vtss_ha | grep -o "statically linked" && echo "  ✓ Statically linked (no GLIBC dependencies)" || echo "  ⚠ Dynamically linked"
echo ""
echo "To copy to Raspberry Pi:"
echo "  scp target/$TARGET/release/vtss_ha pi@raspberrypi:/home/pi/vtss_ha/"
echo "  scp config.xml pi@raspberrypi:/home/pi/vtss_ha/"
echo ""

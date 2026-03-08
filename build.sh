#!/bin/bash
# Build-Skript für Cosmic CLAP Plugin und GUI

set -e

echo "=== Cosmic CLAP Build ==="

# Release-Build des gesamten Workspace
echo "Building workspace..."
cargo build --release

# Plugin-Pfad vorbereiten
CLAP_DIR="${HOME}/.clap"
mkdir -p "$CLAP_DIR"

# Plugin kopieren
echo "Copying CLAP plugin to $CLAP_DIR..."
cp target/release/libcosmic_clap_plugin.so "$CLAP_DIR/cosmic_clap.clap" 2>/dev/null || \
cp target/release/libcosmic_clap_plugin.dylib "$CLAP_DIR/cosmic_clap.clap" 2>/dev/null || \
echo "Warning: Could not find plugin library. Make sure to build with --features clap"

# GUI kopieren (optional, falls DAW sie nicht im target findet)
echo "GUI binary is at: target/release/cosmic-clap-gui"

echo ""
echo "=== Build Complete ==="
echo "Plugin: $CLAP_DIR/cosmic_clap.clap"
echo "GUI:    target/release/cosmic-clap-gui"
echo ""
echo "Starte deine DAW und lade das Plugin!"

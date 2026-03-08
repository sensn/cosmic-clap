#!/bin/bash

# Farben für die Ausgabe
GREEN='\033[0;32m'
BLUE='\033[0;34m'
NC='\033[0m'

echo -e "${BLUE}🔨 Starte Build-Prozess...${NC}"

# 1. Alles bauen
cargo build --release

if [ $? -ne 0 ]; then
    echo "❌ Build fehlgeschlagen!"
    exit 1
fi

# 2. Zielverzeichnis vorbereiten
CLAP_DIR="$HOME/.clap"
mkdir -p "$CLAP_DIR"

echo -e "${BLUE}📂 Installiere in $CLAP_DIR...${NC}"

# 3. Plugin kopieren und umbenennen
cp target/release/libcosmic_clap_plugin.so "$CLAP_DIR/cosmic-clap.clap"

# 4. GUI-Binary kopieren
cp target/release/cosmic-clap-gui "$CLAP_DIR/cosmic-clap-gui"

# 5. Berechtigungen setzen
chmod +x "$CLAP_DIR/cosmic-clap-gui"

echo -e "${GREEN}✅ Installation abgeschlossen!${NC}"
echo -e "Plugin: ${BLUE}$CLAP_DIR/cosmic-clap.clap${NC}"
echo -e "GUI:    ${BLUE}$CLAP_DIR/cosmic-clap-gui${NC}"
echo ""
echo "Du kannst das Plugin jetzt in Bitwig, Reaper oder mit 'clap-info' testen."

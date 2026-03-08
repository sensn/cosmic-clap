use nih_plug::prelude::*;
use cosmic_clap_plugin::CosmicClapPlugin; // Name deines Crates

fn main() {
    // Startet das Plugin als eigenständige App mit Default-Audio-Backend (Jack/ALSA/CPAL)
    nih_export_standalone::<CosmicClapPlugin>();
}

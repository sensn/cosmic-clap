//! CLAP-Plugin mit nih-plug und IPC-Unterstützung für libcosmic-GUI.
//!
//! Dieses Plugin ist "headless" – es startet eine externe GUI-Anwendung,
//! die über Unix Domain Sockets mit dem Audio-Kern kommuniziert.

use cosmic_clap_common::{PluginCommand, PluginResponse};
use nih_plug::prelude::*;
use std::io::{BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use uuid::Uuid;
use nih_plug::prelude::Param;
/// Das Haupt-Plugin-Struct.
pub struct CosmicClapPlugin {
    params: Arc<MyParams>,
    /// Pfad zum Socket für diese Instanz
    socket_path: Arc<Mutex<Option<String>>>,
    /// Shared State für Metering-Daten
    meter_state: Arc<MeterState>,
    /// Flag, ob der Socket-Thread bereits gestartet wurde
    socket_thread_started: AtomicBool,
}

/// Geteilter Zustand für Metering und Kommunikation.
pub struct MeterState {
    /// Aktueller Pegelwert (0.0 bis 1.0) - gespeichert als u32 für atomare Operationen
    pub meter_level: AtomicU32,
    /// Flag für neue Metering-Daten
    pub meter_updated: AtomicBool,
    /// Aktueller Gain-Wert (atomar für Thread-Sicherheit)
    pub current_gain: AtomicU32,
}

impl MeterState {
    fn new() -> Self {
        Self {
            meter_level: AtomicU32::new(0),
            meter_updated: AtomicBool::new(false),
            current_gain: AtomicU32::new(f32::to_bits(1.0)), // Default gain = 1.0
        }
    }

    fn set_level(&self, level: f32) {
        self.meter_level.store(level.to_bits(), Ordering::Relaxed);
        self.meter_updated.store(true, Ordering::Release);
    }

    fn get_level(&self) -> f32 {
        f32::from_bits(self.meter_level.load(Ordering::Relaxed))
    }

    fn set_gain(&self, gain: f32) {
        self.current_gain.store(gain.to_bits(), Ordering::Relaxed);
    }

    fn get_gain(&self) -> f32 {
        f32::from_bits(self.current_gain.load(Ordering::Relaxed))
    }
}

impl Default for MeterState {
    fn default() -> Self {
        Self::new()
    }
}

/// Parameter-Definition für das Plugin.
#[derive(Params)]
pub struct MyParams {
    /// Gain-Parameter (0.0 bis 2.0) - wird von der GUI überschrieben
    #[id = "gain"]
    pub gain: FloatParam,
}

impl Default for MyParams {
    fn default() -> Self {
        Self {
            gain: FloatParam::new(
                "Gain",
                1.0,
                FloatRange::Linear {
                    min: 0.0,
                    max: 2.0,
                },
            )
            .with_unit("x"),
        }
    }
}

impl MyParams {
    /// Mapping von Index (IPC) zu Parameter (nih-plug)
    /// Dies würde von faust2clap generiert werden.
    pub fn set_parameter(&self, index: u32, value: f32) {
        match index {
            // Setze den Gain-Wert direkt für sofortige Wirkung
            0 => {
                eprintln!("DEBUG SetParam: index={} value={}", index, value);
                // Direktes Setzen des smoothed-Wertes für sofortige Wirkung
                self.gain.smoothed.reset(value);
            }
            _ => eprintln!("Unknown parameter index: {}", index),
        }
    }

    pub fn get_all_params(&self) -> Vec<(u32, f32)> {
        vec![
            (0, self.gain.value()),
        ]
    }
}

impl Default for CosmicClapPlugin {
    fn default() -> Self {
        Self {
            params: Arc::new(MyParams::default()),
            socket_path: Arc::new(Mutex::new(None)),
            meter_state: Arc::new(MeterState::new()),
            socket_thread_started: AtomicBool::new(false),
        }
    }
}

impl Plugin for CosmicClapPlugin {
    const NAME: &'static str = "Cosmic CLAP";
    const VENDOR: &'static str = "YourName";
    const URL: &'static str = "https://example.com";
    const EMAIL: &'static str = "info@example.com";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    // Audio-I/O-Layouts: Stereo (Default)
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: Some(NonZeroU32::new(2).unwrap()),
        main_output_channels: Some(NonZeroU32::new(2).unwrap()),
        aux_input_ports: &[],
        aux_output_ports: &[],
        names: PortNames::const_default(),
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;
    const HARD_REALTIME_ONLY: bool = false;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        Arc::clone(&self.params) as Arc<dyn Params>
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        _buffer_config: &BufferConfig,
        _context: &mut impl InitContext<Self>,
    ) -> bool {
        true
    }

    fn reset(&mut self) {
        // Reset-Logik bei Bedarf
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        // Hole den Gain-Wert aus dem atomaren State (thread-safe)
        let gain = self.meter_state.get_gain();

        // Audio verarbeiten (einfache Gain-Anwendung)
        for channel in buffer.iter_samples() {
            for sample in channel {
                *sample *= gain;
            }
        }

        // Metering-Wert berechnen (RMS über den aktuellen Block)
        let mut sum = 0.0;
        let mut count = 0;
        for channel in buffer.iter_samples() {
            for sample in channel {
                sum += sample.abs();
                count += 1;
            }
        }
        let meter = if count > 0 {
            (sum / count as f32).min(1.0)
        } else {
            0.0
        };

        // Meter-State aktualisieren
        self.meter_state.set_level(meter);

        ProcessStatus::Normal
    }

    fn deactivate(&mut self) {}

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        // Verhindern, dass mehrere Threads gleichzeitig den Socket starten
        if self.socket_thread_started.swap(true, Ordering::SeqCst) {
            return None;
        }

        // Eindeutige ID für diese Plugin-Instanz generieren
        let instance_id = Uuid::new_v4().to_string();
        let socket_path = format!("/tmp/cosmic_clap_{}.sock", instance_id);

        // Alten Socket aufräumen, falls vorhanden
        let _ = std::fs::remove_file(&socket_path);

        // Socket-Pfad speichern
        *self.socket_path.lock().unwrap() = Some(socket_path.clone());

        // GUI-Anwendung starten
        let gui_path = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .map(|mut p| {
                p.push("cosmic-clap-gui");
                p
            })
            .unwrap_or_else(|| std::path::PathBuf::from("cosmic-clap-gui"));

        match std::process::Command::new(&gui_path)
            .arg("--socket")
            .arg(&socket_path)
            .spawn()
        {
            Ok(_) => {
                // Socket-Server in einem separaten Thread starten
                let params = Arc::clone(&self.params);
                let meter_state = Arc::clone(&self.meter_state);
                let socket_path_clone = socket_path.clone();

                thread::spawn(move || {
                    start_socket_server(&socket_path_clone, params, meter_state);
                });
            }
            Err(e) => {
                eprintln!("Fehler beim Starten der GUI: {}", e);
            }
        }

        // Keine eingebettete Editor-GUI – die externe App übernimmt
        None
    }
}

impl ClapPlugin for CosmicClapPlugin {
    const CLAP_ID: &'static str = "com.example.cosmic-clap";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("A CLAP plugin with libcosmic GUI");
    const CLAP_MANUAL_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Stereo,
        ClapFeature::Mono,
        ClapFeature::Utility,
    ];
}

impl Vst3Plugin for CosmicClapPlugin {
    const VST3_CLASS_ID: [u8; 16] = *b"CosmicClap000000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Tools];
}

/// Startet den Socket-Server für IPC-Kommunikation.
///
/// Dieser Thread läuft solange, bis die Verbindung getrennt wird
/// oder das Plugin entladen wird.
fn start_socket_server(
    socket_path: &str,
    params: Arc<MyParams>,
    meter_state: Arc<MeterState>,
) {
    // UnixListener erstellen
    let listener = match UnixListener::bind(socket_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Fehler beim Erstellen des Sockets {}: {}", socket_path, e);
            return;
        }
    };

    // Auf eingehende Verbindungen warten
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                handle_client(stream, Arc::clone(&params), Arc::clone(&meter_state));
            }
            Err(e) => {
                eprintln!("Fehler bei eingehender Verbindung: {}", e);
                break;
            }
        }
    }

    // Socket beim Beenden aufräumen
    let _ = std::fs::remove_file(socket_path);
}

/// Verarbeitet eine Client-Verbindung (die GUI).
fn handle_client(
    stream: UnixStream,
    params: Arc<MyParams>,
    meter_state: Arc<MeterState>,
) {
    let stream_reader = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => { eprintln!("Failed to clone stream: {}", e); return; }
    };
    let mut stream_writer = stream;
    
    let mut reader = BufReader::new(stream_reader);

    // Setze initialen Gain-Wert
    meter_state.set_gain(params.gain.value());

    // Sende initialen Zustand
    let initial_state = PluginResponse::CurrentState { params: params.get_all_params() };
    if bincode::serialize_into(&mut stream_writer, &initial_state).is_ok() {
        let _ = stream_writer.flush();
    }

    // Eingehende Befehle verarbeiten
    loop {
        match bincode::deserialize_from::<_, PluginCommand>(&mut reader) {
            Ok(command) => match command {
                PluginCommand::SetParam(index, value) => {
                    eprintln!("DEBUG handle_client: SetParam index={} value={}", index, value);
                    // Update nih-plug parameter (für Host-Automatisierung)
                    params.set_parameter(index, value);
                    // Setze den Gain-Wert im atomaren State für den process()-Callback
                    meter_state.set_gain(value);
                    eprintln!("DEBUG meter_state.set_gain: {}", value);
                }
                PluginCommand::RequestState => {
                    let response = PluginResponse::CurrentState { params: params.get_all_params() };
                    if bincode::serialize_into(&mut stream_writer, &response).is_err() {
                        break; // Stop if we can't write to the GUI
                    }
                    let _ = stream_writer.flush();
                }
            },
            Err(_) => {
                // Verbindung getrennt oder Fehler
                break;
            }
        }

        // Metering-Daten senden, wenn aktualisiert
        if meter_state.meter_updated.swap(false, Ordering::AcqRel) {
            let response = PluginResponse::MeterUpdate(meter_state.get_level());
            if bincode::serialize_into(&mut stream_writer, &response).is_err() {
                break;
            }
            let _ = stream_writer.flush();
        }

        // Kurze Pause, um CPU-Last zu reduzieren
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

impl Drop for CosmicClapPlugin {
    fn drop(&mut self) {
        // Socket aufräumen
        if let Some(ref path) = *self.socket_path.lock().unwrap() {
            let _ = std::fs::remove_file(path);
        }
    }
}

// Exportiere das Plugin für CLAP
nih_export_clap!(CosmicClapPlugin);

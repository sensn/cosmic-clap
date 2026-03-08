//! CLAP-Plugin mit nih-plug und IPC-Unterstützung für libcosmic-GUI.

use cosmic_clap_common::{PluginCommand, PluginResponse};
use crossbeam_channel::{bounded, Receiver, Sender};
use nih_plug::prelude::*;
use std::io::{BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use uuid::Uuid;

pub struct CosmicClapPlugin {
    params: Arc<MyParams>,
    socket_path: Arc<Mutex<Option<String>>>,
    meter_state: Arc<MeterState>,
    socket_thread_started: AtomicBool,
    ipc_tx: Sender<PluginCommand>,
    ipc_rx: Receiver<PluginCommand>,
    gui_context: Arc<Mutex<Option<Arc<dyn GuiContext>>>>,
}

pub struct MeterState {
    pub meter_level: AtomicU32,
    pub meter_updated: AtomicBool,
    pub current_gain: AtomicU32,
}

impl MeterState {
    fn new() -> Self {
        Self {
            meter_level: AtomicU32::new(0),
            meter_updated: AtomicBool::new(false),
            current_gain: AtomicU32::new(f32::to_bits(1.0)),
        }
    }
    fn set_level(&self, level: f32) {
        self.meter_level.store(level.to_bits(), Ordering::Relaxed);
        self.meter_updated.store(true, Ordering::Release);
    }
    fn get_level(&self) -> f32 { f32::from_bits(self.meter_level.load(Ordering::Relaxed)) }
    fn set_gain(&self, gain: f32) { self.current_gain.store(gain.to_bits(), Ordering::Relaxed); }
    fn get_gain(&self) -> f32 { f32::from_bits(self.current_gain.load(Ordering::Relaxed)) }
}

#[derive(Params)]
pub struct MyParams {
    #[id = "gain"]
    pub gain: FloatParam,
}

impl Default for MyParams {
    fn default() -> Self {
        Self {
            gain: FloatParam::new("Gain", 1.0, FloatRange::Linear { min: 0.0, max: 2.0 })
                .with_unit("x"),
        }
    }
}

impl MyParams {
    /// Gibt alle aktuellen Parameterwerte für die GUI-Initialisierung zurück
    pub fn get_all_params(&self) -> Vec<(u32, f32)> {
        vec![(0, self.gain.value())]
    }
}

/// Proxy-Editor für externe GUIs
struct ExternalEditorProxy {
    gui_context: Arc<Mutex<Option<Arc<dyn GuiContext>>>>,
}

impl Editor for ExternalEditorProxy {
    fn spawn(&self, _parent: ParentWindowHandle, context: Arc<dyn GuiContext>) -> Box<dyn std::any::Any + Send> {
        *self.gui_context.lock().unwrap() = Some(context);
        Box::new(()) 
    }
    fn size(&self) -> (u32, u32) { (1, 1) }
    fn set_scale_factor(&self, _factor: f32) -> bool { true }
    fn param_value_changed(&self, _id: &str, _value: f32) {}
    fn param_modulation_changed(&self, _id: &str, _modulation_offset: f32) {}
    fn param_values_changed(&self) {}
}

impl Default for CosmicClapPlugin {
    fn default() -> Self {
        let (tx, rx) = bounded(100);
        Self {
            params: Arc::new(MyParams::default()),
            socket_path: Arc::new(Mutex::new(None)),
            meter_state: Arc::new(MeterState::new()),
            socket_thread_started: AtomicBool::new(false),
            ipc_tx: tx,
            ipc_rx: rx,
            gui_context: Arc::new(Mutex::new(None)),
        }
    }
}

impl Plugin for CosmicClapPlugin {
    const NAME: &'static str = "Cosmic CLAP";
    const VENDOR: &'static str = "YourName";
    const URL: &'static str = "https://example.com";
    const EMAIL: &'static str = "info@example.com";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: std::num::NonZeroU32::new(2),
        main_output_channels: std::num::NonZeroU32::new(2),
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

    fn params(&self) -> Arc<dyn Params> { Arc::clone(&self.params) as Arc<dyn Params> }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        while let Ok(cmd) = self.ipc_rx.try_recv() {
            if let PluginCommand::SetParam(0, val) = cmd {
                self.meter_state.set_gain(val);
                self.params.gain.smoothed.reset(val);
            }
        }

        let gain = self.meter_state.get_gain();
        for channel in buffer.iter_samples() {
            for sample in channel { *sample *= gain; }
        }

        let mut sum = 0.0;
        let mut count = 0;
        for channel in buffer.iter_samples() {
            for sample in channel { sum += sample.abs(); count += 1; }
        }
        self.meter_state.set_level(if count > 0 { (sum / count as f32).min(1.0) } else { 0.0 });

        ProcessStatus::Normal
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        if !self.socket_thread_started.swap(true, Ordering::SeqCst) {
            let instance_id = Uuid::new_v4().to_string();
            let socket_path = format!("/tmp/cosmic_clap_{}.sock", instance_id);
            let _ = std::fs::remove_file(&socket_path);
            *self.socket_path.lock().unwrap() = Some(socket_path.clone());

         /*    let gui_path = std::env::current_exe().ok()
                .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                .map(|mut p| { p.push("cosmic-clap-gui"); p })
                .unwrap_or_else(|| std::path::PathBuf::from("cosmic-clap-gui")); */

            // In plugin/src/lib.rs innerhalb von fn editor()

// Wir versuchen den Pfad der Library selbst zu finden (nicht der DAW EXE)
let gui_path = {
    // 1. Priorität: Suche direkt neben der Plugin-Library (~/.clap/cosmic-clap-gui)
    // Wir nutzen hierfür ein Hilfsmittel, um den Pfad der .so / .clap Datei zu raten
    let plugin_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    let mut path = plugin_dir.clone();
    path.push("cosmic-clap-gui");

    if path.exists() {
        path
    } else {
        // 2. Priorität: Fallback auf Standard-Installationspfad
        let mut home_clap = std::env::home_dir().unwrap_or_default();
        home_clap.push(".clap/cosmic-clap-gui");
        
        if home_clap.exists() {
            home_clap
        } else {
            // 3. Priorität: Globaler Pfad
            std::path::PathBuf::from("/usr/local/bin/cosmic-clap-gui")
        }
    }
};

nih_log!("Starte GUI von Pfad: {:?}", gui_path);



            let _ = std::process::Command::new(&gui_path).arg("--socket").arg(&socket_path).spawn();

            let ipc_tx = self.ipc_tx.clone();
            let meter_state = self.meter_state.clone();
            let gui_ctx = self.gui_context.clone();
            let params = self.params.clone();
            
            thread::spawn(move || {
                start_socket_server(&socket_path, ipc_tx, meter_state, gui_ctx, params);
            });
        }

        Some(Box::new(ExternalEditorProxy {
            gui_context: self.gui_context.clone(),
        }))
    }
}

fn start_socket_server(path: &str, ipc_tx: Sender<PluginCommand>, meter_state: Arc<MeterState>, gui_ctx: Arc<Mutex<Option<Arc<dyn GuiContext>>>>, params: Arc<MyParams>) {
    let listener = UnixListener::bind(path).unwrap();
    for stream in listener.incoming() {
        if let Ok(mut stream) = stream {
            stream.set_nonblocking(true).unwrap();
            let ipc_tx = ipc_tx.clone();
            let meter_state = meter_state.clone();
            let gui_ctx = gui_ctx.clone();
            let params = params.clone();
            
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    if let Ok(cmd) = bincode::deserialize_from::<_, PluginCommand>(&mut reader) {
                        match cmd {
                            PluginCommand::SetParam(0, val) => {
                                let _ = ipc_tx.try_send(cmd);
                                
                                if let Some(ctx) = gui_ctx.lock().unwrap().as_ref() {
                                    let plain = params.gain.preview_plain(val);
                                    unsafe {
                                        ctx.raw_set_parameter_normalized(params.gain.as_ptr(), plain);
                                    }
                                }
                            },
                            PluginCommand::RequestState => {
                                let resp = PluginResponse::CurrentState { params: params.get_all_params() };
                                let _ = bincode::serialize_into(&mut stream, &resp);
                                let _ = stream.flush();
                            },
                            _ => {}
                        }
                    }
                    if meter_state.meter_updated.swap(false, Ordering::Acquire) {
                        let resp = PluginResponse::MeterUpdate(meter_state.get_level());
                        let _ = bincode::serialize_into(&mut stream, &resp);
                    }
                    thread::sleep(std::time::Duration::from_millis(10));
                }
            });
        }
    }
}

impl ClapPlugin for CosmicClapPlugin {
    const CLAP_ID: &'static str = "com.example.cosmic-clap";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Cosmic libcosmic Plugin");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo];
}
impl Vst3Plugin for CosmicClapPlugin {
    const VST3_CLASS_ID: [u8; 16] = *b"CosmicClap000000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}
nih_export_clap!(CosmicClapPlugin);
nih_export_vst3!(CosmicClapPlugin);

//! Gemeinsame Typen für die IPC-Kommunikation zwischen Plugin und GUI.
//!
//! Dieses Crate wird sowohl vom CLAP-Plugin als auch von der libcosmic-GUI genutzt,
//! um eine typsichere binäre Kommunikation über Unix Domain Sockets zu ermöglichen.

use serde::{Deserialize, Serialize};

/// Befehle von der GUI zum Plugin.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum PluginCommand {
    /// Parameter setzen (Index, Wert)
    SetParam(u32, f32),
    /// Anfrage des aktuellen Plugin-Zustands
    RequestState,
}

/// Antworten vom Plugin zur GUI.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum PluginResponse {
    /// Metering-Daten (Pegelanzeige)
    MeterUpdate(f32),
    /// Aktueller Zustand aller Parameter
    CurrentState { params: Vec<(u32, f32)> },
}

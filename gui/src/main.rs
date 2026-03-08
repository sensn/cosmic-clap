//! libcosmic-GUI für das Cosmic CLAP Plugin.

use cosmic_clap_common::{PluginCommand, PluginResponse};
use clap::Parser;
use cosmic::{prelude::*, Application, Task};
use cosmic::widget::{column, row, slider, text, container};
use cosmic::iced::{Subscription, stream};
use cosmic::iced::futures::SinkExt;
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;

/// CLI-Argumente für die GUI-App.
#[derive(Parser, Debug, Clone)]
#[command(name = "cosmic-clap-gui")]
pub struct GuiArgs {
    /// Pfad zum Unix Socket des Plugins
    #[arg(short, long)]
    pub socket: String,
}

#[derive(Debug, Clone)]
struct Control {
    index: u32,
    label: String,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
}

pub struct CosmicClapGui {
    core: cosmic::app::Core,
    socket_path: String,
    controls: Vec<Control>,
    meter: f32,
    stream: Option<UnixStream>,
}

#[derive(Debug, Clone)]
pub enum Message {
    ParamChanged(u32, f32),
    FromPlugin(PluginResponse),
    Tick,
}

impl Application for CosmicClapGui {
    type Executor = cosmic::executor::Default;
    type Flags = GuiArgs;
    type Message = Message;
    const APP_ID: &'static str = "com.example.cosmic-clap-gui";

    fn core(&self) -> &cosmic::app::Core { &self.core }
    fn core_mut(&mut self) -> &mut cosmic::app::Core { &mut self.core }

    fn init(core: cosmic::app::Core, flags: Self::Flags) -> (Self, Task<cosmic::Action<Message>>) {
        let socket_path = flags.socket.clone();
        let controls = vec![
            Control {
                index: 0,
                label: "Gain".to_string(),
                value: 1.0, // Default, wird durch RequestState überschrieben
                min: 0.0,
                max: 2.0,
                step: 0.01,
            },
        ];

        let mut app = Self {
            core,
            socket_path,
            controls,
            meter: 0.0,
            stream: None,
        };

        // Verbindung herstellen und sofort den aktuellen Status vom Plugin abfragen
        app.connect_stream();
        app.send_command(PluginCommand::RequestState);

        (app, Task::none())
    }

    fn update(&mut self, message: Message) -> Task<cosmic::Action<Message>> {
        match message {
            Message::ParamChanged(index, value) => {
                if let Some(c) = self.controls.iter_mut().find(|c| c.index == index) {
                    c.value = value;
                }
                // Befehl an das Plugin senden
                self.send_command(PluginCommand::SetParam(index, value));
            }
            Message::FromPlugin(response) => match response {
                PluginResponse::MeterUpdate(level) => {
                    self.meter = level;
                }
                PluginResponse::CurrentState { params } => {
                    // Alle Slider auf den Stand des Plugins bringen
                    for (idx, val) in params {
                        if let Some(c) = self.controls.iter_mut().find(|c| c.index == idx) {
                            c.value = val;
                        }
                    }
                }
            },
            Message::Tick => {}
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let mut content = column().spacing(20);
        content = content.push(text("Cosmic CLAP Plugin").size(24));

        for control in &self.controls {
            let label = text(&control.label);
            let s = slider(
                control.min..=control.max,
                control.value,
                move |v| Message::ParamChanged(control.index, v)
            ).step(control.step);
            
            content = content.push(
                column()
                    .push(label)
                    .push(row().spacing(10).push(s).push(text(format!("{:.2}", control.value))))
            );
        }

        content = content.push(text(format!("Meter: {:.1}%", self.meter * 100.0)));
        
        // Meter-Balken Visualisierung
        let meter_width = self.meter.clamp(0.0, 1.0) * 200.0;
        let meter_bar = container(column().width(meter_width).height(20))
            .style(|_theme| {
                container::Style {
                    background: Some(cosmic::iced::Background::Color(cosmic::iced::Color::from_rgb(0.0, 0.8, 0.0))),
                    ..Default::default()
                }
            });
        
        content = content.push(meter_bar);
        container(content).padding(20).into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let path = self.socket_path.clone();
        // Moderne iced/libcosmic Subscription-Syntax via stream::channel
        Subscription::run_with_id(
            "plugin-ipc-listener",
            stream::channel(100, move |mut output| async move {
                loop {
                    if let Ok(stream) = UnixStream::connect(&path) {
                        let mut reader = BufReader::new(stream);
                        // Empfange Nachrichten vom Plugin (Meter, State-Antworten)
                        while let Ok(response) = bincode::deserialize_from::<_, PluginResponse>(&mut reader) {
                            let _ = output.send(Message::FromPlugin(response)).await;
                        }
                    }
                    // Kurze Pause bei Verbindungsverlust (z.B. Plugin wird entladen)
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
            })
        )
    }
}

impl CosmicClapGui {
    fn connect_stream(&mut self) {
        if let Ok(stream) = UnixStream::connect(&self.socket_path) {
            self.stream = Some(stream);
        }
    }

    fn send_command(&mut self, cmd: PluginCommand) {
        if let Some(mut stream) = self.stream.as_ref() {
            let _ = bincode::serialize_into(&mut stream, &cmd);
            let _ = stream.flush();
        } else {
            // Versuche reconnect, falls der Command gesendet werden soll aber kein Stream da ist
            if let Ok(mut stream) = UnixStream::connect(&self.socket_path) {
                let _ = bincode::serialize_into(&mut stream, &cmd);
                let _ = stream.flush();
                self.stream = Some(stream);
            }
        }
    }
}

fn main() -> Result<(), cosmic::iced::Error> {
    let args = GuiArgs::parse();
    // Nutze cosmic::app::run für das libcosmic Framework
    cosmic::app::run::<CosmicClapGui>(cosmic::app::Settings::default(), args)
}

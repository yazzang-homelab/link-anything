pub mod auth;
#[cfg(feature = "gui")]
pub mod autostart;
pub mod client_cli;
mod codec_choice;
pub mod config;
pub mod discovery;
pub mod files;
#[cfg(feature = "gui")]
pub mod gui;
pub mod host_priority;
pub mod input_executor;
pub mod known_hosts;
pub mod local_admin;
mod refine_pace;
pub mod rtc;
pub mod server;
pub mod stay_awake;
pub mod tls;
pub mod video;
pub mod video_backlog;
pub mod video_budget;

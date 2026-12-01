//! Application layer: use cases, ports and the unit of work. Depends on the domain only;
//! infrastructure implements the ports and the Tauri shell wires them together.

pub mod browser;
pub mod content;
pub mod dashboard;
pub mod deck_export;
pub mod error;
pub mod grammar;
pub mod jobs;
pub mod learning;
pub mod llm;
pub mod management;
pub mod optimizer;
pub mod ports;
pub mod reminders;
pub mod repositories;
pub mod settings;
pub mod stats;
pub mod study;
pub mod telemetry;
pub mod transfer;

pub use error::{AppError, AppResult, DetailValue};

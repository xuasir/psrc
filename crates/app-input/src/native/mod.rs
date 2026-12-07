use super::*;
use crate::hid::{Model, Transport};
pub enum Event {
    Added(Device),
    Removed(String),
    Sample(String, InputState, Option<f32>, bool, Option<String>),
    FeedbackReady(String),
    MicrophoneToggle(String),
    Microphone(String, (u8, [u8; 71])),
    Details(String, crate::dualsense::Details),
    #[cfg(target_os = "macos")]
    Reset,
    Error(String),
}
#[cfg(target_os = "macos")]
mod apple;
#[cfg(target_os = "macos")]
pub use apple::Driver;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::Driver;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub struct Driver;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl Driver {
    pub fn new() -> Result<Self, String> {
        Ok(Self)
    }
    pub fn poll(&mut self) -> Vec<Event> {
        Vec::new()
    }
    pub fn output(&mut self, _: &str, _: &Effects) -> Result<(), String> {
        Ok(())
    }
}

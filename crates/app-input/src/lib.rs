//! 原生输入统一归属与反馈；协议发送继续由已有 Takion 调度。
pub mod dualsense;
pub mod hid;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod host;
pub mod motion;
pub mod router;
pub use psengine_takion::input::{InputState, Touch};
pub use router::{Config, Router};

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod haptics;

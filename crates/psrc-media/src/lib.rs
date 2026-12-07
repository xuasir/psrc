//! 原生平台共用媒体所有权、时钟与编解码契约。
pub mod audio;
pub mod audio_route;
pub mod capture;
pub mod color;
pub mod diagnostics;
pub mod packets;
pub mod stream;
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "ios",
    target_os = "linux"
))]
pub mod voice;

#[cfg(any(test, all(target_os = "windows", feature = "windows-runtime")))]
mod recovery;

#[cfg(all(target_os = "macos", feature = "apple-runtime"))]
pub mod apple;

#[cfg(all(target_os = "windows", feature = "windows-runtime"))]
pub mod windows;

pub mod geometry;

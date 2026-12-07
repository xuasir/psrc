//! 移动 ABI 兼容包装，媒体所有权与时钟由共享核心实现。
pub use psrc_media::packets::*;

#[no_mangle]
pub extern "C" fn psrc_mobile_clock_ns() -> u64 {
    psrc_media_clock_ns()
}

/// # Safety
/// lease 来自正式媒体 poll，调用方只释放一次。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_packet_free(lease: *mut std::ffi::c_void) {
    psrc_media_packet_free(lease);
}

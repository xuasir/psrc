//! 平台 DF 能力与原 socket 设置恢复，依据 docs/protocol/senkusha.md。
use std::{io, net::UdpSocket};
pub(super) struct DfGuard {
    socket: UdpSocket,
    previous: i32,
    ipv6: bool,
}
impl DfGuard {
    pub fn enable(socket: &UdpSocket) -> io::Result<Self> {
        let owned = socket.try_clone()?;
        let ipv6 = socket.peer_addr()?.is_ipv6();
        let previous = option(socket, ipv6, None)?;
        option(socket, ipv6, Some(enabled_value()))?;
        Ok(Self {
            socket: owned,
            previous,
            ipv6,
        })
    }
}
impl Drop for DfGuard {
    fn drop(&mut self) {
        let _ = option(&self.socket, self.ipv6, Some(self.previous));
    }
}
#[cfg(any(target_os = "linux", target_os = "android"))]
fn enabled_value() -> i32 {
    2
}
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn enabled_value() -> i32 {
    1
}
#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios"
))]
fn option(socket: &UdpSocket, ipv6: bool, value: Option<i32>) -> io::Result<i32> {
    use std::os::fd::AsRawFd;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let name = if ipv6 {
        libc::IPV6_MTU_DISCOVER
    } else {
        libc::IP_MTU_DISCOVER
    };
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let name = if ipv6 {
        libc::IPV6_DONTFRAG
    } else {
        libc::IP_DONTFRAG
    };
    let level = if ipv6 {
        libc::IPPROTO_IPV6
    } else {
        libc::IPPROTO_IP
    };
    let mut v = value.unwrap_or(0);
    let mut size = std::mem::size_of::<i32>() as libc::socklen_t;
    // 指针指向有效 i32，长度与系统 sockopt ABI 一致。
    let status = unsafe {
        if value.is_some() {
            libc::setsockopt(
                socket.as_raw_fd(),
                level,
                name,
                (&v as *const i32).cast(),
                size,
            )
        } else {
            libc::getsockopt(
                socket.as_raw_fd(),
                level,
                name,
                (&mut v as *mut i32).cast(),
                &mut size,
            )
        }
    };
    if status < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(v)
    }
}
#[cfg(windows)]
fn option(socket: &UdpSocket, ipv6: bool, value: Option<i32>) -> io::Result<i32> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        getsockopt, setsockopt, WSAGetLastError, IPPROTO_IP, IPPROTO_IPV6, IPV6_DONTFRAG,
        IP_DONTFRAGMENT, SOCKET, SOCKET_ERROR,
    };
    let level = if ipv6 { IPPROTO_IPV6 } else { IPPROTO_IP };
    let name = if ipv6 { IPV6_DONTFRAG } else { IP_DONTFRAGMENT };
    let mut v = value.unwrap_or(0);
    let mut size = 4;
    let status = unsafe {
        if value.is_some() {
            setsockopt(
                socket.as_raw_socket() as SOCKET,
                level,
                name,
                (&v as *const i32).cast(),
                size,
            )
        } else {
            getsockopt(
                socket.as_raw_socket() as SOCKET,
                level,
                name,
                (&mut v as *mut i32).cast(),
                &mut size,
            )
        }
    };
    if status == SOCKET_ERROR {
        Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }))
    } else {
        Ok(v)
    }
}
#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios"
)))]
fn option(_: &UdpSocket, _: bool, _: Option<i32>) -> io::Result<i32> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "DF 能力待平台支持",
    ))
}

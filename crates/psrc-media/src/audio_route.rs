//! 主音频端点独立于 USB 控制器音频端点。
pub fn is_controller_audio_name(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("dualsense")
        || name.contains("dualshock")
        || name.contains("wireless controller")
        || name.contains("无线控制器")
}

pub struct OutputEndpoint<'a> {
    pub id: &'a str,
    pub controller_audio: bool,
}

/// 设备关联字段补齐前，只接受唯一 USB 手柄和唯一控制器输入端点。
pub fn controller_input<'a>(
    endpoints: impl Iterator<Item = (&'a str, &'a str)>,
    usb_controllers: usize,
) -> Result<&'a str, &'static str> {
    let mut candidates = endpoints.filter(|(_, name)| is_controller_audio_name(name));
    let first = candidates
        .next()
        .ok_or("controller_microphone_unavailable")?;
    if usb_controllers != 1 || candidates.next().is_some() {
        return Err("controller_audio_ambiguous");
    }
    Ok(first.0)
}

pub fn primary_output<'a>(
    endpoints: &[OutputEndpoint<'a>],
    requested: Option<&str>,
    default: Option<&str>,
) -> Option<&'a str> {
    if let Some(requested) = requested {
        let selected = endpoints.iter().find(|endpoint| endpoint.id == requested)?;
        return (!selected.controller_audio).then_some(selected.id);
    }
    // 系统默认被 USB 手柄接管时，主音频仍选择普通播放端点。
    default
        .and_then(|id| {
            endpoints
                .iter()
                .find(|endpoint| endpoint.id == id && !endpoint.controller_audio)
        })
        .or_else(|| endpoints.iter().find(|endpoint| !endpoint.controller_audio))
        .map(|endpoint| endpoint.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_controller_capture_rejects_ambiguous_or_missing_endpoints() {
        let endpoints = [
            ("system", "MacBook Microphone"),
            ("usb", "Wireless Controller"),
        ];
        assert_eq!(controller_input(endpoints.iter().copied(), 1), Ok("usb"));
        assert_eq!(
            controller_input(endpoints.iter().copied(), 2),
            Err("controller_audio_ambiguous")
        );
        let two = [("one", "DualSense"), ("two", "Wireless Controller")];
        assert_eq!(
            controller_input(two.iter().copied(), 1),
            Err("controller_audio_ambiguous")
        );
        assert_eq!(
            controller_input(endpoints[..1].iter().copied(), 1),
            Err("controller_microphone_unavailable")
        );
    }

    #[test]
    fn controller_selection_and_system_default_keep_primary_audio_on_speakers() {
        let endpoints = [
            OutputEndpoint {
                id: "controller",
                controller_audio: true,
            },
            OutputEndpoint {
                id: "speakers",
                controller_audio: false,
            },
            OutputEndpoint {
                id: "headphones",
                controller_audio: false,
            },
        ];
        assert_eq!(
            primary_output(&endpoints, Some("controller"), Some("speakers")),
            None
        );
        assert_eq!(
            primary_output(&endpoints, None, Some("controller")),
            Some("speakers")
        );
        assert_eq!(
            primary_output(&endpoints, Some("headphones"), Some("controller")),
            Some("headphones")
        );
        assert_eq!(
            primary_output(&endpoints, Some("disconnected"), Some("speakers")),
            None
        );
        assert_eq!(
            primary_output(&endpoints[..1], None, Some("controller")),
            None
        );
        assert!(is_controller_audio_name("Speakers (Wireless Controller)"));
        assert!(is_controller_audio_name(
            "麦克风 (DualSense Wireless Controller)"
        ));
        assert!(!is_controller_audio_name("Speakers (Realtek Audio)"));
    }
}

//! 系统回调只合并端点标记，WASAPI 重建和选择更新归媒体线程。
use crate::recovery::EndpointRoute;
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc, Mutex,
};
use windows::{
    core::{implement, Result, PCWSTR},
    Win32::{Foundation::PROPERTYKEY, Media::Audio::*, System::Com::*},
};

pub(super) const OUTPUT: u32 = 1;
pub(super) const INPUT: u32 = 2;

#[derive(Default)]
struct Changes {
    routes: Mutex<[EndpointRoute; 2]>,
    pending: AtomicU32,
}
impl Changes {
    unsafe fn endpoint(&self, id: &PCWSTR) {
        let Ok(id) = id.to_string() else { return };
        let routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        let mut flags = 0;
        if routes[0].affected(&id) {
            flags |= OUTPUT;
        }
        if routes[1].affected(&id) {
            flags |= INPUT;
        }
        self.pending.fetch_or(flags, Ordering::Release);
    }
    fn default_endpoint(&self, flow: EDataFlow, role: ERole) {
        let routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        let flags = if flow == eRender && role == eConsole && routes[0].follows_default() {
            OUTPUT
        } else if flow == eCapture && role == eCommunications && routes[1].follows_default() {
            INPUT
        } else {
            0
        };
        self.pending.fetch_or(flags, Ordering::Release);
    }
}

#[implement(IMMNotificationClient)]
struct Client(Arc<Changes>);
impl IMMNotificationClient_Impl for Client_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        unsafe {
            self.0.endpoint(id);
        }
        Ok(())
    }
    fn OnDeviceAdded(&self, id: &PCWSTR) -> Result<()> {
        unsafe {
            self.0.endpoint(id);
        }
        Ok(())
    }
    fn OnDeviceRemoved(&self, id: &PCWSTR) -> Result<()> {
        unsafe {
            self.0.endpoint(id);
        }
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        self.0.default_endpoint(flow, role);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, id: &PCWSTR, key: &PROPERTYKEY) -> Result<()> {
        // 设备格式和扬声器布局会使现有流失效；名称等展示属性继续由枚举 RPC 读取。
        if [
            PKEY_AudioEngine_DeviceFormat,
            PKEY_AudioEngine_OEMFormat,
            PKEY_AudioEndpoint_PhysicalSpeakers,
        ]
        .contains(key)
        {
            unsafe {
                self.0.endpoint(id);
            }
        }
        Ok(())
    }
}

pub(super) struct Endpoints {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    changes: Arc<Changes>,
}
impl Endpoints {
    pub unsafe fn new(settings: &super::Settings) -> Result<Self> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let changes = Arc::new(Changes::default());
        {
            let mut routes = changes.routes.lock().unwrap_or_else(|e| e.into_inner());
            routes[0].requested = settings.output_device_id.clone();
            routes[1].requested = settings.input_device_id.clone();
        }
        let client: IMMNotificationClient = Client(changes.clone()).into();
        enumerator.RegisterEndpointNotificationCallback(&client)?;
        Ok(Self {
            enumerator,
            client,
            changes,
        })
    }
    pub fn take(&self) -> u32 {
        self.changes.pending.swap(0, Ordering::AcqRel)
    }
    pub fn selected(&self, lane: u32, requested: Option<String>, active: Option<String>) {
        let mut routes = self
            .changes
            .routes
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        routes[usize::from(lane == INPUT)] = EndpointRoute { requested, active };
    }
    #[cfg(feature = "windows-smoke")]
    pub unsafe fn simulate_default_change(&self, input: bool) -> Result<()> {
        self.client.OnDefaultDeviceChanged(
            if input { eCapture } else { eRender },
            if input { eCommunications } else { eConsole },
            PCWSTR::null(),
        )
    }
    #[cfg(feature = "windows-smoke")]
    pub unsafe fn simulate_output_removal(&self) -> Result<()> {
        let id = self
            .changes
            .routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())[0]
            .active
            .clone();
        if let Some(id) = id {
            let native: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
            self.client.OnDeviceRemoved(PCWSTR(native.as_ptr()))?;
        }
        Ok(())
    }
}
impl Drop for Endpoints {
    fn drop(&mut self) {
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.client);
        }
    }
}

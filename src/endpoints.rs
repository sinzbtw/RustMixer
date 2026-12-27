//! Coalesce Core Audio notifications. Core Audio callbacks must never enumerate,
//! unregister, copy names, block, or hold a reference to an individual stream.
use crate::audio::Apartment;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName, Foundation::PROPERTYKEY,
        Media::Audio::*, System::Com::*,
    },
    core::{PCWSTR, Result, implement},
};

const TOPOLOGY: u32 = 1;
const ROLES: u32 = 2;
const FORMAT: u32 = 4;
const LABEL: u32 = 8;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes(u32);

impl Changes {
    pub fn any(&self) -> bool {
        self.0 != 0
    }
    pub fn refresh_rows(&self) -> bool {
        self.0 & (TOPOLOGY | FORMAT | LABEL) != 0
    }
    pub fn topology(&self) -> bool {
        self.0 & TOPOLOGY != 0
    }
    pub fn roles(&self) -> bool {
        self.0 & ROLES != 0
    }
    pub fn format(&self) -> bool {
        self.0 & FORMAT != 0
    }
    pub fn label(&self) -> bool {
        self.0 & LABEL != 0
    }
}

#[implement(IMMNotificationClient)]
struct Listener(Arc<AtomicU32>);

impl Listener_Impl {
    fn signal(&self, bit: u32) -> Result<()> {
        self.0.fetch_or(bit, Ordering::Release);
        Ok(())
    }
}

impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.signal(TOPOLOGY)
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.signal(TOPOLOGY)
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.signal(TOPOLOGY)
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.signal(ROLES)
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, key: &PROPERTYKEY) -> Result<()> {
        if *key == PKEY_AudioEngine_DeviceFormat {
            self.signal(FORMAT)
        } else if *key == PKEY_Device_FriendlyName {
            self.signal(LABEL)
        } else {
            Ok(())
        }
    }
}

pub struct Watch {
    pending: Arc<AtomicU32>,
    enumerator: IMMDeviceEnumerator,
    listener: IMMNotificationClient,
    _com: Apartment,
}

impl Watch {
    pub fn subscribe() -> Result<Self> {
        let com = Apartment::enter()?;
        let pending = Arc::new(AtomicU32::new(0));
        let listener: IMMNotificationClient = Listener(pending.clone()).into();
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            enumerator.RegisterEndpointNotificationCallback(&listener)?;
            Ok(Self {
                pending,
                listener,
                enumerator,
                _com: com,
            })
        }
    }
    pub fn take(&self) -> Changes {
        Changes(self.pending.swap(0, Ordering::AcqRel))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Executed on the owning thread, never from a notification callback.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.listener);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn storm_is_coalesced_and_defaults_do_not_retarget_existing_routes() {
        let bits = Arc::new(AtomicU32::new(0));
        let sink: IMMNotificationClient = Listener(bits.clone()).into();
        // Exercise the actual COM vtable with no OS registration or device changes.
        unsafe {
            sink.OnDefaultDeviceChanged(eRender, eCommunications, PCWSTR::null())
                .unwrap();
            let defaults = Changes(bits.swap(0, Ordering::AcqRel));
            assert!(defaults.roles());
            assert!(!defaults.refresh_rows());
            for _ in 0..100 {
                sink.OnDeviceStateChanged(
                    windows::core::w!("only in this unit test"),
                    DEVICE_STATE_DISABLED,
                )
                .unwrap();
            }
            sink.OnPropertyValueChanged(
                windows::core::w!("only in this unit test"),
                PKEY_AudioEngine_DeviceFormat,
            )
            .unwrap();
            assert_eq!(bits.swap(0, Ordering::AcqRel), TOPOLOGY | FORMAT);
            assert_eq!(bits.load(Ordering::Acquire), 0);
        }
    }
}

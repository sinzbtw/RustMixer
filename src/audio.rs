//! Snapshot of active MMDevices. COM objects stay on the initializing UI thread.
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{Endpoints::IAudioMeterInformation, *},
        System::Com::{StructuredStorage::*, *},
    },
    core::Result,
};

struct Apartment(std::marker::PhantomData<std::rc::Rc<()>>);
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub struct Endpoint {
    pub(crate) device: IMMDevice,
    pub name: String,
    pub input: bool,
    meter: Option<IAudioMeterInformation>,
    pub db: Option<i32>,
    pub threshold: i32,
}

impl Endpoint {
    /// Opaque MMDevice identifier. Never reconstruct it from the display name.
    pub fn id(&self) -> Result<String> {
        id(&self.device)
    }

    /// Query shared-engine metadata without starting a stream.
    pub fn shared_format(&self) -> Option<(u32, u16, u16, u32)> {
        unsafe {
            let client: IAudioClient3 = self.device.Activate(CLSCTX_ALL, None).ok()?;
            let mut format = std::ptr::null_mut();
            let mut frames = 0;
            client
                .GetCurrentSharedModeEnginePeriod(&mut format, &mut frames)
                .ok()?;
            let wave = format.as_ref()?;
            let result = (
                wave.nSamplesPerSec,
                wave.nChannels,
                wave.wBitsPerSample,
                frames,
            );
            CoTaskMemFree(Some(format.cast()));
            Some(result)
        }
    }

    pub fn exceeds(&self) -> bool {
        self.db.is_some_and(|v| v >= self.threshold)
    }
}

pub struct Monitor {
    pub rows: Vec<Endpoint>,
    _com: Apartment,
}

fn id(device: &IMMDevice) -> Result<String> {
    unsafe {
        let value = device.GetId()?;
        let result = value.to_string();
        CoTaskMemFree(Some(value.as_ptr().cast()));
        Ok(result?)
    }
}

/// Read only. This diagnostic deliberately omits endpoint names.
pub fn inventory() -> Result<Vec<String>> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _com = Apartment(std::marker::PhantomData);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let mut rows = Vec::new();
        for (flow, label) in [(eCapture, "capture"), (eRender, "render")] {
            let roles = [eConsole, eMultimedia, eCommunications].map(|role| {
                devices
                    .GetDefaultAudioEndpoint(flow, role)
                    .and_then(|d| id(&d))
                    .ok()
            });
            let list = devices.EnumAudioEndpoints(flow, DEVICE_STATE(DEVICE_STATEMASK_ALL))?;
            for i in 0..list.GetCount()? {
                let endpoint = list.Item(i)?;
                let key = id(&endpoint)?;
                let state = match endpoint.GetState()? {
                    DEVICE_STATE_ACTIVE => "active",
                    DEVICE_STATE_DISABLED => "disabled",
                    DEVICE_STATE_NOTPRESENT => "absent",
                    DEVICE_STATE_UNPLUGGED => "unplugged",
                    _ => "unknown",
                };
                let defaults = roles.each_ref().map(|v| v.as_deref() == Some(&key));
                rows.push(format!(
                    "{label}\t{key}\t{state}\t{}\t{}\t{}",
                    defaults[0], defaults[1], defaults[2]
                ));
            }
        }
        rows.sort_unstable();
        Ok(rows)
    }
}

fn name(device: &IMMDevice) -> Result<String> {
    unsafe {
        let properties = device.OpenPropertyStore(STGM_READ)?;
        let mut value = properties.GetValue(&PKEY_Device_FriendlyName)?;
        let string = PropVariantToStringAlloc(&value);
        PropVariantClear(&mut value)?;
        let string = string?;
        let result = string.to_string();
        CoTaskMemFree(Some(string.as_ptr().cast()));
        Ok(result?)
    }
}

pub fn level(peak: f32) -> Option<i32> {
    peak.is_finite()
        .then(|| (20.0 * peak.clamp(0.001, 1.0).log10()).round() as i32)
}

impl Monitor {
    pub fn select(&self, input: bool, selector: &str) -> Result<&Endpoint> {
        let mut matches = self.rows.iter().filter(|r| {
            r.input == input && (r.name == selector || r.id().is_ok_and(|id| id == selector))
        });
        let first = matches.next().ok_or_else(|| {
            windows::core::Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                "No active endpoint with this direction and ID or exact name",
            )
        })?;
        if matches.next().is_some() {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                "Ambiguous device name. Use an ID.",
            ));
        }
        Ok(first)
    }

    pub fn open() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let com = Apartment(std::marker::PhantomData);
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let mut rows = Vec::new();
            for flow in [eCapture, eRender] {
                let list = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
                for i in 0..list.GetCount()? {
                    let device = list.Item(i)?;
                    rows.push(Endpoint {
                        input: flow == eCapture,
                        name: name(&device).unwrap_or_else(|_| format!("Endpoint {}", i + 1)),
                        meter: device.Activate(CLSCTX_ALL, None).ok(),
                        device,
                        db: None,
                        threshold: -12,
                    });
                }
            }
            Ok(Self { rows, _com: com })
        }
    }

    pub fn sample(&mut self) -> bool {
        let mut changed = false;
        for row in &mut self.rows {
            let previous = row.db;
            row.db = row
                .meter
                .as_ref()
                .and_then(|m| unsafe { m.GetPeakValue().ok() })
                .and_then(level);
            changed |= previous != row.db;
        }
        changed
    }

    pub fn summary(&self) -> String {
        let inputs = self.rows.iter().filter(|r| r.input).count();
        let ready = self.rows.iter().filter(|r| r.db.is_some()).count();
        let alerts = self.rows.iter().filter(|r| r.exceeds()).count();
        format!(
            "IN {inputs}    OUT {}    •    Online {ready}    •    Above threshold {alerts}",
            self.rows.len() - inputs
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn meter_scale() {
        assert_eq!(level(0.), Some(-60));
        assert_eq!(level(0.5), Some(-6));
        assert_eq!(level(1.), Some(0));
        assert_eq!(level(f32::NAN), None);
    }
}

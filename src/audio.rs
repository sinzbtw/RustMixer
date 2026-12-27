//! Snapshot of active MMDevices. COM objects stay on the initializing UI thread.
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{Endpoints::IAudioMeterInformation, *},
        System::Com::{StructuredStorage::*, *},
    },
    core::Result,
};

pub(crate) struct Apartment(std::marker::PhantomData<std::rc::Rc<()>>);
impl Apartment {
    pub(crate) fn enter() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self(std::marker::PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub struct Endpoint {
    pub(crate) device: IMMDevice,
    key: String,
    pub name: String,
    named: bool,
    pub input: bool,
    meter: Option<IAudioMeterInformation>,
    pub db: Option<i32>,
    pub threshold: i32,
}

impl Endpoint {
    /// Opaque MMDevice identifier. Never reconstruct it from the display name.
    pub fn id(&self) -> &str {
        &self.key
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
    thresholds: std::collections::HashMap<String, i32>,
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
    /// Carry local display state across PnP only through the opaque device ID.
    /// A failed enumeration leaves both old COM handles and thresholds intact.
    pub fn refresh(&mut self) -> Result<()> {
        let mut next = Self::open()?;
        next.thresholds = std::mem::take(&mut self.thresholds);
        for old in &self.rows {
            if old.threshold != -12 {
                next.thresholds.insert(old.key.clone(), old.threshold);
            } else {
                next.thresholds.remove(&old.key);
            }
        }
        for row in &mut next.rows {
            if let Some(value) = next.thresholds.get(&row.key) {
                row.threshold = *value;
            }
        }
        *self = next;
        Ok(())
    }

    pub fn select(&self, input: bool, selector: &str) -> Result<&Endpoint> {
        let mut matches = self
            .rows
            .iter()
            .filter(|r| r.input == input && ((r.named && r.name == selector) || r.key == selector));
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
        Self::enumerate(true)
    }

    /// Resolve routes without opening a meter service on every unrelated port.
    pub fn routes() -> Result<Self> {
        Self::enumerate(false)
    }

    fn enumerate(with_meters: bool) -> Result<Self> {
        unsafe {
            let com = Apartment::enter()?;
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let mut rows = Vec::new();
            for flow in [eCapture, eRender] {
                let list = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
                for i in 0..list.GetCount()? {
                    let device = list.Item(i)?;
                    let label = name(&device).ok();
                    rows.push(Endpoint {
                        key: id(&device)?,
                        named: label.is_some(),
                        input: flow == eCapture,
                        name: label.unwrap_or_else(|| format!("Endpoint {}", i + 1)),
                        meter: if with_meters {
                            device.Activate(CLSCTX_ALL, None).ok()
                        } else {
                            None
                        },
                        device,
                        db: None,
                        threshold: -12,
                    });
                }
            }
            Ok(Self {
                rows,
                thresholds: Default::default(),
                _com: com,
            })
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

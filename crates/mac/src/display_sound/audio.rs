use std::{
    ffi::c_void,
    mem::size_of,
    ptr::{self, NonNull},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use islandcast_core::display_sound::{AudioOutput, Fraction, OutputId, Switch, VolumeControl};
use objc2_core_audio::{
    AudioObjectAddPropertyListenerBlock, AudioObjectGetPropertyData,
    AudioObjectGetPropertyDataSize, AudioObjectHasProperty, AudioObjectIsPropertySettable,
    AudioObjectPropertyAddress, AudioObjectRemovePropertyListenerBlock, AudioObjectSetPropertyData,
    kAudioDevicePropertyDeviceUID, kAudioDevicePropertyMute,
    kAudioDevicePropertyPreferredChannelsForStereo, kAudioDevicePropertyTransportType,
    kAudioDevicePropertyVolumeScalar, kAudioDeviceTransportTypeDisplayPort,
    kAudioDeviceTransportTypeHDMI, kAudioHardwarePropertyDefaultOutputDevice,
    kAudioHardwarePropertyDevices, kAudioObjectPropertyElementWildcard, kAudioObjectPropertyName,
    kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
};
use objc2_core_foundation::{CFRetained, CFString};

// kAudioHardwareServiceDeviceProperty_VirtualMainVolume in AudioToolbox.
const VIRTUAL_MAIN: u32 = u32::from_be_bytes(*b"vmvc");
const SYSTEM: u32 = kAudioObjectSystemObject as u32;
const DEFAULT_OUTPUT: AudioObjectPropertyAddress = AudioObjectPropertyAddress {
    mSelector: kAudioHardwarePropertyDefaultOutputDevice,
    mScope: kAudioObjectPropertyScopeGlobal,
    mElement: 0,
};

const DEVICE_UID: AudioObjectPropertyAddress = AudioObjectPropertyAddress {
    mSelector: kAudioDevicePropertyDeviceUID,
    mScope: kAudioObjectPropertyScopeGlobal,
    mElement: 0,
};

fn address(selector: u32, element: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeOutput,
        mElement: element,
    }
}

fn volume_address(control: VolumeControl) -> AudioObjectPropertyAddress {
    match control {
        VolumeControl::VirtualMain => address(VIRTUAL_MAIN, 0),
        VolumeControl::Main => address(kAudioDevicePropertyVolumeScalar, 0),
        VolumeControl::Channel(channel) => address(kAudioDevicePropertyVolumeScalar, channel),
    }
}

// Callers select a property whose SDK value is exactly T; T is initialized even on failure.
fn read<T: Copy + Default>(device: u32, mut property: AudioObjectPropertyAddress) -> Option<T> {
    let mut value = T::default();
    let mut size = u32::try_from(size_of::<T>()).ok()?;
    // SAFETY: Every call uses an SDK integer, float, fixed-size integer array, or nullable CF reference for the
    // selected address. CoreAudio may write up to size bytes into this initialized value.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&mut property),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    (status == 0 && size as usize == size_of::<T>()).then_some(value)
}

fn is_settable(device: u32, mut property: AudioObjectPropertyAddress) -> bool {
    let mut settable = 0;
    // SAFETY: Both pointers are valid for the duration of the call and settable is an SDK Boolean.
    let result = unsafe {
        AudioObjectIsPropertySettable(
            device,
            NonNull::from(&mut property),
            NonNull::from(&mut settable),
        )
    };
    result == 0 && settable != 0
}

fn write<T>(device: u32, mut property: AudioObjectPropertyAddress, value: T) -> bool {
    let address = NonNull::from(&mut property);
    let Ok(size) = u32::try_from(size_of::<T>()) else {
        return false;
    };
    // SAFETY: The selected property expects the type of value, whose storage contains size bytes.
    unsafe {
        AudioObjectSetPropertyData(
            device,
            address,
            0,
            ptr::null(),
            size,
            NonNull::from(&value).cast::<c_void>(),
        ) == 0
    }
}

/// CoreAudio access for the current default output. Run level writes on a worker.
#[derive(Clone, Copy, Debug, Default)]
pub struct CoreAudio;

#[cfg(test)]
type UidReader = fn(OutputId) -> Option<String>;

#[cfg(test)]
thread_local! {
    static TEST_UID_READER: std::cell::Cell<Option<UidReader>> =
        const { std::cell::Cell::new(None) };
}

impl CoreAudio {
    pub(crate) fn output_uid(output: OutputId) -> Option<String> {
        #[cfg(test)]
        if let Some(reader) = TEST_UID_READER.get() {
            return reader(output);
        }
        let uid = read::<Option<NonNull<CFString>>>(output.0, DEVICE_UID)??;
        // SAFETY: CoreAudio transfers ownership of the returned device UID string.
        Some(unsafe { CFRetained::from_raw(uid) }.to_string())
    }

    pub(crate) fn output_for_uid(uid: &str) -> Option<OutputId> {
        let mut property = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: 0,
        };
        let mut bytes = 0;
        // SAFETY: The system object's devices property returns the byte count of AudioObjectIDs.
        if unsafe {
            AudioObjectGetPropertyDataSize(
                SYSTEM,
                NonNull::from(&mut property),
                0,
                ptr::null(),
                NonNull::from(&mut bytes),
            )
        } != 0
            || bytes == 0
        {
            return None;
        }
        let mut devices = vec![0u32; bytes as usize / size_of::<u32>()];
        if devices.len() * size_of::<u32>() != bytes as usize {
            return None;
        }
        // SAFETY: The vector holds the full byte count supplied to CoreAudio.
        let buffer = NonNull::new(devices.as_mut_ptr().cast())?;
        if unsafe {
            AudioObjectGetPropertyData(
                SYSTEM,
                NonNull::from(&mut property),
                0,
                ptr::null(),
                NonNull::from(&mut bytes),
                buffer,
            )
        } != 0
        {
            return None;
        }
        devices.truncate(bytes as usize / size_of::<u32>());
        devices
            .into_iter()
            .map(OutputId)
            .find(|&output| Self::output_uid(output).is_some_and(|candidate| candidate == uid))
    }
}

impl AudioOutput for CoreAudio {
    fn display_audio_name(&self) -> Option<String> {
        let device = self.default_output()?;
        let property = |m_selector| AudioObjectPropertyAddress {
            mSelector: m_selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: 0,
        };
        let transport = read::<u32>(device.0, property(kAudioDevicePropertyTransportType))?;
        if transport != kAudioDeviceTransportTypeHDMI
            && transport != kAudioDeviceTransportTypeDisplayPort
        {
            return None;
        }
        let name = read::<Option<NonNull<CFString>>>(device.0, property(kAudioObjectPropertyName))
            .flatten()
            .map(|name| {
                // SAFETY: CoreAudio returns an owned CFString for kAudioObjectPropertyName.
                unsafe { CFRetained::from_raw(name) }.to_string()
            })
            .unwrap_or_default();
        (self.default_output() == Some(device)).then_some(name)
    }

    fn default_output(&self) -> Option<OutputId> {
        read::<u32>(SYSTEM, DEFAULT_OUTPUT)
            .filter(|&id| id != 0)
            .map(OutputId)
    }

    fn output_uid(&self, output: OutputId) -> Option<String> {
        Self::output_uid(output)
    }

    fn stereo_channels(&self, output: OutputId) -> Vec<u32> {
        read::<[u32; 2]>(
            output.0,
            address(kAudioDevicePropertyPreferredChannelsForStereo, 0),
        )
        .map_or_else(Vec::new, Vec::from)
    }

    fn has_volume(&self, output: OutputId, control: VolumeControl) -> bool {
        let mut property = volume_address(control);
        // SAFETY: CoreAudio reads a valid address during the call.
        unsafe { AudioObjectHasProperty(output.0, NonNull::from(&mut property)) }
    }

    fn can_set_volume(&self, output: OutputId, control: VolumeControl) -> bool {
        is_settable(output.0, volume_address(control))
    }

    fn volume(&self, output: OutputId, control: VolumeControl) -> Option<Fraction> {
        let volume = read::<f32>(output.0, volume_address(control))?;
        (0.0..=1.0)
            .contains(&volume)
            .then(|| Fraction::new(volume))
            .flatten()
    }

    fn set_volume(&mut self, output: OutputId, control: VolumeControl, volume: Fraction) -> bool {
        write(output.0, volume_address(control), volume.get())
    }

    fn muted(&self, output: OutputId) -> Option<bool> {
        read::<u32>(output.0, address(kAudioDevicePropertyMute, 0)).map(|value| value != 0)
    }

    fn set_muted(&mut self, output: OutputId, muted: Switch) -> bool {
        let property = address(kAudioDevicePropertyMute, 0);
        is_settable(output.0, property) && write(output.0, property, u32::from(muted.enabled()))
    }

    fn wait_for_readback(&self, interval: Duration) {
        std::thread::sleep(interval);
    }
}

type Listener = RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>;

/// Event-driven CoreAudio observations, delivered on the main queue.
pub struct AudioChanges {
    block: Listener,
    active: Arc<AtomicBool>,
    registrations: Vec<(u32, AudioObjectPropertyAddress)>,
    output: Option<OutputIdentity>,
}

impl std::fmt::Debug for AudioChanges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioChanges")
            .field("output", &self.output)
            .finish_non_exhaustive()
    }
}

type OutputIdentity = (OutputId, Option<String>);

fn output_identity(
    output: Option<OutputId>,
    read_uid: impl FnOnce(OutputId) -> Option<String>,
) -> Option<OutputIdentity> {
    output.map(|id| (id, read_uid(id)))
}

fn needs_rebind(old: Option<&OutputIdentity>, new: Option<&OutputIdentity>) -> bool {
    old != new
}

impl AudioChanges {
    /// Watches the default device and its volume and mute controls while this guard is alive.
    pub fn watch(callback: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let active = Arc::new(AtomicBool::new(true));
        let block_active = active.clone();
        let block = RcBlock::new(move |_: u32, _: NonNull<AudioObjectPropertyAddress>| {
            if block_active.load(Ordering::Acquire) {
                callback();
            }
        });
        let mut watch = Self {
            block,
            active,
            registrations: Vec::new(),
            output: None,
        };
        if !watch.add(SYSTEM, DEFAULT_OUTPUT) {
            return None;
        }
        watch.refresh();
        Some(watch)
    }

    /// Rebinds the device listeners after a default-output notification.
    pub fn refresh(&mut self) {
        let output = output_identity(CoreAudio.default_output(), CoreAudio::output_uid);
        if !needs_rebind(self.output.as_ref(), output.as_ref()) {
            return;
        }
        for (device, property) in self.registrations.drain(1..) {
            remove(&self.block, device, property);
        }
        self.output = output;
        if let Some((output, _)) = self.output {
            for property in [
                DEVICE_UID,
                address(VIRTUAL_MAIN, 0),
                address(
                    kAudioDevicePropertyVolumeScalar,
                    kAudioObjectPropertyElementWildcard,
                ),
                address(kAudioDevicePropertyMute, 0),
                address(kAudioDevicePropertyPreferredChannelsForStereo, 0),
            ] {
                self.add(output.0, property);
            }
        }
    }

    fn add(&mut self, device: u32, mut property: AudioObjectPropertyAddress) -> bool {
        let address = NonNull::from(&mut property);
        // SAFETY: core audio takes a copy of the block and the callback is thread-safe.
        // The property address stays valid for both synchronous registration calls.
        let added = unsafe {
            (property.mElement == kAudioObjectPropertyElementWildcard
                || AudioObjectHasProperty(device, address))
                && AudioObjectAddPropertyListenerBlock(
                    device,
                    address,
                    Some(DispatchQueue::main()),
                    RcBlock::as_ptr(&self.block),
                ) == 0
        };
        if added {
            self.registrations.push((device, property));
        }
        added
    }
}

fn remove(block: &Listener, device: u32, mut property: AudioObjectPropertyAddress) {
    // SAFETY: The address is live and the queue and block are the ones used for registration.
    unsafe {
        AudioObjectRemovePropertyListenerBlock(
            device,
            NonNull::from(&mut property),
            Some(DispatchQueue::main()),
            RcBlock::as_ptr(block),
        );
    }
}

impl Drop for AudioChanges {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        for (device, property) in self.registrations.drain(..) {
            remove(&self.block, device, property);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_audio_exposes_device_uid_through_audio_output() {
        TEST_UID_READER.set(Some(|output| {
            assert_eq!(output, OutputId(12));
            Some("fixture".into())
        }));
        let observed = AudioOutput::output_uid(&CoreAudio, OutputId(12));
        TEST_UID_READER.set(None);
        assert_eq!(observed.as_deref(), Some("fixture"));
    }

    #[test]
    fn reused_output_id_rebinds_when_uid_changes() {
        let id = OutputId(12);
        let old = output_identity(Some(id), |_| Some("old".into()));
        let new = output_identity(Some(id), |output| {
            assert_eq!(output, id);
            Some("new".into())
        });
        assert!(needs_rebind(old.as_ref(), new.as_ref()));
        assert!(!needs_rebind(old.as_ref(), old.as_ref()));
        assert!(needs_rebind(old.as_ref(), None));
        assert!(needs_rebind(None, new.as_ref()));
        assert_eq!(output_identity(None, |_| panic!("no default device")), None);
        assert!(!needs_rebind(None, None));
    }
}

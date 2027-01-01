//! The volume of the default sound output, through Core Audio.
use std::ffi::c_void;
use std::ptr::NonNull;

use hamnava_platform::PlatformError;
use objc2_core_audio::{
    kAudioDevicePropertyMute, kAudioHardwarePropertyDefaultOutputDevice,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, AudioObjectGetPropertyData,
    AudioObjectHasProperty, AudioObjectID, AudioObjectIsPropertySettable,
    AudioObjectPropertyAddress, AudioObjectSetPropertyData,
};

use crate::system::is_level;

/// `kAudioHardwareServiceDeviceProperty_VirtualMainVolume` ("vmvc"), the volume
/// that the volume keys change. Copied, to save a dependency for one number.
const MAIN_VOLUME: u32 = 0x766d_7663;

fn unavailable(reason: &str) -> PlatformError {
    PlatformError::Unavailable(reason.into())
}

/// A property value with the layout Core Audio uses, where any bits are valid.
trait Plain: Copy + Default {}
impl Plain for u32 {}
impl Plain for f32 {}

fn size_of_value<T: Plain>() -> u32 {
    // Four bytes for both types.
    u32::try_from(size_of::<T>()).unwrap_or_default()
}

const fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn read<T: Plain>(object: AudioObjectID, mut address: AudioObjectPropertyAddress) -> Option<T> {
    let mut value = T::default();
    let mut size = size_of_value::<T>();
    // SAFETY: the address, the size and the value live for the whole call, and
    // Core Audio writes at most `size` bytes, which is the value's own size.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut address),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast::<c_void>(),
        )
    };
    (status == 0 && size == size_of_value::<T>()).then_some(value)
}

/// A property of the default output that can be changed, or why there is none.
fn output(selector: u32, missing: &str) -> Result<Output, PlatformError> {
    let system = AudioObjectID::try_from(kAudioObjectSystemObject).unwrap_or_default();
    let default = address(
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
    );
    let device = read::<u32>(system, default)
        .filter(|device| *device != 0)
        .ok_or_else(|| unavailable("this Mac has no sound output"))?;
    let mut address = address(selector, kAudioObjectPropertyScopeOutput);
    // SAFETY: the address lives for the whole call.
    let has = unsafe { AudioObjectHasProperty(device, NonNull::from(&mut address)) };
    let mut settable = 0;
    // SAFETY: as above, and the result has the type that is written.
    let asked = unsafe {
        AudioObjectIsPropertySettable(
            device,
            NonNull::from(&mut address),
            NonNull::from(&mut settable),
        )
    };
    if !has || asked != 0 || settable == 0 {
        return Err(unavailable(missing));
    }
    Ok(Output { device, address })
}

struct Output {
    device: AudioObjectID,
    address: AudioObjectPropertyAddress,
}

impl Output {
    fn get<T: Plain>(&self) -> Option<T> {
        read(self.device, self.address)
    }

    fn set<T: Plain>(&mut self, mut value: T) -> Result<(), PlatformError> {
        // SAFETY: the address and the value live for the whole call, and the size
        // is the value's own.
        let status = unsafe {
            AudioObjectSetPropertyData(
                self.device,
                NonNull::from(&mut self.address),
                0,
                std::ptr::null(),
                size_of_value::<T>(),
                NonNull::from(&mut value).cast::<c_void>(),
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(PlatformError::Unavailable(format!(
                "macOS could not change the sound (error {status})"
            )))
        }
    }
}

const NO_VOLUME: &str = "this sound output has no volume control";
const NO_MUTE: &str = "this sound output cannot be muted";

fn allowed(begin: impl FnOnce() -> bool) -> Result<(), PlatformError> {
    if begin() {
        Ok(())
    } else {
        Err(unavailable("nobody waits any more; nothing was done"))
    }
}

/// Sets the volume, 0 to 1. True when it reads back the same, within 1 of 100.
/// `begin` is asked right before the change, and can still prevent it.
pub fn set(level: f32, begin: impl FnOnce() -> bool) -> Result<bool, PlatformError> {
    if !is_level(level) {
        return Err(unavailable("that is not a volume"));
    }
    let mut output = output(MAIN_VOLUME, NO_VOLUME)?;
    allowed(begin)?;
    output.set(level)?;
    Ok(soon(|| {
        output
            .get::<f32>()
            .is_some_and(|now| (now - level).abs() <= 0.0101)
    }))
}

/// Mutes or unmutes. True when it reads back so. `begin` as for [`set`].
pub fn mute(on: bool, begin: impl FnOnce() -> bool) -> Result<bool, PlatformError> {
    let mut output = output(kAudioDevicePropertyMute, NO_MUTE)?;
    allowed(begin)?;
    output.set(u32::from(on))?;
    Ok(soon(|| {
        output.get::<u32>().is_some_and(|now| (now != 0) == on)
    }))
}

/// Core Audio changes some devices a moment later.
fn soon(check: impl Fn() -> bool) -> bool {
    (0..20).any(|_| {
        check() || {
            std::thread::sleep(std::time::Duration::from_millis(10));
            false
        }
    })
}

/// The volume now, for the live test that puts it back.
#[cfg(test)]
pub fn now() -> Option<f32> {
    output(MAIN_VOLUME, NO_VOLUME).ok()?.get()
}

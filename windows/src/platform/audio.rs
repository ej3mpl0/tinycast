//! Microphone mute through Core Audio's endpoint volume on the default capture device.

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eCommunications};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

/// Returns the new state (`true` = muted).
pub fn toggle_microphone_mute() -> Result<bool, String> {
    super::shell::ensure_com();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eCapture, eCommunications)
            .map_err(|_| "No microphone found".to_string())?;
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
        let muted = volume.GetMute().map_err(|e| e.to_string())?.as_bool();
        volume.SetMute(!muted, std::ptr::null()).map_err(|e| e.to_string())?;
        let now = volume.GetMute().map_err(|e| e.to_string())?.as_bool();
        if now == muted {
            return Err("The microphone did not change state".into());
        }
        Ok(now)
    }
}

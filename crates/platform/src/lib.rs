#[cfg(windows)]
mod win;

pub mod playback;
pub mod recorder;
pub mod screen;
pub mod ocr;
pub mod hotkeys;
pub mod global_hotkeys;

#[cfg(windows)]
pub use win::system;

pub fn audio_summary() -> String {
    #[cfg(windows)]
    {
        system::default_audio_summary()
    }
    #[cfg(not(windows))]
    {
        "unsupported platform".to_string()
    }
}

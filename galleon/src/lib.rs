//! The Corsair Galleon 100 SD for StarScreen: its deck and its lights.
pub mod device;
#[cfg(test)]
pub mod fake;
pub mod icons;
pub mod look;
pub mod proto;
pub mod trial;
#[cfg(any(windows, target_os = "linux"))]
pub mod usb;

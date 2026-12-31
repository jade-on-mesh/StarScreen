//! The real keyboard, over HID. Only two of its channels are ever opened: the deck's own (interface 0
//! of 1b1c:2b18) and the lights (interface 1 of 1b1c:2b0c, usage page 0xFF42, usage 1). The ones that
//! carry typing are never opened, so nothing here can see a key press on the keyboard itself.

use hidapi::{HidApi, HidDevice};

use crate::device::{Deck, Error, Lights, Pipe, Result};
use crate::proto;

pub struct Usb(HidDevice);

fn e(x: hidapi::HidError) -> Error {
    Error::Usb(x.to_string())
}

impl Pipe for Usb {
    fn write(&mut self, r: &[u8]) -> Result<()> {
        let n = self.0.write(r).map_err(e)?;
        if n < r.len() { Err(Error::Usb(format!("only {n} of {} bytes went out", r.len()))) } else { Ok(()) }
    }
    fn feature(&mut self, r: &[u8]) -> Result<()> {
        self.0.send_feature_report(r).map_err(e)
    }
    fn get_feature(&mut self, r: &mut [u8]) -> Result<usize> {
        self.0.get_feature_report(r).map_err(e)
    }
    fn read(&mut self, r: &mut [u8], ms: i32) -> Result<usize> {
        self.0.read_timeout(r, ms).map_err(e)
    }
}

/// What of the keyboard is plugged in: (channel, usage page, usage) of each part.
pub fn parts() -> Result<Vec<(u16, i32, u16, u16)>> {
    let api = HidApi::new().map_err(e)?;
    Ok(api
        .device_list()
        .filter(|d| d.vendor_id() == proto::VENDOR && matches!(d.product_id(), proto::DECK | proto::KEYBOARD))
        .map(|d| (d.product_id(), d.interface_number(), d.usage_page(), d.usage()))
        .collect())
}

pub fn deck() -> Result<Deck<Usb>> {
    let api = HidApi::new().map_err(e)?;
    let d = api
        .device_list()
        .find(|d| d.vendor_id() == proto::VENDOR && d.product_id() == proto::DECK && d.interface_number() == 0)
        .ok_or_else(|| Error::NotFound("the Galleon's deck isn't plugged in".into()))?;
    let d = d.open_device(&api).map_err(|x| Error::NotFound(format!("the deck is there but can't be opened ({x}); is the Stream Deck app running?")))?;
    Deck::new(Usb(d))
}

pub fn lights() -> Result<Lights<Usb>> {
    let (d, r) = channel()?;
    Lights::new(d, r)
}

/// Gives the lights back for a program that died with them.
pub fn give_back() -> Result<()> {
    let (d, r) = channel()?;
    Lights::give_back(d, r)
}

fn channel() -> Result<(Usb, [u8; 4])> {
    let api = HidApi::new().map_err(e)?;
    let d = api
        .device_list()
        .find(|d| d.vendor_id() == proto::VENDOR && d.product_id() == proto::KEYBOARD && d.interface_number() == 1 && d.usage_page() == proto::LIGHTS_USAGE_PAGE && d.usage() == 1)
        .ok_or_else(|| Error::NotFound("the keyboard's lighting channel isn't there".into()))?;
    let d = d.open_device(&api).map_err(|x| Error::NotFound(format!("the keyboard's lights can't be opened ({x})")))?;
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |t| t.subsec_nanos());
    Ok((Usb(d), t.to_le_bytes()))
}

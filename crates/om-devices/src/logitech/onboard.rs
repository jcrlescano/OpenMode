//! Reading a mouse's onboard profile memory (0x8100), **read-only**
//! (docs/protocols/logitech-hidpp.md). Nothing here writes: memory writes wait for a
//! verified capture from a real mouse (ARCHITECTURE §7).

use om_core::{Error, Result};
use om_protocols::hidpp::feature;
use om_protocols::hidpp::onboard::{self as ob, Description, DirEntry, Profile};

use super::HidppDevice;

/// Everything read from onboard memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardDump {
    pub description: Description,
    /// The profile the mouse uses in onboard mode (its sector).
    pub current: Option<u16>,
    pub directory: Vec<DirEntry>,
    /// Every sector read, raw (directory first): for fixtures.
    pub sectors: Vec<(u16, Vec<u8>)>,
    /// Each directory entry's profile, or why it couldn't be read.
    pub profiles: Vec<(DirEntry, std::result::Result<Profile, String>)>,
    pub directory_crc_ok: bool,
}

impl HidppDevice {
    /// Reads one sector of `size` bytes.
    pub fn read_sector(&mut self, sector: u16, size: u16) -> Result<Vec<u8>> {
        let index = self
            .lookup(feature::ONBOARD_PROFILES)?
            .ok_or(Error::Unsupported)?;
        let mut replies = Vec::new();
        for (offset, _) in ob::read_plan(size) {
            replies.push(self.client.request(
                self.index,
                index,
                ob::FN_READ,
                &ob::read_params(sector, offset),
            )?);
        }
        ob::assemble(size, &replies)
    }

    /// Reads the description, the directory and every profile it lists.
    pub fn read_onboard(&mut self) -> Result<OnboardDump> {
        let index = self
            .lookup(feature::ONBOARD_PROFILES)?
            .ok_or(Error::Unsupported)?;
        let description = ob::parse_description(&self.client.request(
            self.index,
            index,
            ob::FN_DESCRIPTION,
            &[],
        )?)?;
        if !description.supported() {
            return Err(Error::Protocol(format!(
                "0x8100: memory model {} / profile format {} isn't one we can read",
                description.memory_model, description.profile_format
            )));
        }
        let current = self
            .client
            .request(self.index, index, ob::FN_GET_CURRENT, &[])
            .ok()
            .and_then(|p| ob::parse_current(&p).ok());
        let size = description.sector_size;
        let dir = self.read_sector(ob::DIRECTORY, size)?;
        let directory = ob::parse_directory(&dir);
        let directory_crc_ok = ob::crc_ok(&dir);
        let mut sectors = vec![(ob::DIRECTORY, dir)];
        let mut profiles = Vec::new();
        for e in directory
            .iter()
            .take(usize::from(description.profile_count))
        {
            match self.read_sector(e.sector, size) {
                Ok(bytes) => {
                    let p = ob::parse_profile(&bytes, usize::from(description.button_count))
                        .map_err(|err| err.to_string());
                    sectors.push((e.sector, bytes));
                    profiles.push((*e, p));
                }
                Err(err @ (Error::Asleep | Error::Disconnected | Error::Timeout)) => {
                    return Err(err);
                }
                Err(err) => profiles.push((*e, Err(err.to_string()))),
            }
        }
        Ok(OnboardDump {
            description,
            current,
            directory,
            sectors,
            profiles,
            directory_crc_ok,
        })
    }
}

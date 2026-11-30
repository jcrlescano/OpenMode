//! Lighting on HID++ 2.0 devices: 0x8070 ColorLedEffects or 0x8071
//! RgbEffects (docs/protocols/logitech-hidpp.md). Looked up on first use. Not checked on
//! hardware: the PRO X SUPERLIGHT 2 has neither.

use om_core::{Error, LightEffect, LightZone, Lighting, Result};
use om_protocols::hidpp::feature;
use om_protocols::hidpp::lighting::{self as l, EffectInfo, Kind};

use super::HidppDevice;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Zone {
    index: u8,
    location: u16,
    effects: Vec<EffectInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Feature {
    Found {
        kind: Kind,
        index: u8,
        zones: Vec<Zone>,
    },
    None,
}

impl HidppDevice {
    fn lighting_feature(&mut self) -> Result<Feature> {
        if let Some(f) = &self.lighting {
            return Ok(f.clone());
        }
        let found = match self.lookup(feature::COLOR_LED_EFFECTS)? {
            Some(i) => Some((Kind::Color8070, i)),
            None => self
                .lookup(feature::RGB_EFFECTS)?
                .map(|i| (Kind::Rgb8071, i)),
        };
        let f = match found {
            None => Feature::None,
            Some((kind, index)) => {
                let dev = self.index;
                let ask = |f: u8, p: &[u8]| self.client.request(dev, index, f, p);
                let count = kind.parse_zone_count(&ask(kind.fn_info(), kind.info_params())?)?;
                let mut zones = Vec::new();
                for z in 0..count {
                    let (location, n) =
                        kind.parse_zone(&ask(kind.fn_zone(), &l::zone_params(z))?)?;
                    let mut effects = Vec::new();
                    for e in 0..n {
                        effects.push(l::parse_effect_info(&ask(
                            kind.fn_effect(),
                            &l::effect_params(z, e),
                        )?)?);
                    }
                    zones.push(Zone {
                        index: z,
                        location,
                        effects,
                    });
                }
                Feature::Found { kind, index, zones }
            }
        };
        self.lighting = Some(f.clone());
        Ok(f)
    }

    pub(super) fn has_lighting(&self) -> bool {
        !matches!(self.lighting, Some(Feature::None))
    }
}

impl Lighting for HidppDevice {
    fn zones(&mut self) -> Result<Vec<LightZone>> {
        let Feature::Found { kind, zones, .. } = self.lighting_feature()? else {
            return Err(Error::Unsupported);
        };
        Ok(zones
            .iter()
            .map(|z| LightZone {
                index: z.index,
                location: l::location_name(z.location),
                effects: z.effects.iter().map(|e| l::effect_name(e.id)).collect(),
                readable: kind.readable(),
            })
            .collect())
    }

    fn get(&mut self, zone: u8) -> Result<Option<LightEffect>> {
        let Feature::Found { kind, index, zones } = self.lighting_feature()? else {
            return Err(Error::Unsupported);
        };
        if !kind.readable() {
            return Ok(None);
        }
        let z = zones
            .iter()
            .find(|z| z.index == zone)
            .ok_or_else(|| Error::InvalidValue(format!("no lighting zone {zone}")))?;
        let p = self
            .client
            .request(self.index, index, l::FN_GET_EFFECT, &[zone])?;
        let (i, params) = l::parse_current(&p, zone)?;
        let id = z
            .effects
            .iter()
            .find(|e| e.index == i)
            .map(|e| e.id)
            .ok_or_else(|| Error::Protocol(format!("lighting: unknown effect index {i}")))?;
        l::decode_effect(id, &params).map(Some)
    }

    fn set(&mut self, zone: u8, effect: &LightEffect) -> Result<()> {
        let Feature::Found { kind, index, zones } = self.lighting_feature()? else {
            return Err(Error::Unsupported);
        };
        let z = zones
            .iter()
            .find(|z| z.index == zone)
            .ok_or_else(|| Error::InvalidValue(format!("no lighting zone {zone}")))?;
        let id = l::effect_id(effect);
        let e = z.effects.iter().find(|e| e.id == id).ok_or_else(|| {
            Error::InvalidValue(format!("zone {zone} has no {} effect", effect.name()))
        })?;
        let params = kind.set_params(zone, e.index, &l::encode_effect(effect));
        self.client
            .request(self.index, index, kind.fn_set(), &params)?;
        match Lighting::get(self, zone)? {
            None => Ok(()),
            Some(back) if &back == effect => Ok(()),
            Some(back) => Err(Error::Protocol(format!(
                "lighting: wrote {effect:?}, the device reports {back:?}"
            ))),
        }
    }
}

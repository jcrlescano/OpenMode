use crate::{Error, Result};

/// What the sensor supports. Read from the device at runtime, never hard-coded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiCaps {
    pub min: u32,
    pub max: u32,
    pub step: u32,
    /// Maximum number of DPI stages the device can hold.
    pub max_stages: u8,
    /// Separate X and Y values are supported.
    pub separate_xy: bool,
}

impl DpiCaps {
    /// Checks a single DPI value against the range and step.
    pub fn validate(&self, dpi: u32) -> Result<()> {
        if dpi < self.min || dpi > self.max {
            return Err(Error::InvalidValue(format!(
                "{dpi} DPI is outside {}..={}",
                self.min, self.max
            )));
        }
        if self.step > 1 && (dpi - self.min) % self.step != 0 {
            return Err(Error::InvalidValue(format!(
                "{dpi} DPI is not on a step of {}",
                self.step
            )));
        }
        Ok(())
    }
}

/// One DPI stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpiStage {
    pub x: u32,
    pub y: u32,
}

impl DpiStage {
    pub fn uniform(dpi: u32) -> Self {
        Self { x: dpi, y: dpi }
    }
}

/// The DPI stages and which one is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiState {
    pub stages: Vec<DpiStage>,
    pub active: usize,
}

impl DpiState {
    pub fn current(&self) -> Option<DpiStage> {
        self.stages.get(self.active).copied()
    }

    /// Checks every stage and the active index against `caps`.
    pub fn validate(&self, caps: &DpiCaps) -> Result<()> {
        if self.stages.is_empty() || self.stages.len() > usize::from(caps.max_stages) {
            return Err(Error::InvalidValue(format!(
                "{} stages, the device holds 1..={}",
                self.stages.len(),
                caps.max_stages
            )));
        }
        if self.active >= self.stages.len() {
            return Err(Error::InvalidValue(format!(
                "active stage {} does not exist",
                self.active
            )));
        }
        for s in &self.stages {
            caps.validate(s.x)?;
            caps.validate(s.y)?;
            if !caps.separate_xy && s.x != s.y {
                return Err(Error::InvalidValue(
                    "separate X/Y DPI is not supported".into(),
                ));
            }
        }
        Ok(())
    }
}

/// DPI capability.
pub trait Dpi {
    fn caps(&self) -> DpiCaps;
    fn get(&mut self) -> Result<DpiState>;
    fn set(&mut self, state: &DpiState) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> DpiCaps {
        DpiCaps {
            min: 100,
            max: 32_000,
            step: 50,
            max_stages: 5,
            separate_xy: false,
        }
    }

    #[test]
    fn validates_range_and_step() {
        let c = caps();
        assert!(c.validate(100).is_ok());
        assert!(c.validate(32_000).is_ok());
        assert!(c.validate(800).is_ok());
        assert!(c.validate(50).is_err());
        assert!(c.validate(32_050).is_err());
        assert!(c.validate(825).is_err());
    }

    #[test]
    fn validates_state() {
        let c = caps();
        let ok = DpiState {
            stages: vec![DpiStage::uniform(800), DpiStage::uniform(1600)],
            active: 1,
        };
        assert!(ok.validate(&c).is_ok());
        assert_eq!(ok.current(), Some(DpiStage::uniform(1600)));

        let bad_active = DpiState {
            active: 2,
            ..ok.clone()
        };
        assert!(bad_active.validate(&c).is_err());

        let empty = DpiState {
            stages: vec![],
            active: 0,
        };
        assert!(empty.validate(&c).is_err());

        let too_many = DpiState {
            stages: vec![DpiStage::uniform(800); 6],
            active: 0,
        };
        assert!(too_many.validate(&c).is_err());

        let xy = DpiState {
            stages: vec![DpiStage { x: 800, y: 1600 }],
            active: 0,
        };
        assert!(xy.validate(&c).is_err());
        assert!(
            xy.validate(&DpiCaps {
                separate_xy: true,
                ..c
            })
            .is_ok()
        );
    }
}

use crate::{Error, Result};

/// One run of valid DPI values: `min..=max` in steps of `step`
/// (`step == 0` means the single value `min`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpiRange {
    pub min: u32,
    pub max: u32,
    pub step: u32,
}

impl DpiRange {
    pub fn single(v: u32) -> Self {
        Self {
            min: v,
            max: v,
            step: 0,
        }
    }

    pub fn contains(&self, v: u32) -> bool {
        if v < self.min || v > self.max {
            return false;
        }
        self.step == 0 && v == self.min || self.step > 0 && (v - self.min) % self.step == 0
    }

    /// The valid value in this range closest to `v`.
    fn nearest(&self, v: u32) -> u32 {
        let v = v.clamp(self.min, self.max);
        if self.step == 0 {
            return self.min;
        }
        let below = self.min + (v - self.min) / self.step * self.step;
        let above = (below + self.step).min(self.max);
        if v - below <= above.saturating_sub(v) {
            below
        } else {
            above
        }
    }
}

/// What the sensor supports. Read from the device at runtime, never hard-coded.
///
/// Sensors report *segmented* ranges: the SUPERLIGHT 2 goes 100–200 in steps
/// of 1, 200–500 in steps of 2, … up to 32 000–44 000 in steps of 200.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiCaps {
    /// Valid values, ascending.
    pub ranges: Vec<DpiRange>,
    /// Maximum number of DPI stages the device holds (1 if only the current
    /// DPI can be set).
    pub max_stages: u8,
    /// Separate X and Y values are supported.
    pub separate_xy: bool,
}

impl DpiCaps {
    pub fn min(&self) -> u32 {
        self.ranges.iter().map(|r| r.min).min().unwrap_or(0)
    }

    pub fn max(&self) -> u32 {
        self.ranges.iter().map(|r| r.max).max().unwrap_or(0)
    }

    /// Checks a single DPI value against the ranges.
    pub fn validate(&self, dpi: u32) -> Result<()> {
        if self.ranges.iter().any(|r| r.contains(dpi)) {
            return Ok(());
        }
        let (min, max) = (self.min(), self.max());
        if dpi < min || dpi > max {
            Err(Error::InvalidValue(format!(
                "{dpi} DPI is outside {min}..={max}"
            )))
        } else {
            Err(Error::InvalidValue(format!(
                "{dpi} DPI is not a value the sensor supports (nearest: {})",
                self.nearest(dpi)
            )))
        }
    }

    /// The supported value closest to `dpi` (for sliders and typed values).
    pub fn nearest(&self, dpi: u32) -> u32 {
        self.ranges
            .iter()
            .map(|r| r.nearest(dpi))
            .min_by_key(|&v| v.abs_diff(dpi))
            .unwrap_or(dpi)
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

    /// The SUPERLIGHT 2's real ranges (spike S3).
    fn superlight2() -> DpiCaps {
        let r = |min, max, step| DpiRange { min, max, step };
        DpiCaps {
            ranges: vec![
                r(100, 200, 1),
                r(200, 500, 2),
                r(500, 1000, 5),
                r(1000, 2000, 10),
                r(2000, 5000, 20),
                r(5000, 10_000, 50),
                r(10_000, 20_000, 100),
                r(20_000, 32_000, 125),
                r(32_000, 44_000, 200),
            ],
            max_stages: 1,
            separate_xy: true,
        }
    }

    #[test]
    fn segmented_ranges() {
        let c = superlight2();
        assert_eq!((c.min(), c.max()), (100, 44_000));
        for ok in [
            100, 101, 200, 202, 800, 1600, 1610, 2020, 5050, 26_000, 44_000,
        ] {
            assert!(c.validate(ok).is_ok(), "{ok}");
        }
        for bad in [99, 201, 803, 1605, 2010, 26_010, 44_200] {
            assert!(c.validate(bad).is_err(), "{bad}");
        }
        assert!(
            c.validate(803)
                .unwrap_err()
                .to_string()
                .contains("nearest: 805")
        );
    }

    #[test]
    fn nearest_snaps() {
        let c = superlight2();
        assert_eq!(c.nearest(803), 805);
        assert_eq!(c.nearest(802), 800);
        assert_eq!(c.nearest(1605), 1600); // ties go down
        assert_eq!(c.nearest(50), 100);
        assert_eq!(c.nearest(99_999), 44_000);
        assert_eq!(c.nearest(43_950), 44_000);
        let list = DpiCaps {
            ranges: vec![DpiRange::single(400), DpiRange::single(800)],
            max_stages: 1,
            separate_xy: false,
        };
        assert_eq!(list.nearest(500), 400);
        assert!(list.validate(800).is_ok());
        assert!(list.validate(600).is_err());
        assert_eq!(
            DpiCaps {
                ranges: vec![],
                max_stages: 1,
                separate_xy: false
            }
            .nearest(7),
            7
        );
    }

    #[test]
    fn validates_state() {
        let c = DpiCaps {
            max_stages: 5,
            separate_xy: false,
            ..superlight2()
        };
        let ok = DpiState {
            stages: vec![DpiStage::uniform(800), DpiStage::uniform(1600)],
            active: 1,
        };
        assert!(ok.validate(&c).is_ok());
        assert_eq!(ok.current(), Some(DpiStage::uniform(1600)));
        assert!(
            DpiState {
                active: 2,
                ..ok.clone()
            }
            .validate(&c)
            .is_err()
        );
        assert!(
            DpiState {
                stages: vec![],
                active: 0
            }
            .validate(&c)
            .is_err()
        );
        assert!(
            DpiState {
                stages: vec![DpiStage::uniform(800); 6],
                active: 0
            }
            .validate(&c)
            .is_err()
        );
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

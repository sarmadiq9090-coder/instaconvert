//! Exact money arithmetic in integer minor units. No floats.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Money {
    /// Value × 10^scale.
    pub minor: i128,
    pub scale: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoneyError {
    Parse,
    Overflow,
}

const MAX_SCALE: u8 = 6;

impl Money {
    pub fn new(minor: i128, scale: u8) -> Self {
        Self { minor, scale }
    }

    pub fn from_parts(minor: &str, scale: u8) -> Result<Self, MoneyError> {
        if scale > MAX_SCALE {
            return Err(MoneyError::Overflow);
        }
        let minor: i128 = minor.parse().map_err(|_| MoneyError::Parse)?;
        Ok(Self { minor, scale })
    }

    /// Same value at a larger scale (never loses digits).
    pub fn rescale(self, scale: u8) -> Result<Self, MoneyError> {
        if scale < self.scale || scale > MAX_SCALE {
            return Err(MoneyError::Overflow);
        }
        let k = 10i128.pow(u32::from(scale - self.scale));
        self.minor.checked_mul(k).map(|minor| Self { minor, scale }).ok_or(MoneyError::Overflow)
    }

    fn aligned(a: Self, b: Self) -> Result<(Self, Self), MoneyError> {
        let s = a.scale.max(b.scale);
        Ok((a.rescale(s)?, b.rescale(s)?))
    }

    pub fn checked_add(self, o: Self) -> Result<Self, MoneyError> {
        let (a, b) = Self::aligned(self, o)?;
        a.minor.checked_add(b.minor).map(|minor| Self { minor, scale: a.scale }).ok_or(MoneyError::Overflow)
    }

    pub fn checked_sub(self, o: Self) -> Result<Self, MoneyError> {
        self.checked_add(Self { minor: -o.minor, scale: o.scale })
    }

    pub fn is_zero(self) -> bool {
        self.minor == 0
    }

    /// Value equality across scales (1.50 == 1.5).
    pub fn same_value(self, o: Self) -> bool {
        Self::aligned(self, o).is_ok_and(|(a, b)| a.minor == b.minor)
    }

    pub fn minor_string(self) -> String {
        self.minor.to_string()
    }
}

impl fmt::Display for Money {
    /// Plain decimal, ASCII digits, no grouping: `-1234.50`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let neg = self.minor < 0;
        let digits = self.minor.unsigned_abs().to_string();
        let s = usize::from(self.scale);
        let (int, frac) = if s == 0 {
            (digits.as_str().to_string(), String::new())
        } else if digits.len() > s {
            let (a, b) = digits.split_at(digits.len() - s);
            (a.to_string(), b.to_string())
        } else {
            ("0".to_string(), format!("{digits:0>s$}"))
        };
        if neg {
            f.write_str("-")?;
        }
        f.write_str(&int)?;
        if !frac.is_empty() {
            write!(f, ".{frac}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_across_scales() {
        let a = Money::new(150, 2); // 1.50
        let b = Money::new(2, 0); // 2
        assert_eq!(a.checked_add(b).unwrap(), Money::new(350, 2));
        assert!(Money::new(15, 1).same_value(Money::new(150, 2)));
        assert_eq!(Money::new(-5, 2).to_string(), "-0.05");
        assert_eq!(Money::new(123456, 0).to_string(), "123456");
        assert_eq!(Money::new(100, 3).to_string(), "0.100");
    }

    #[test]
    fn overflow_is_an_error() {
        assert_eq!(Money::new(i128::MAX, 0).checked_add(Money::new(1, 0)), Err(MoneyError::Overflow));
        assert_eq!(Money::new(1, 0).rescale(7), Err(MoneyError::Overflow));
    }
}

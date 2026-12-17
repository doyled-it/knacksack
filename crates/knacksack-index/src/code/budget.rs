/// Maximum input for one file and for all input followed by one part.
pub const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum input admitted across a package, with cached files charged once per language.
pub(super) const MAX_PACKAGE_INPUT_BYTES: usize = 16 * 1024 * 1024;
pub(super) const STEPS_PER_BYTE: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LimitReached;

#[derive(Debug)]
pub struct Budget {
    input_bytes: usize,
    pub(super) steps_left: usize,
    pub(super) denied_step: bool,
    step_limit: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self::limited(usize::MAX)
    }
}

impl Budget {
    pub(super) fn limited(step_limit: usize) -> Self {
        Self {
            input_bytes: 0,
            steps_left: 0,
            denied_step: false,
            step_limit,
        }
    }

    pub fn add_input(&mut self, bytes: usize) -> Result<(), LimitReached> {
        self.input_bytes = self
            .input_bytes
            .checked_add(bytes)
            .filter(|total| *total <= MAX_INPUT_BYTES)
            .ok_or(LimitReached)?;
        self.steps_left = (self.steps_left + bytes * STEPS_PER_BYTE).min(self.step_limit);
        Ok(())
    }

    pub fn spend(&mut self, steps: usize) -> Result<(), LimitReached> {
        let Some(remaining) = self.steps_left.checked_sub(steps) else {
            self.denied_step = true;
            return Err(LimitReached);
        };
        self.steps_left = remaining;
        Ok(())
    }
}

pub const MAX_INPUT_BYTES: usize = 32 * 1024 * 1024;
const STEPS_PER_BYTE: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LimitReached;

#[derive(Debug, Default)]
pub struct Budget {
    input_bytes: usize,
    steps_left: usize,
}

impl Budget {
    pub fn add_input(&mut self, bytes: usize) -> Result<(), LimitReached> {
        self.input_bytes = self
            .input_bytes
            .checked_add(bytes)
            .filter(|total| *total <= MAX_INPUT_BYTES)
            .ok_or(LimitReached)?;
        self.steps_left += bytes * STEPS_PER_BYTE;
        Ok(())
    }

    pub fn spend(&mut self, steps: usize) -> Result<(), LimitReached> {
        self.steps_left = self.steps_left.checked_sub(steps).ok_or(LimitReached)?;
        Ok(())
    }
}

use std::time::{Duration, Instant};

pub const QUIET: Duration = Duration::from_millis(250);
pub const OSD_TIME: Duration = Duration::from_millis(1200);
const FRESH: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    raw: u32,
    max: u32,
}

impl Reading {
    pub fn new(raw: u32, max: u32) -> Option<Self> {
        (max != 0 && raw <= max).then_some(Self { raw, max })
    }

    pub fn raw(self) -> u32 {
        self.raw
    }

    pub fn percent(self) -> u8 {
        ((u64::from(self.raw) * 100 + u64::from(self.max) / 2) / u64::from(self.max)) as u8
    }

    pub fn encode(self, percent: u8) -> u32 {
        ((u64::from(percent) * u64::from(self.max) + 50) / 100) as u32
    }
}

#[derive(Default)]
pub struct Wheel(i32);

impl Wheel {
    pub fn delta(&mut self, units: i16) -> i32 {
        self.0 += i32::from(units);
        let steps = self.0 / 120;
        self.0 %= 120;
        steps * 2
    }

    pub fn clear(&mut self) {
        self.0 = 0;
    }

    pub fn discard_outward_remainder(&mut self, goal: u8) {
        if (goal == 0 && self.0 < 0) || (goal == 100 && self.0 > 0) {
            self.clear();
        }
    }
}

fn offset(percent: u8, delta: i32) -> u8 {
    i32::from(percent).saturating_add(delta).clamp(0, 100) as u8
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub generation: u64,
    pub sequence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub stamp: Stamp,
    pub raw: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Probing,
    Unavailable,
    Ready,
    Pending,
    Unconfirmed,
    WriteFailed,
}

#[derive(Clone, Copy)]
enum Intent {
    None,
    Relative { delta: i32, low: u8, high: u8 },
    Absolute(u8),
}

impl Intent {
    fn add(self, change: i32) -> Self {
        match self {
            Self::None => Self::Relative {
                delta: change,
                low: offset(0, change),
                high: offset(100, change),
            },
            Self::Relative { delta, low, high } => Self::Relative {
                delta: delta.saturating_add(change),
                low: offset(low, change),
                high: offset(high, change),
            },
            Self::Absolute(percent) => Self::Absolute(offset(percent, change)),
        }
    }

    fn apply(self, base: u8) -> Option<u8> {
        match self {
            Self::None => None,
            Self::Relative { delta, low, high } => Some(offset(base, delta).clamp(low, high)),
            Self::Absolute(value) => Some(value),
        }
    }
}

struct Pending {
    target: Target,
    due: Instant,
    written: bool,
    verifying: bool,
}

struct Refresh {
    intent: Intent,
    preview: Option<u8>,
}

impl Refresh {
    fn new() -> Self {
        Self {
            intent: Intent::None,
            preview: None,
        }
    }
}

pub struct Brightness {
    pub generation: u64,
    pub status: Status,
    sequence: u64,
    reading: Option<Reading>,
    checked: Option<Instant>,
    goal: u8,
    refresh: Option<Refresh>,
    last_input: Option<Instant>,
    pending: Option<Pending>,
}

impl Brightness {
    pub fn new() -> Self {
        Self {
            generation: 1,
            status: Status::Probing,
            sequence: 0,
            reading: None,
            checked: None,
            goal: 0,
            refresh: Some(Refresh::new()),
            last_input: None,
            pending: None,
        }
    }

    pub fn invalidate(&mut self) {
        let generation = self.generation + 1;
        *self = Self::new();
        self.generation = generation;
    }

    pub fn can_adjust(&self) -> bool {
        self.reading.is_some()
            && (self.refresh.is_some() || matches!(self.status, Status::Ready | Status::Pending))
    }

    pub fn reading_percent(&self) -> Option<u8> {
        self.reading.map(Reading::percent)
    }

    pub fn refreshing(&self) -> bool {
        self.refresh.is_some()
    }

    pub fn display(&self) -> Option<u8> {
        self.reading.map(|reading| {
            if self.status == Status::Pending {
                self.refresh
                    .as_ref()
                    .and_then(|r| r.preview)
                    .unwrap_or(self.goal)
            } else {
                reading.percent()
            }
        })
    }

    pub fn interaction_goal(&self) -> u8 {
        self.refresh
            .as_ref()
            .and_then(|r| r.preview)
            .unwrap_or(self.goal)
    }

    pub fn begin_refresh(&mut self, now: Instant) -> bool {
        if self.refresh.is_some()
            || self.pending.is_some()
            || self
                .checked
                .is_some_and(|at| now.duration_since(at) < FRESH)
        {
            return false;
        }
        self.refresh = Some(Refresh::new());
        if self.reading.is_none() {
            self.status = Status::Probing;
        }
        true
    }

    pub fn refreshed(
        &mut self,
        generation: u64,
        reading: Option<Reading>,
        now: Instant,
    ) -> Option<Target> {
        if generation != self.generation {
            return None;
        }
        let refresh = self.refresh.take()?;
        let Some(reading) = reading else {
            self.checked = None;
            self.status = if self.reading.is_some() {
                Status::Unconfirmed
            } else {
                Status::Unavailable
            };
            return None;
        };
        if self.reading != Some(reading) {
            self.goal = reading.percent();
        }
        self.reading = Some(reading);
        self.checked = Some(now);
        self.status = Status::Ready;
        self.apply(
            refresh.intent.apply(self.goal)?,
            self.last_input.unwrap_or(now),
        )
    }

    pub fn step(&mut self, delta: i32, now: Instant) -> Option<Target> {
        if delta == 0 || !self.can_adjust() {
            return None;
        }
        if let Some(refresh) = self.refresh.as_mut() {
            refresh.intent = refresh.intent.add(delta);
            let previous = refresh.preview.unwrap_or(self.goal);
            refresh.preview = Some(offset(previous, delta));
            self.last_input = Some(now);
            self.status = Status::Pending;
            return None;
        }
        self.input(offset(self.goal, delta), now)
    }

    pub fn absolute(&mut self, percent: u8, now: Instant) -> Option<Target> {
        if !self.can_adjust() {
            return None;
        }
        let percent = percent.min(100);
        if let Some(refresh) = self.refresh.as_mut() {
            refresh.intent = Intent::Absolute(percent);
            refresh.preview = Some(percent);
            self.last_input = Some(now);
            self.status = Status::Pending;
            return None;
        }
        self.input(percent, now)
    }

    fn input(&mut self, goal: u8, now: Instant) -> Option<Target> {
        self.last_input = Some(now);
        if let Some(pending) = self.pending.as_mut()
            && !pending.verifying
        {
            pending.due = now + QUIET;
        }
        self.apply(goal, now)
    }

    fn apply(&mut self, goal: u8, now: Instant) -> Option<Target> {
        if goal == self.goal {
            return None;
        }
        let reading = self.reading?;
        self.goal = goal;
        self.sequence += 1;
        let target = Target {
            stamp: Stamp {
                generation: self.generation,
                sequence: self.sequence,
            },
            raw: reading.encode(goal),
        };
        self.pending = Some(Pending {
            target,
            due: now + QUIET,
            written: false,
            verifying: false,
        });
        self.status = Status::Pending;
        Some(target)
    }

    pub fn written(&mut self, stamp: Stamp, success: bool, disconnected: bool) -> bool {
        let Some(pending) = self.pending.as_mut().filter(|p| p.target.stamp == stamp) else {
            return false;
        };
        if success {
            pending.written = true;
        } else {
            self.fail(Status::WriteFailed, disconnected);
        }
        true
    }

    pub fn confirmation_at(&self) -> Option<Instant> {
        self.pending
            .as_ref()
            .filter(|p| p.written && !p.verifying)
            .map(|p| p.due)
    }

    pub fn confirm(&mut self, now: Instant) -> Option<Target> {
        let pending = self.pending.as_mut()?;
        if !pending.written || pending.verifying || now < pending.due {
            return None;
        }
        pending.verifying = true;
        Some(pending.target)
    }

    pub fn confirmed(
        &mut self,
        target: Target,
        reading: Option<Reading>,
        disconnected: bool,
        now: Instant,
    ) -> bool {
        if !self.pending.as_ref().is_some_and(|p| p.target == target) {
            return false;
        }
        self.pending = None;
        if let Some(reading) = reading {
            if reading.raw() != target.raw {
                self.goal = reading.percent();
            }
            self.reading = Some(reading);
            self.checked = Some(now);
            self.status = Status::Ready;
        } else {
            self.fail(Status::Unconfirmed, disconnected);
        }
        true
    }

    fn fail(&mut self, status: Status, disconnected: bool) {
        self.pending = None;
        self.checked = None;
        if disconnected {
            self.reading = None;
            self.status = Status::Unavailable;
        } else {
            if let Some(reading) = self.reading {
                self.goal = reading.percent();
            }
            self.status = status;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(raw: u32, max: u32, now: Instant) -> Brightness {
        let mut state = Brightness::new();
        assert_eq!(state.refreshed(1, Reading::new(raw, max), now), None);
        state
    }

    #[test]
    fn t01_signed_wheel_and_hover_reset() {
        let now = Instant::now();
        let mut state = ready(20, 100, now);
        let mut wheel = Wheel::default();
        assert_eq!(state.step(wheel.delta(60), now), None);
        assert_eq!(state.display(), Some(20));
        assert_eq!(state.step(wheel.delta(60), now).unwrap().raw, 22);
        assert_eq!(state.step(wheel.delta(-240), now).unwrap().raw, 18);
        assert_eq!(wheel.delta(60), 0);
        wheel.clear();
        assert_eq!(wheel.delta(60), 0);
        assert_eq!(wheel.delta(-120), 0);
        assert_eq!(wheel.delta(-60), -2);
    }

    #[test]
    fn t02_limits_reverse_without_duplicate_targets() {
        let now = Instant::now();
        for (start, delta, limit, reverse) in [(99, 2, 100, 98), (1, -2, 0, 2)] {
            let mut state = ready(start, 100, now);
            assert_eq!(state.step(delta, now).unwrap().raw, limit);
            assert_eq!(state.step(delta, now), None);
            assert_eq!(state.step(-delta, now).unwrap().raw, reverse);
        }
        let mut state = ready(99, 100, now);
        let mut wheel = Wheel::default();
        assert_eq!(state.step(wheel.delta(180), now).unwrap().raw, 100);
        wheel.discard_outward_remainder(state.interaction_goal());
        assert_eq!(state.step(wheel.delta(-120), now).unwrap().raw, 98);
    }

    #[test]
    fn t03_conversion_invalid_values_and_low_resolution() {
        let reading = Reading::new(128, 255).unwrap();
        assert_eq!(reading.encode(50), 128);
        assert_eq!(reading.percent(), 50);
        assert_eq!(Reading::new(0, 0), None);
        assert_eq!(Reading::new(256, 255), None);
        assert_eq!(
            Reading::new(u32::MAX, u32::MAX).unwrap().encode(100),
            u32::MAX
        );
        let now = Instant::now();
        let mut state = ready(2, 10, now);
        assert_eq!(state.step(2, now).unwrap().raw, 2);
        assert_eq!(state.step(2, now).unwrap().raw, 2);
        assert_eq!(state.step(2, now).unwrap().raw, 3);
        assert_eq!(ready(1, 0, now).step(2, now), None);
    }

    #[test]
    fn t05_old_completions_cannot_override_newer_input_or_device() {
        let now = Instant::now();
        let mut state = ready(20, 100, now);
        let old = state.step(2, now).unwrap();
        let new = state.step(2, now).unwrap();
        assert!(!state.confirmed(old, Reading::new(22, 100), false, now));
        assert!(!state.written(old.stamp, false, false));
        assert_eq!(state.display(), Some(24));
        state.invalidate();
        assert!(!state.written(new.stamp, true, false));
        assert_eq!(state.refreshed(1, Reading::new(24, 100), now), None);
        assert_eq!(state.display(), None);
        assert_eq!(state.refreshed(2, Reading::new(70, 100), now), None);
        assert_eq!(state.display(), Some(70));
    }

    #[test]
    fn t06_failure_and_actual_readback() {
        let now = Instant::now();
        let mut state = ready(20, 100, now);
        let target = state.step(2, now).unwrap();
        assert!(state.written(target.stamp, false, false));
        assert_eq!(state.status, Status::WriteFailed);
        assert_eq!(state.display(), Some(20));
        assert_eq!(state.confirmation_at(), None);
        for (read, lost, status, shown) in [
            (None, false, Status::Unconfirmed, Some(20)),
            (Reading::new(21, 100), false, Status::Ready, Some(21)),
            (None, true, Status::Unavailable, None),
        ] {
            let mut state = ready(20, 100, now);
            let target = state.step(2, now).unwrap();
            assert!(state.written(target.stamp, true, false));
            assert_eq!(state.confirm(now + QUIET), Some(target));
            assert!(state.confirmed(target, read, lost, now + QUIET));
            assert_eq!(state.status, status);
            assert_eq!(state.display(), shown);
            assert_eq!(state.confirm(now + QUIET * 2), None);
        }
    }

    #[test]
    fn t07_refresh_rebases_scroll_and_preserves_absolute_target() {
        let now = Instant::now();
        let stale = now + FRESH;
        for (absolute, expected) in [(None, 44), (Some(60), 60), (Some(24), 24), (Some(40), 40)] {
            let mut state = ready(20, 100, now);
            assert!(state.begin_refresh(stale));
            assert!(!state.begin_refresh(stale));
            assert_eq!(state.step(2, stale), None);
            assert_eq!(state.step(2, stale), None);
            assert_eq!(state.display(), Some(24));
            if let Some(percent) = absolute {
                assert_eq!(state.absolute(percent, stale), None);
            }
            let write = state.refreshed(1, Reading::new(40, 100), stale);
            assert_eq!(write.map(|target| target.raw).unwrap_or(40), expected);
            assert_eq!(state.display(), Some(expected as u8));
        }
        let mut state = ready(20, 100, now);
        assert!(state.begin_refresh(stale));
        state.step(4, stale);
        assert_eq!(
            state
                .refreshed(1, Reading::new(20, 100), stale)
                .unwrap()
                .raw,
            24
        );
    }

    #[test]
    fn t08_confirmation_waits_for_latest_input_and_completion() {
        let now = Instant::now();
        let first = now + Duration::from_millis(100);
        let mut state = ready(20, 100, now);
        let old = state.step(2, now).unwrap();
        let new = state.step(2, first).unwrap();
        assert!(!state.written(old.stamp, true, false));
        assert_eq!(state.confirm(first + QUIET), None);
        assert!(state.written(new.stamp, true, false));
        assert_eq!(state.confirm(now + QUIET), None);
        assert_eq!(state.confirm(first + QUIET), Some(new));
        assert_eq!(state.confirm(first + QUIET * 2), None);
        assert!(state.confirmed(new, Reading::new(24, 100), false, first + QUIET));
        assert_eq!(state.confirm(first + Duration::from_secs(60)), None);
    }
}

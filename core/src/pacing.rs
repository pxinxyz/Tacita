use core::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramePacing {
    pub vsync: bool,
    pub limit_hz: Option<u32>,
    pub reactive: bool,
}

impl Default for FramePacing {
    fn default() -> Self {
        Self {
            vsync: true,
            limit_hz: None,
            reactive: false,
        }
    }
}

impl FramePacing {
    pub fn period(self, refresh_millihertz: Option<u32>) -> Duration {
        let refresh = refresh_millihertz
            .filter(|&v| self.vsync && v > 0)
            .map(u64::from);
        let cap = self
            .limit_hz
            .filter(|&v| v > 0)
            .map(|v| u64::from(v) * 1000);
        let rate = match (cap, refresh) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            _ => return Duration::ZERO,
        };
        Duration::from_nanos(((1_000_000_000_000 + rate / 2) / rate).max(1))
    }
}

#[derive(Default)]
pub struct FramePacer {
    next: Duration,
    period: Duration,
    wake: Option<Duration>,
    reactive: bool,
}

impl FramePacer {
    pub fn presented(
        &mut self,
        start: Duration,
        settings: FramePacing,
        refresh_millihertz: Option<u32>,
        redraw_in: Option<Duration>,
    ) {
        let period = settings.period(refresh_millihertz);
        let base = if period != self.period
            || start < self.next
            || start.saturating_sub(self.next) >= period
        {
            start
        } else {
            self.next
        };
        self.next = base.saturating_add(period);
        self.period = period;
        self.reactive = settings.reactive;
        self.wake = redraw_in.map(|delay| start.saturating_add(delay));
    }

    pub fn delay(&self, now: Duration, invalidated: bool) -> Option<Duration> {
        let deadline = if self.reactive && !invalidated {
            self.next.max(self.wake?)
        } else {
            self.next
        };
        Some(deadline.saturating_sub(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fractional_refresh_and_caps() {
        let mut p = FramePacing::default();
        assert_eq!(p.period(Some(59940)).as_nanos(), 16683350);
        p.limit_hz = Some(120);
        assert_eq!(p.period(Some(60000)).as_nanos(), 16666667);
        assert_eq!(p.period(Some(144000)).as_nanos(), 8333333);
        p.vsync = false;
        assert_eq!(p.period(Some(60000)).as_nanos(), 8333333);
        p.limit_hz = None;
        assert!(p.period(Some(60000)).is_zero());
    }
    #[test]
    fn deadlines_correct_jitter_and_skip_missed_frames() {
        let mut p = FramePacer::default();
        let ms = Duration::from_millis;
        let mut settings = FramePacing::default();
        for (start, next) in [(100, 110), (111, 120), (260, 270)] {
            p.presented(ms(start), settings, Some(100000), None);
            assert_eq!(p.delay(ms(start), false), Some(ms(next - start)));
        }
        settings.reactive = true;
        p.presented(ms(270), settings, Some(100000), None);
        assert_eq!(p.delay(ms(280), false), None);
        assert_eq!(p.delay(ms(271), true), Some(ms(9)));
        p.presented(ms(280), settings, Some(100000), Some(ms(200)));
        assert_eq!(p.delay(ms(300), false), Some(ms(180)));
    }
}

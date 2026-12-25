use crate::state::{Reading, Target};
use std::{
    io,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Copy, Debug)]
pub struct Fault {
    pub disconnected: bool,
    pub message: &'static str,
}

pub trait Monitor {
    fn read(&mut self) -> Result<Reading, Fault>;
    fn write(&mut self, raw: u32) -> Result<(), Fault>;
}

pub enum Event {
    Probed(u64, Result<Reading, Fault>),
    Written(Target, Result<(), Fault>),
    Confirmed(Target, Result<Reading, Fault>),
}

#[derive(Clone, Copy)]
struct Probe {
    generation: u64,
    reopen: bool,
    retry: bool,
}

#[derive(Clone, Copy)]
enum Request {
    Write(Target),
    Confirm(Target),
}

impl Request {
    fn target(self) -> Target {
        match self {
            Self::Write(target) | Self::Confirm(target) => target,
        }
    }
}

#[derive(Default)]
struct Slot {
    generation: u64,
    stop: bool,
    probe: Option<Probe>,
    request: Option<Request>,
}

#[derive(Default)]
struct Mailbox {
    slot: Mutex<Slot>,
    wake: Condvar,
}

impl Mailbox {
    fn wait(&self, generation: u64, delay: Duration) -> bool {
        let idle = |slot: &Slot| {
            !slot.stop
                && slot.generation == generation
                && slot.probe.is_none()
                && slot.request.is_none()
        };
        let (_slot, outcome) = self
            .wake
            .wait_timeout_while(self.slot.lock().unwrap(), delay, |slot| idle(slot))
            .unwrap();
        outcome.timed_out()
    }
}

pub struct Worker {
    mailbox: Arc<Mailbox>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start<M: Monitor>(
        open: impl FnMut() -> Result<M, Fault> + Send + 'static,
        publish: impl Fn(Event) + Send + 'static,
    ) -> io::Result<Self> {
        let mailbox = Arc::<Mailbox>::default();
        let receiver = mailbox.clone();
        let thread = thread::Builder::new()
            .name("brightness-device".into())
            .spawn(move || run(&receiver, open, publish))?;
        Ok(Self {
            mailbox,
            thread: Some(thread),
        })
    }

    pub fn invalidate(&self, generation: u64) {
        let mut slot = self.mailbox.slot.lock().unwrap();
        slot.generation = generation;
        slot.probe = None;
        slot.request = None;
        self.mailbox.wake.notify_one();
    }

    pub fn probe(&self, generation: u64, reopen: bool, retry: bool) {
        let mut slot = self.mailbox.slot.lock().unwrap();
        if slot.generation == generation && !slot.stop {
            slot.probe = Some(Probe {
                generation,
                reopen,
                retry,
            });
            self.mailbox.wake.notify_one();
        }
    }

    pub fn write(&self, target: Target) {
        self.submit(Request::Write(target));
    }

    pub fn confirm(&self, target: Target) {
        self.submit(Request::Confirm(target));
    }

    fn submit(&self, request: Request) {
        let mut slot = self.mailbox.slot.lock().unwrap();
        if slot.generation == request.target().stamp.generation && !slot.stop {
            slot.request = Some(request);
            self.mailbox.wake.notify_one();
        }
    }

    pub fn cancel(&self) {
        let mut slot = self.mailbox.slot.lock().unwrap();
        slot.stop = true;
        slot.request = None;
        slot.probe = None;
        self.mailbox.wake.notify_one();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

const DISCONNECTED: Fault = Fault {
    disconnected: true,
    message: "亮度不可用，请检查 DDC/CI",
};
const PROBE_BACKOFF_MS: [u64; 3] = [400, 1000, 2000];

fn run<M: Monitor>(
    mailbox: &Mailbox,
    mut open: impl FnMut() -> Result<M, Fault>,
    publish: impl Fn(Event),
) {
    let mut monitor: Option<M> = None;
    let mut known_raw = None;
    loop {
        let mut slot = mailbox
            .wake
            .wait_while(mailbox.slot.lock().unwrap(), |s| {
                !s.stop && s.probe.is_none() && s.request.is_none()
            })
            .unwrap();
        if slot.stop {
            break;
        }
        if let Some(probe) = slot.probe.take() {
            drop(slot);
            if probe.reopen {
                monitor = None;
            }
            let mut result = probe_read(&mut monitor, &mut open);
            if probe.retry {
                for delay in PROBE_BACKOFF_MS {
                    if result.is_ok()
                        || !mailbox.wait(probe.generation, Duration::from_millis(delay))
                    {
                        break;
                    }
                    result = probe_read(&mut monitor, &mut open);
                }
            }
            known_raw = result.as_ref().ok().map(|value| value.raw());
            publish(Event::Probed(probe.generation, result));
            continue;
        }
        let request = slot.request.take().unwrap();
        drop(slot);
        match request {
            Request::Write(target) => {
                let result = if known_raw == Some(target.raw) {
                    Ok(())
                } else {
                    monitor
                        .as_mut()
                        .ok_or(DISCONNECTED)
                        .and_then(|m| m.write(target.raw))
                };
                known_raw = result.as_ref().ok().map(|_| target.raw);
                if result.is_err_and(|e| e.disconnected) {
                    monitor = None;
                }
                publish(Event::Written(target, result));
            }
            Request::Confirm(target) => {
                let mut result = monitor.as_mut().ok_or(DISCONNECTED).and_then(Monitor::read);
                if result.is_ok_and(|r| r.raw() != target.raw)
                    && mailbox.wait(target.stamp.generation, Duration::from_millis(100))
                {
                    result = monitor.as_mut().ok_or(DISCONNECTED).and_then(Monitor::read);
                }
                known_raw = result.as_ref().ok().map(|r| r.raw());
                if result.is_err_and(|e| e.disconnected) {
                    monitor = None;
                }
                publish(Event::Confirmed(target, result));
            }
        }
    }
}

fn probe_read<M: Monitor>(
    monitor: &mut Option<M>,
    open: &mut impl FnMut() -> Result<M, Fault>,
) -> Result<Reading, Fault> {
    if monitor.is_none() {
        *monitor = Some(open()?);
    }
    let result = monitor.as_mut().unwrap().read();
    if result.is_err() {
        *monitor = None;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Stamp;
    use std::sync::mpsc::{self, Receiver, Sender};

    struct Mock {
        observed: Sender<u32>,
        gate: Option<Receiver<()>>,
        raw: u32,
    }

    impl Monitor for Mock {
        fn read(&mut self) -> Result<Reading, Fault> {
            Ok(Reading::new(self.raw, 100).unwrap())
        }

        fn write(&mut self, raw: u32) -> Result<(), Fault> {
            self.observed.send(raw).unwrap();
            if let Some(gate) = self.gate.take() {
                gate.recv_timeout(Duration::from_secs(3)).unwrap();
            }
            self.raw = raw;
            Ok(())
        }
    }

    impl Drop for Mock {
        fn drop(&mut self) {
            let _ = self.observed.send(1000);
        }
    }

    fn stamp(generation: u64, sequence: u64, raw: u32) -> Target {
        Target {
            stamp: Stamp {
                generation,
                sequence,
            },
            raw,
        }
    }

    fn recv<T>(rx: &Receiver<T>) -> T {
        rx.recv_timeout(Duration::from_secs(3)).unwrap()
    }

    #[test]
    fn t04_slow_monitor_only_writes_latest_and_deduplicates() {
        let (observed, writes) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (publish, results) = mpsc::channel();
        let mut gate = Some(gate);
        let worker = Worker::start(
            move || {
                Ok(Mock {
                    observed: observed.clone(),
                    gate: gate.take(),
                    raw: 20,
                })
            },
            move |event| publish.send(event).unwrap(),
        )
        .unwrap();
        worker.invalidate(1);
        worker.probe(1, true, false);
        assert!(matches!(recv(&results), Event::Probed(1, Ok(_))));
        worker.write(stamp(1, 1, 22));
        assert_eq!(recv(&writes), 22);
        for (i, raw) in [24, 26, 28, 24].into_iter().enumerate() {
            worker.write(stamp(1, i as u64 + 2, raw));
        }
        release.send(()).unwrap();
        assert_eq!(recv(&writes), 24);
        assert!(matches!(recv(&results), Event::Written(t, Ok(())) if t.raw == 22));
        assert!(matches!(recv(&results), Event::Written(t, Ok(())) if t == stamp(1, 5, 24)));
        worker.write(stamp(1, 6, 24));
        assert!(matches!(recv(&results), Event::Written(t, Ok(())) if t == stamp(1, 6, 24)));
        worker.confirm(stamp(1, 6, 24));
        assert!(matches!(recv(&results), Event::Confirmed(_, Ok(r)) if r.raw() == 24));
        drop(worker);
        assert_eq!(recv(&writes), 1000);
        assert!(writes.recv().is_err());
    }

    #[test]
    fn t05_device_generation_cancels_queued_work_before_releasing_handles() {
        let (observed, writes) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (publish, results) = mpsc::channel();
        let mut gate = Some(gate);
        let worker = Worker::start(
            move || {
                Ok(Mock {
                    observed: observed.clone(),
                    gate: gate.take(),
                    raw: 20,
                })
            },
            move |event| publish.send(event).unwrap(),
        )
        .unwrap();
        worker.invalidate(1);
        worker.probe(1, true, false);
        assert!(matches!(recv(&results), Event::Probed(1, Ok(_))));
        worker.write(stamp(1, 1, 22));
        assert_eq!(recv(&writes), 22);
        worker.write(stamp(1, 2, 24));
        worker.invalidate(2);
        worker.probe(2, true, false);
        worker.write(stamp(1, 3, 26));
        assert!(writes.try_recv().is_err());
        release.send(()).unwrap();
        assert_eq!(recv(&writes), 1000);
        assert!(matches!(recv(&results), Event::Written(t, Ok(())) if t == stamp(1, 1, 22)));
        assert!(matches!(recv(&results), Event::Probed(2, Ok(_))));
        drop(worker);
        assert_eq!(recv(&writes), 1000);
        assert!(writes.recv().is_err());
    }
}

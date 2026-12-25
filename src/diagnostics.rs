use crate::{
    state::Reading,
    ui::View,
    worker::{Fault, Monitor},
};
use std::{
    cell::Cell,
    fs::File,
    io::{BufWriter, Write},
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Graphics::Gdi::GdiFlush, System::Performance::QueryPerformanceCounter,
    UI::WindowsAndMessaging::WM_APP,
};

pub const MSG_DUMP: u32 = WM_APP + 30;
pub const MSG_TRIAL: u32 = WM_APP + 31;

struct Trace {
    started: Instant,
    rows: Mutex<Vec<Row>>,
    path: PathBuf,
}

struct Row {
    at: u128,
    qpc: i64,
    event: &'static str,
    value: u32,
    duration: u128,
}

static TRACE: OnceLock<Trace> = OnceLock::new();

thread_local! {
    static PAINT: Cell<Option<(Instant, u8, bool)>> = const { Cell::new(None) };
}

pub fn initialize() {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("desktop-test.tsv"));
    let _ = TRACE.set(Trace {
        started: Instant::now(),
        rows: Mutex::new(Vec::new()),
        path,
    });
}

pub fn note(event: &'static str, value: u32) {
    row(event, value, Duration::ZERO);
}

fn row(event: &'static str, value: u32, duration: Duration) {
    if let Some(trace) = TRACE.get() {
        let mut qpc = 0;
        unsafe { QueryPerformanceCounter(&mut qpc) };
        trace.rows.lock().unwrap().push(Row {
            at: trace.started.elapsed().as_micros(),
            qpc,
            event,
            value,
            duration: duration.as_micros(),
        });
    }
}

pub fn input(start: Instant, value: u8, osd: bool) {
    PAINT.set(Some((start, value, osd)));
    note("input", u32::from(value));
}

pub fn painted(osd: bool, view: View) {
    if let Some((start, value, target)) = PAINT.get()
        && osd == target
        && view.value == Some(value)
        && view.detail.is_empty()
    {
        unsafe { GdiFlush() };
        let elapsed = start.elapsed();
        PAINT.set(None);
        row("paint", u32::from(value), elapsed);
    }
}

pub fn dump() {
    if let Some(trace) = TRACE.get()
        && let Ok(file) = File::create(&trace.path)
    {
        let mut file = BufWriter::new(file);
        let _ = writeln!(file, "at_us\tevent\tvalue\tduration_us\tqpc");
        for row in trace.rows.lock().unwrap().iter() {
            let _ = writeln!(
                file,
                "{}\t{}\t{}\t{}\t{}",
                row.at, row.event, row.value, row.duration, row.qpc
            );
        }
    }
}

pub struct Simulated(u32);

impl Simulated {
    pub fn open() -> Result<Self, Fault> {
        note("open", 0);
        Ok(Self(20))
    }
}

impl Monitor for Simulated {
    fn read(&mut self) -> Result<Reading, Fault> {
        let start = Instant::now();
        std::thread::sleep(Duration::from_millis(58));
        row("ddc-read", self.0, start.elapsed());
        Ok(Reading::new(self.0, 100).unwrap())
    }

    fn write(&mut self, raw: u32) -> Result<(), Fault> {
        let start = Instant::now();
        std::thread::sleep(Duration::from_millis(90));
        self.0 = raw;
        row("ddc-write", raw, start.elapsed());
        Ok(())
    }
}

impl Drop for Simulated {
    fn drop(&mut self) {
        note("close", 0);
    }
}

use crate::circuit::StagedFile;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

mod recording;
use recording::Query;
pub use recording::{Recording, WaveIndex};
mod step;
pub use step::{
    STARTUP_CYCLES, StepMetrics, StepResponse, StepSample, StepWindow, sampled_step_response,
    step_response,
};

const MAGIC: &[u8; 8] = b"LITZWV02";
const HEADER_SIZE: u64 = 20;
const WRITE_BUFFER_TARGET: usize = 64 * 1024;
const FILE_BATCH_BYTES: usize = 1024 * 1024;

struct SharedStream {
    flush_requested: AtomicBool,
    has_error: AtomicBool,
    write_cycles: AtomicU64,
    written_time: Mutex<Option<f64>>,
    notices: Mutex<Vec<serde_json::Value>>,
    kept: Mutex<Vec<String>>,
    error: Mutex<Option<io::Error>>,
}

/// Coordinates periodic flushing from a streaming [`Waveform`] to disk while
/// a simulation is running.
pub struct StreamHandle {
    shared: Arc<SharedStream>,
}

impl StreamHandle {
    /// Request that the next row push flush all completed timestamps to disk.
    pub fn request_flush(&self) {
        self.shared.flush_requested.store(true, Ordering::Relaxed);
    }

    /// Timestamp of the last complete row flushed to disk, if any.
    pub fn written_time(&self) -> Option<f64> {
        *self.shared.written_time.lock().expect("stream lock")
    }

    /// What the producer of the rows has sent since the last call. The waveform
    /// carries these without reading them; the solver sends its warnings.
    pub fn take_notices(&self) -> Vec<serde_json::Value> {
        std::mem::take(&mut *self.shared.notices.lock().expect("stream lock"))
    }

    /// The names of [`Waveform::kept_channels`] so far, in the order in which each
    /// kept its first value.
    pub fn kept_channels(&self) -> Vec<String> {
        self.shared.kept.lock().expect("stream lock").clone()
    }

    /// True if an I/O error occurred while streaming rows to disk.
    pub fn has_error(&self) -> bool {
        self.shared.has_error.load(Ordering::Acquire)
    }

    /// Thread CPU cycles spent writing streamed rows to disk.
    pub fn write_cycles(&self) -> u64 {
        self.shared.write_cycles.load(Ordering::Relaxed)
    }
}

struct PendingStream {
    path: PathBuf,
    private: bool,
    shared: Arc<SharedStream>,
}

thread_local! {
    static SELECTED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    static PENDING_STREAM: RefCell<Option<PendingStream>> = const { RefCell::new(None) };
}

/// Restrict the next simulation on this thread to the named channels, including
/// always-on meters, injection probes and individual outputs of multi-output blocks.
pub fn record_only<T>(names: &[String], body: impl FnOnce() -> T) -> T {
    struct Reset(Option<Vec<String>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            SELECTED.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let _reset = Reset(SELECTED.with(|slot| slot.borrow_mut().replace(names.to_vec())));
    body()
}

/// The names of an enclosing [`record_only`], for the one run that reads them.
pub(crate) fn take_selection() -> Option<Vec<String>> {
    SELECTED.with(|slot| slot.borrow_mut().take())
}

/// Scope a streaming waveform target for the simulation created inside `body`.
/// The waveform constructed on this thread will incrementally flush complete
/// rows to `path` on request or when the sample buffer fills.
pub fn stream_staged<T>(
    path: &Path,
    body: impl FnOnce(&StreamHandle) -> T,
) -> (T, Option<io::Error>) {
    stream_to(path, false, body)
}

/// Keep the file private until published with [`finish_staged`] or dropped
/// (a common prefix shared by several branches).
pub fn stream_private<T>(
    path: &Path,
    body: impl FnOnce(&StreamHandle) -> T,
) -> (T, Option<io::Error>) {
    stream_to(path, true, body)
}

fn stream_to<T>(
    path: &Path,
    private: bool,
    body: impl FnOnce(&StreamHandle) -> T,
) -> (T, Option<io::Error>) {
    struct Reset(Option<PendingStream>);
    impl Drop for Reset {
        fn drop(&mut self) {
            PENDING_STREAM.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let shared = Arc::new(SharedStream {
        flush_requested: AtomicBool::new(false),
        has_error: AtomicBool::new(false),
        write_cycles: AtomicU64::new(0),
        written_time: Mutex::new(None),
        notices: Mutex::new(Vec::new()),
        kept: Mutex::new(Vec::new()),
        error: Mutex::new(None),
    });
    let previous = PENDING_STREAM.with(|slot| {
        slot.borrow_mut().replace(PendingStream {
            path: path.to_path_buf(),
            private,
            shared: Arc::clone(&shared),
        })
    });
    let _reset = Reset(previous);
    let handle = StreamHandle {
        shared: Arc::clone(&shared),
    };
    let output = body(&handle);
    let error = shared.error.lock().expect("stream lock").take();
    (output, error)
}

struct WaveStream {
    path: PathBuf,
    shared: Arc<SharedStream>,
    file: Option<File>,
    private: bool,
    temporary: Option<StagedFile>,
    buffer: Vec<u8>,
    failed: bool,
}

impl WaveStream {
    fn start_private(&mut self, channels: &[Channel]) -> io::Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_DELETE_ON_CLOSE also removes the private name if killed.
            options.custom_flags(0x04000000);
        }
        loop {
            let count = NEXT.fetch_add(1, Ordering::Relaxed);
            let mut name = self.path.as_os_str().to_owned();
            name.push(format!(".{}.{count}.tmp", std::process::id()));
            match options.open(&name) {
                Ok(mut file) => {
                    self.temporary = Some(StagedFile(name.into()));
                    write_header(&mut file, 0, channels)?;
                    self.file = Some(file);
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl std::fmt::Debug for WaveStream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WaveStream")
            .field("path", &self.path)
            .field("failed", &self.failed)
            .finish()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Channel {
    pub name: String,
    pub unit: String,
}

impl Channel {
    // A dot cannot occur in a part ID, including a named signal probe.
    pub(crate) const TYPE2_PI: &str = ".pi";

    pub(crate) fn type2_pi(part_path: &str) -> String {
        format!("{part_path}{}", Self::TYPE2_PI)
    }

    pub(crate) fn part_name(part_path: &str, suffix: &str) -> String {
        format!("{part_path}_{suffix}")
    }
}

/// The requested name did not occur in the waveform's channel header.
#[derive(Debug)]
pub struct UnknownChannel(pub String);

impl std::fmt::Display for UnknownChannel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Unknown waveform channel")
    }
}

impl std::error::Error for UnknownChannel {}

#[derive(Debug)]
pub struct Waveform {
    channels: Vec<Channel>,
    samples: Vec<f64>,
    flushed_rows: usize,
    stream: Option<Box<WaveStream>>,
    // Only file readers cache summaries. The solver's in-memory writer can
    // replace its last rows as successive events arrive at the same time.
    summaries: Option<Mutex<Vec<Option<ChannelSummary>>>>,
    /// Columns that keep former values. `None` if read from a file, which does
    /// not say so.
    kept: Option<Vec<bool>>,
}

impl Waveform {
    pub(crate) fn new(signals: impl IntoIterator<Item = Channel>) -> Self {
        let time = Channel {
            name: "time".into(),
            unit: "s".into(),
        };
        let stream = PENDING_STREAM
            .with(|slot| slot.borrow_mut().take())
            .map(|pending| {
                Box::new(WaveStream {
                    path: pending.path,
                    shared: pending.shared,
                    file: None,
                    private: pending.private,
                    temporary: None,
                    buffer: Vec::new(),
                    failed: false,
                })
            });
        let mut channels = vec![time];
        channels.extend(signals);
        Self {
            kept: Some(vec![false; channels.len()]),
            channels,
            samples: Vec::new(),
            flushed_rows: 0,
            stream,
            summaries: None,
        }
    }

    /// Hand a notice to the holder of the [`StreamHandle`] before the rows end.
    pub(crate) fn publish_notice(&self, notice: serde_json::Value) {
        if let Some(stream) = &self.stream {
            let mut notices = stream.shared.notices.lock().expect("stream lock");
            notices.push(notice);
        }
    }

    /// Copy a common prefix into this thread's own (possibly staged) writer.
    pub(crate) fn branch(&self) -> io::Result<Self> {
        let mut wave = Self::new(self.channels[1..].iter().cloned());
        if self.flushed_rows != 0 {
            let prefix = self
                .stream
                .as_ref()
                .ok_or_else(|| invalid("missing prefix stream"))?;
            let source = prefix
                .temporary
                .as_ref()
                .ok_or_else(|| invalid("missing private prefix"))?;
            // Each worker reads the immutable prefix with its own file cursor.
            // No writtenTime is published until the branch itself flushes.
            let stream = wave
                .stream
                .as_mut()
                .ok_or_else(|| invalid("missing branch stream"))?;
            let mut input = open_shared_read(&source.0)?;
            let mut output = open_shared_write(&stream.path, true)?;
            if io::copy(&mut input, &mut output)? != prefix.file.as_ref().unwrap().metadata()?.len()
            {
                return Err(invalid("incomplete branch prefix"));
            }
            stream.file = Some(output);
            wave.flushed_rows = self.flushed_rows;
        }
        wave.samples.clone_from(&self.samples);
        for (column, _) in self.kept.iter().flatten().enumerate().filter(|(_, k)| **k) {
            wave.keep_former(column);
        }
        Ok(wave)
    }

    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    /// Resident rows only. Streaming writers retain just the unflushed tail.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &[f64]> + DoubleEndedIterator {
        self.samples.chunks_exact(self.channels.len())
    }

    fn require_resident_prefix(&self) -> io::Result<()> {
        if self.flushed_rows != 0 {
            return Err(invalid(
                "Only the last part of the waveform remains in memory. Reopen the completed file with waves::read.",
            ));
        }
        Ok(())
    }

    /// Includes the prefix already on disk while streaming.
    pub fn row_count(&self) -> usize {
        self.flushed_rows + self.rows().len()
    }

    pub fn last_time(&self) -> Option<f64> {
        self.rows().last().map(|row| row[0])
    }

    pub(crate) fn reserve_rows(&mut self, rows: usize) {
        // Bound the upfront allocation for long runs and canceled simulations.
        let max_values = FILE_BATCH_BYTES / size_of::<f64>();
        self.samples
            .reserve(rows.saturating_mul(self.channels.len()).min(max_values));
    }

    pub(crate) fn push(&mut self, time: f64, row: impl Iterator<Item = f64>) -> bool {
        self.append(time, row) && self.flush_when_due()
    }

    /// Store the left and right rows of one time, or neither of them.
    pub(crate) fn push_pair(
        &mut self,
        time: f64,
        left: impl Iterator<Item = f64>,
        right: impl Iterator<Item = f64>,
    ) -> bool {
        let start = self.samples.len();
        if !self.append(time, left) {
            return false;
        }
        if !self.append(time, right) {
            self.samples.truncate(start);
            return false;
        }
        self.flush_when_due()
    }

    fn append(&mut self, time: f64, row: impl Iterator<Item = f64>) -> bool {
        let start = self.samples.len();
        self.samples.reserve(self.channels.len());
        self.samples.push(time);
        self.samples.extend(row);
        debug_assert_eq!(self.samples.len() - start, self.channels.len());
        let finite = self.samples[start..].iter().all(|value| value.is_finite());
        if !finite {
            self.samples.truncate(start);
        }
        finite
    }

    /// Take back the rows of the last time, which are never written to a file.
    pub(crate) fn withdraw(&mut self, time: f64) {
        while self.last_time() == Some(time) {
            let rows = self.samples.len() / self.channels.len();
            self.samples.truncate((rows - 1) * self.channels.len());
        }
    }

    /// Note that `column` keeps a former value at some stored time.
    pub(crate) fn keep_former(&mut self, column: usize) {
        let kept = self.kept.as_mut().expect("a waveform of the solver");
        if !std::mem::replace(&mut kept[column], true)
            && let Some(stream) = &self.stream
        {
            let mut names = stream.shared.kept.lock().expect("stream lock");
            names.push(self.channels[column].name.clone());
        }
    }

    /// The channels that follow the former recording rule at some stored time,
    /// because the solver does not locate every jump behind them. `None` if this
    /// is unknown, as for a waveform read from a file.
    pub fn kept_channels(&self) -> Option<Vec<&str>> {
        let kept = self.kept.as_ref()?;
        let channels = std::iter::zip(&self.channels, kept);
        Some(
            channels
                .filter_map(|(channel, &kept)| kept.then_some(&channel.name[..]))
                .collect(),
        )
    }

    fn flush_when_due(&mut self) -> bool {
        if let Some(stream) = &mut self.stream
            && (self.samples.len() >= FILE_BATCH_BYTES / size_of::<f64>()
                || stream.shared.flush_requested.load(Ordering::Relaxed))
        {
            return self.flush_stream_safe();
        }
        true
    }

    #[cold]
    #[inline(never)]
    fn flush_stream_safe(&mut self) -> bool {
        let width = self.channels.len();
        let total_rows = self.samples.len() / width;
        // Only flush timestamps strictly earlier than the current last row so that
        // neither a row that a later event of its time replaces nor a half
        // discontinuity pair is ever exposed.
        let safe_rows = if total_rows == 0 {
            0
        } else {
            let last_t = self.samples[(total_rows - 1) * width];
            if total_rows >= 2 && self.samples[(total_rows - 2) * width] == last_t {
                total_rows - 2
            } else {
                total_rows - 1
            }
        };
        let Some(stream) = &mut self.stream else {
            return true;
        };
        if stream.failed {
            stream
                .shared
                .flush_requested
                .store(false, Ordering::Relaxed);
            return false;
        }
        if safe_rows == 0 {
            return true;
        }
        stream
            .shared
            .flush_requested
            .store(false, Ordering::Relaxed);
        let flush_start = crate::solver::thread_cycles();
        let result = (|| -> io::Result<()> {
            if stream.private && stream.file.is_none() {
                stream.start_private(&self.channels)?;
            }
            if stream.file.is_none() {
                // Write the header and initial batch to a sibling temp file, then
                // rename into place so concurrent readers never observe a partial header.
                write_initial_batch(&stream.path, |mut init_file| {
                    write_header(&mut init_file, 0, &self.channels)?;
                    write_rows(
                        &mut init_file,
                        &self.samples[..safe_rows * width],
                        width,
                        &mut stream.buffer,
                    )?;
                    init_file.flush()
                })?;
                let mut file = open_shared_write(&stream.path, false)?;
                file.seek(SeekFrom::End(0))?;
                stream.file = Some(file);
            } else if let Some(file) = &mut stream.file {
                write_rows(
                    file,
                    &self.samples[..safe_rows * width],
                    width,
                    &mut stream.buffer,
                )?;
                file.flush()?;
            }
            self.flushed_rows += safe_rows;
            let written = self.samples[(safe_rows - 1) * width];
            self.samples.drain(..safe_rows * width);
            *stream.shared.written_time.lock().expect("stream lock") = Some(written);
            Ok(())
        })();
        if let Some(elapsed) =
            flush_start.and_then(|start| crate::solver::thread_cycles()?.checked_sub(start))
        {
            stream
                .shared
                .write_cycles
                .fetch_add(elapsed, Ordering::Relaxed);
        }
        if let Err(err) = result {
            stream.failed = true;
            *stream.shared.error.lock().expect("stream lock") = Some(err);
            stream.shared.has_error.store(true, Ordering::Release);
            return false;
        }
        true
    }
}

#[cfg(test)]
fn test_directory(name: &str) -> PathBuf {
    let root = std::env::temp_dir();
    let pid = std::process::id();
    let mut suffix = 0;
    loop {
        let dir = root.join(format!("litzsim-{name}-{pid}-{suffix}"));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => suffix += 1,
            Err(e) => panic!("cannot create {}: {e}", dir.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_tests_leave_existing_directories_alone() {
        let first = test_directory("ownership");
        let second = test_directory("ownership");
        assert_ne!(first, second);
        fs::remove_dir(second).unwrap();
        fs::remove_dir(first).unwrap();
    }

    #[test]
    fn preserves_a_single_boundary_peak_and_its_immediate_neighbors() {
        let mut wave = Waveform::new([Channel {
            name: "probe".into(),
            unit: "V".into(),
        }]);
        for row in 0..512 {
            let value = match row {
                255 => 1.0,
                256 => 23.0,
                257 => 2.0,
                _ => 0.0,
            };
            wave.push(f64::from(row), [value].into_iter());
        }
        let channels = ["probe".to_string()];
        for (from, to) in [(0.0, 512.0), (254.0, 258.0)] {
            let view = wave.view(&channels, from, to, 2).unwrap();
            let series = &view.channels[0];
            assert_eq!(series.minimum, Some(0.0));
            assert_eq!(series.maximum, Some(23.0));
            assert!(
                series
                    .points
                    .windows(2)
                    .all(|points| points[0].row < points[1].row)
            );
            let around_peak: Vec<_> = series
                .points
                .iter()
                .filter(|point| (255..=257).contains(&point.row))
                .map(|point| (point.row, point.t_s, point.value))
                .collect();
            assert_eq!(
                around_peak,
                [(255, 255.0, 1.0), (256, 256.0, 23.0), (257, 257.0, 2.0)]
            );
        }
        let empty = wave.view(&channels, 512.0, 513.0, 2).unwrap();
        assert!(empty.channels[0].points.is_empty());
        assert_eq!(
            (empty.channels[0].minimum, empty.channels[0].maximum),
            (None, None)
        );
        let exact = wave.view(&channels, 256.0, 256.0, 1).unwrap();
        assert_eq!(exact.channels[0].points[0].row, 256);
        let clipped = wave.view(&channels, 256.0, 260.0, 1).unwrap();
        assert!(
            clipped.channels[0]
                .points
                .iter()
                .any(|point| point.row == 257)
        );
        assert!(
            clipped.channels[0]
                .points
                .iter()
                .all(|point| point.row >= 256)
        );
    }

    fn wave(values: impl Fn(usize) -> f64, rows: usize) -> Waveform {
        let mut wave = Waveform::new([Channel {
            name: "probe".into(),
            unit: "V".into(),
        }]);
        for row in 0..rows {
            wave.push(row as f64, [values(row)].into_iter());
        }
        wave
    }

    #[test]
    fn measures_the_lines_joining_original_rows_between_two_cursors() {
        let channels = ["probe".to_string()];
        let close = |a: f64, b: f64| (a - b).abs() < 1e-12;

        // v = t: the mean of t over 2.5..7.5 is 5 and the mean of t^2 is
        // (7.5^3 - 2.5^3) / 3 / 5 = 27.083..., independent of the rows.
        let ramp = wave(|row| row as f64, 11);
        let measured = ramp.measure(&channels, 2.5, 7.5).unwrap();
        // One cycle of the clipped ramp. Absolute time rotates it by half a turn.
        let tone = ramp
            .measure_with_frequency(&channels, 2.5, 7.5, Some(0.2))
            .unwrap();
        let x = tone.channels[0].fundamental.flatten().unwrap();
        assert!(close(x.re, 0.0) && close(x.im, -5.0 / std::f64::consts::PI));
        for hz in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MAX] {
            assert!(
                ramp.measure_with_frequency(&channels, 2.5, 7.5, Some(hz))
                    .is_err()
            );
        }
        let stats = &measured.channels[0];
        assert!(close(stats.average.unwrap(), 5.0));
        assert!(close(stats.rms.unwrap(), (406.25_f64 / 15.0).sqrt()));
        assert_eq!((stats.minimum, stats.maximum), (Some(2.5), Some(7.5)));
        // Cursors report the nearest original rows, the earlier one on a tie.
        assert_eq!((stats.from.row, stats.from.value), (2, 2.0));
        assert_eq!((stats.to.row, stats.to.value), (7, 7.0));
        assert_eq!(
            ramp.measure(&channels, 2.6, 2.6).unwrap().channels[0]
                .from
                .row,
            3
        );

        // Alternating 0, 1 rows join into a triangle wave: mean 1/2, RMS sqrt(1/3).
        let triangle = wave(|row| (row % 2) as f64, 101);
        let stats = &triangle.measure(&channels, 0.0, 100.0).unwrap().channels[0];
        assert!(close(stats.average.unwrap(), 0.5));
        assert!(close(stats.rms.unwrap(), (1.0_f64 / 3.0).sqrt()));

        // A single-row peak inside the interval sets the maximum.
        let peak = wave(|row| if row == 256 { 23.0 } else { 0.0 }, 512);
        let stats = &peak.measure(&channels, 100.5, 400.5).unwrap().channels[0];
        assert_eq!((stats.minimum, stats.maximum), (Some(0.0), Some(23.0)));
        assert!(close(stats.average.unwrap(), 23.0 / 300.0));

        // One cursor time: the interpolated value. Outside the result: no statistics,
        // and the cursors clamp to the first or last row.
        let stats = &ramp.measure(&channels, 4.25, 4.25).unwrap().channels[0];
        assert_eq!((stats.average, stats.rms), (Some(4.25), Some(4.25)));
        let outside = &ramp.measure(&channels, 20.0, 30.0).unwrap().channels[0];
        assert_eq!((outside.average, outside.maximum), (None, None));
        assert_eq!((outside.from.row, outside.to.row), (10, 10));
        let clipped = &ramp.measure(&channels, -10.0, 2.0).unwrap().channels[0];
        assert!(close(clipped.average.unwrap(), 1.0));
        assert_eq!(clipped.from.row, 0);

        // Cursors in either order: the same interval, signed differences.
        let reversed = ramp.measure(&channels, 7.5, 2.5).unwrap();
        let (forward, backward) = (&measured.channels[0], &reversed.channels[0]);
        assert_eq!(
            (backward.average, backward.rms),
            (forward.average, forward.rms)
        );
        assert_eq!((forward.delta, backward.delta), (5.0, -5.0));
        assert_eq!((measured.delta_time, reversed.delta_time), (5.0, -5.0));
        assert_eq!(
            (measured.frequency, reversed.frequency),
            (Some(0.2), Some(0.2))
        );
        assert_eq!(ramp.measure(&channels, 3.0, 3.0).unwrap().frequency, None);
        assert!(ramp.measure(&channels, f64::NAN, 2.0).is_err());
        assert!(ramp.measure(&["missing".into()], 0.0, 1.0).is_err());
        assert!(ramp.measure(&[], 0.0, 1.0).is_err());
    }

    #[test]
    fn measures_phase_and_gain_on_uneven_rows_with_a_dc_jump() {
        use std::f64::consts::{PI, TAU};
        let names = ["in".to_string(), "out".to_string()];
        let mut wave = Waveform::new(names.clone().map(|name| Channel {
            name,
            unit: "V".into(),
        }));
        // Each cycle has its own DC level. Adjacent widths alternate 3:1.
        for cycle in 0..2 {
            for i in 0..=4096 {
                let t = 0.125 + cycle as f64 + (i as f64 + 0.5 * (i % 2) as f64) / 4096.0;
                let bias = 10.0 + cycle as f64 * 20.0;
                wave.push(
                    t,
                    [
                        bias + (TAU * t).sin(),
                        2.0 * (TAU * t - PI / 3.0).sin() - bias,
                    ]
                    .into_iter(),
                );
            }
        }
        let measured = wave
            .measure_with_frequency(&names, 2.125, 0.125, Some(1.0))
            .unwrap();
        // Piecewise linear interpolation error is bounded by max|x''| h²/8.
        for (channel, (re, im)) in measured
            .channels
            .iter()
            .zip([(0.0, -1.0), (-3.0_f64.sqrt(), -1.0)])
        {
            let x = channel.fundamental.flatten().unwrap();
            assert!((x.re - re).hypot(x.im - im) < 4e-6, "{x:?}");
        }
        let ratio = measured.ratio.unwrap();
        assert!((ratio.gain_db.unwrap() - 20.0 * 2.0_f64.log10()).abs() < 4e-5);
        assert!((ratio.phase_deg.unwrap() + 60.0).abs() < 2e-4);
        let opposite = FrequencyRatio::new(
            Fundamental { re: 1.0, im: 0.0 },
            Fundamental { re: -1.0, im: -0.0 },
        );
        assert_eq!(opposite.phase_deg, Some(180.0));
    }

    #[test]
    fn two_rows_at_one_time_are_a_discontinuity() {
        // 0 V until t = 2, then 1 V: rows (2, 0) and (2, 1) are the left and right limits.
        let mut step = Waveform::new([Channel {
            name: "probe".into(),
            unit: "V".into(),
        }]);
        let samples = [
            (0.0, 0.0),
            (1.0, 0.0),
            (2.0, 0.0),
            (2.0, 1.0),
            (3.0, 1.0),
            (4.0, 1.0),
        ];
        for (t, v) in samples {
            if t == 2.0 && v == 1.0 {
                // A later event of the same time replaces both rows.
                step.push(t, [3.0].into_iter());
                step.withdraw(t);
                assert!(step.push_pair(t, [0.0].into_iter(), [v].into_iter()));
            } else {
                step.push(t, [v].into_iter());
            }
        }
        assert_eq!(
            step.rows().map(|row| (row[0], row[1])).collect::<Vec<_>>(),
            samples
        );
        let channels = ["probe".to_string()];
        let measure = |from, to| {
            let mut measured = step.measure(&channels, from, to).unwrap();
            measured.channels.remove(0)
        };
        // Across the edge: half the interval at 1 V; the extremes are both limits.
        let across = measure(1.5, 2.5);
        assert_eq!(across.average, Some(0.5));
        assert!((across.rms.unwrap() - 0.5_f64.sqrt()).abs() < 1e-15);
        assert_eq!((across.minimum, across.maximum), (Some(0.0), Some(1.0)));
        // Ending on the edge takes its left limit, starting there its right limit.
        let before = measure(1.0, 2.0);
        assert_eq!((before.average, before.maximum), (Some(0.0), Some(0.0)));
        let after = measure(2.0, 3.0);
        assert_eq!((after.average, after.minimum), (Some(1.0), Some(1.0)));
        let rounded_start = measure(2.0_f64.next_down(), 3.0);
        assert_eq!(rounded_start.minimum, Some(1.0));
        let rounded_end = measure(1.0, 2.0_f64.next_up());
        assert_eq!(rounded_end.maximum, Some(0.0));
        // Half a cycle of DC distinguishes both limits and must not be detrended.
        let tone = |from, to| {
            step.measure_with_frequency(&channels, from, to, Some(0.5))
                .unwrap()
                .channels[0]
                .fundamental
                .flatten()
                .unwrap()
        };
        assert_eq!(tone(1.0, 2.0).im, 0.0);
        assert!((tone(2.0, 3.0).im + 4.0 / std::f64::consts::PI).abs() < 1e-12);
        let pair = ["probe".into(), "time".into()];
        let request = |from, to| {
            step.measure_with_frequency(&pair, from, to, Some(1.0))
                .unwrap()
        };
        let missing = request(2.0, 4.0).ratio.unwrap();
        assert_eq!(missing.status, "noReference");
        assert_eq!((missing.gain_db, missing.phase_deg), (None, None));
        for (from, to) in [(-0.1, 2.0), (5.0, 3.0), (2.0, 2.0)] {
            let partial = request(from, to);
            assert_eq!(partial.fundamental_reason, Some("incompleteWindow"));
            assert!(partial.channels[0].fundamental.unwrap().is_none());
            assert_eq!(partial.ratio.unwrap().status, "incompleteWindow");
        }
        // Cursors: exactly on the edge read the left row, just after it the right row.
        let on = measure(2.0, 2.0);
        assert_eq!((on.from.row, on.average), (2, Some(0.0)));
        assert_eq!(measure(2.1, 2.1).from.row, 3);
        // The envelope keeps both rows, so the plot draws a vertical edge.
        let view = step.view(&channels, 0.0, 4.0, 4).unwrap();
        let rows: Vec<_> = view.channels[0]
            .points
            .iter()
            .map(|point| point.row)
            .collect();
        assert!(rows.contains(&2) && rows.contains(&3), "{rows:?}");

        for (from, to) in [(2.0_f64.next_up(), 2.5), (1.5, 2.0_f64.next_down())] {
            let view = step.view(&channels, from, to, 4).unwrap();
            assert!(view.channels[0].points.iter().map(|p| p.row).eq([2, 3]));
        }

        // Inside one pixel the minimum is the very first row, not the left limit.
        let compressed = step.view(&channels, 0.0, 4.0, 1).unwrap();
        let rows: Vec<_> = compressed.channels[0]
            .points
            .iter()
            .map(|p| p.row)
            .collect();
        assert_eq!(rows, [0, 2, 3, 5]);

        // Files keep the pair; a third row at one time is refused.
        let dir = test_directory("edge");
        let path = dir.join("edge.litzwave");
        stage(&path, &step).unwrap();
        assert_eq!(read(&path).unwrap().rows().len(), 6);
        fs::remove_file(&path).unwrap();
        let triple = Waveform {
            channels: step.channels().to_vec(),
            samples: vec![0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 2.0],
            kept: None,
            stream: None,
            flushed_rows: 0,
            summaries: None,
        };
        stage(&path, &triple).unwrap();
        assert!(read(&path).is_err());
        fs::remove_file(&path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn summarized_views_match_the_row_sweep_as_published_rows_grow() {
        let dir = test_directory("blocks");
        let path = dir.join("result.pending");
        let channels = ["spike", "ripple"].map(String::from);
        let mut original = Waveform::new(channels.iter().map(|name| Channel {
            name: name.clone(),
            unit: "V".into(),
        }));
        let time = |row: usize| (if row == GROUP_ROWS { row - 1 } else { row }) as f64;
        for row in 0..(8 * GROUP_ROWS + 17) {
            let spike = if row == GROUP_ROWS + BLOCK_ROWS {
                99.0
            } else {
                0.0
            };
            let ripple = [1.0, -0.0, 0.0, -1.0][row % 4];
            original.push(time(row), [spike, ripple].into_iter());
        }
        let mut file = open_shared_write(&path, true).unwrap();
        write_header(&mut file, 0, original.channels()).unwrap();
        let mut scratch = Vec::new();
        write_rows(
            &mut file,
            &original.samples[..3 * (2 * GROUP_ROWS + 7)],
            3,
            &mut scratch,
        )
        .unwrap();
        file.flush().unwrap();
        let end = original.last_time().unwrap();
        let mut index = WaveIndex::default();
        let first = time(GROUP_ROWS - 2);
        let live = published(&mut index, &path, first).unwrap();
        // Independent resident prefix for both cached and row-by-row comparisons.
        let mut indexed = Waveform::new(original.channels()[1..].iter().cloned());
        indexed.summaries = Some(Mutex::default());
        indexed
            .samples
            .extend_from_slice(&original.samples[..3 * (GROUP_ROWS - 1)]);

        fn compare(
            live: &Recording,
            wave: &mut Waveform,
            channels: &[String],
            from: f64,
            to: f64,
            pixels: u32,
        ) {
            let cached =
                serde_json::to_vec(&wave.view(channels, from, to, pixels).unwrap()).unwrap();
            let summaries = wave.summaries.take();
            let swept =
                serde_json::to_vec(&wave.view(channels, from, to, pixels).unwrap()).unwrap();
            wave.summaries = summaries;
            assert_eq!(cached, swept, "view {from}..{to} with {pixels} pixels");
            assert_eq!(
                serde_json::to_vec(&live.view(channels, from, to, pixels).unwrap()).unwrap(),
                swept
            );
        }

        compare(&live, &mut indexed, &channels[..1], 0.0, end, 1);
        assert_eq!(live.last_time(), first);
        drop(live);
        {
            let cache = indexed.summaries.as_mut().unwrap().get_mut().unwrap();
            assert_eq!(
                cache[1].as_ref().unwrap().blocks.len(),
                BLOCKS_PER_GROUP - 1
            );
            assert!(cache[2].is_none());
        }
        let live = published(&mut index, &path, time(GROUP_ROWS)).unwrap();
        indexed
            .samples
            .extend_from_slice(&original.samples[3 * (GROUP_ROWS - 1)..3 * (GROUP_ROWS + 1)]);
        compare(&live, &mut indexed, &channels, 0.0, time(GROUP_ROWS), 1);
        assert_eq!(
            live.view(&channels, 0., end, 1).unwrap().channels[0]
                .points
                .last()
                .unwrap()
                .row,
            GROUP_ROWS
        );
        drop(live);
        assert_eq!(
            indexed.summaries.as_mut().unwrap().get_mut().unwrap()[1]
                .as_ref()
                .unwrap()
                .groups
                .len(),
            1
        );

        write_rows(
            &mut file,
            &original.samples[3 * (2 * GROUP_ROWS + 7)..],
            3,
            &mut scratch,
        )
        .unwrap();
        file.flush().unwrap();
        let live = published(&mut index, &path, end).unwrap();
        indexed
            .samples
            .extend_from_slice(&original.samples[3 * (GROUP_ROWS + 1)..]);
        for (from, to, pixels) in [
            (0.0, end, 1),
            (13.0, end - 3.0, 3),
            (time(GROUP_ROWS - 1), time(GROUP_ROWS + 2 * BLOCK_ROWS), 2),
            (time(GROUP_ROWS), time(GROUP_ROWS), 9),
            (
                time(GROUP_ROWS + BLOCK_ROWS - 2),
                time(GROUP_ROWS + BLOCK_ROWS + 2),
                100,
            ),
            (0.0, 2.0 * GROUP_ROWS as f64, 2),
            (end + 1.0, end + 2.0, 1),
        ] {
            compare(&live, &mut indexed, &channels, from, to, pixels);
        }
        let mut seed = 577u32;
        let mut draw = |limit| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) % limit
        };
        for _ in 0..24 {
            let from = f64::from(draw(end as u32));
            let to = (from + f64::from(draw(end as u32))).min(end);
            compare(&live, &mut indexed, &channels, from, to, 1 + draw(80));
        }
        drop(live);
        // Rewind after indexing the spike. Neither rows nor extrema may survive beyond the bound.
        let live = published(&mut index, &path, first).unwrap();
        original.samples.truncate(3 * (GROUP_ROWS - 1));
        assert_eq!(live.last_time(), first);
        assert_eq!(
            serde_json::to_vec(&live.view(&channels, 0., end, 1).unwrap()).unwrap(),
            serde_json::to_vec(&original.view(&channels, 0., end, 1).unwrap()).unwrap()
        );
        drop(live);
        drop(file);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn summary_reads_rows_time_range_and_signals_without_the_samples() {
        let dir = test_directory("summary");
        let path = dir.join("summary.litzwave");
        let mut ramp = wave(|row| row as f64, 11);
        ramp.push(12.5, [1.0].into_iter());
        stage(&path, &ramp).unwrap();
        let summary = summary(&path).unwrap();
        fs::remove_file(&path).unwrap();
        fs::remove_dir(dir).unwrap();
        assert_eq!(summary.rows, 12);
        assert_eq!(summary.time_range, [0.0, 12.5]);
        assert_eq!(
            summary.channels,
            [Channel {
                name: "probe".into(),
                unit: "V".into()
            }]
        );
    }

    #[test]
    fn streaming_bounds_resident_rows_without_requests_and_branches_at_a_pair() {
        let dir = std::env::temp_dir().join(format!("litzsim-prefix-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let limit = FILE_BATCH_BYTES / size_of::<[f64; 2]>();
        let end = (limit - 1) * 3;
        let (common, error) = stream_private(&dir.join("common"), |_| {
            let mut w = wave(|_| 0., 0);
            for i in 0..end {
                assert!(w.push(i as f64, [i as f64].into_iter()));
                assert!(w.rows().len() < limit);
            }
            // Hit the byte threshold on the provisional right limit.
            assert!(w.push((end - 1) as f64, [-1.].into_iter()));
            assert_eq!(w.rows().len(), 2);
            w
        });
        assert!(error.is_none());
        for value in [5., 9.] {
            let path = dir.join(format!("branch-{value}"));
            let (mut branch, error) = stream_staged(&path, |handle| {
                let mut w = common.branch().unwrap();
                assert_eq!(w.rows().len(), 2);
                let last = (end - 1) as f64;
                w.withdraw(last);
                assert!(w.push_pair(last, [last].into_iter(), [value].into_iter()));
                handle.request_flush();
                assert!(w.push(end as f64, [0.].into_iter()));
                assert_eq!(handle.written_time(), Some((end - 1) as f64));
                assert_eq!(w.rows().len(), 1);
                w
            });
            assert!(error.is_none());
            finish_staged(&path, &mut branch).unwrap();
            assert_eq!(branch.row_count(), end + 2);
            let result = read(&path).unwrap();
            let mut rows = result.rows();
            for i in 0..end {
                assert_eq!(rows.next().unwrap(), &[i as f64, i as f64]);
            }
            assert_eq!(rows.next().unwrap(), &[(end - 1) as f64, value]);
            assert_eq!(rows.next().unwrap(), &[end as f64, 0.]);
            assert!(rows.next().is_none());
            fs::remove_file(path).unwrap();
        }
        drop(common);
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn streaming_queries_require_reopening_only_after_the_first_flush() {
        let dir = test_directory("query");
        let path = dir.join("result.pending");
        let channels = ["probe".to_string()];
        let limit = FILE_BATCH_BYTES / size_of::<[f64; 2]>();
        let end = (limit - 1) as f64;
        let (mut w, error) = stream_staged(&path, |_| {
            let mut w = wave(|i| i as f64, limit - 1);
            let before = end - 1.;
            assert_eq!(
                w.view(&channels, 0., before, 128).unwrap().channels[0].minimum,
                Some(0.)
            );
            assert_eq!(
                w.measure(&channels, 0., before).unwrap().channels[0].average,
                Some(before / 2.)
            );
            assert!(w.push(end, [end].into_iter()));
            assert_eq!(w.rows().len(), 1);
            assert!(w.view(&channels, 0., end, 128).is_err());
            w
        });
        assert!(error.is_none());
        finish_staged(&path, &mut w).unwrap();
        for err in [
            w.view(&channels, 0., end, 128).err().unwrap(),
            w.measure(&channels, 0., end).err().unwrap(),
            w.measure_with_frequency(&channels, 0., end, Some(1. / end))
                .err()
                .unwrap(),
        ] {
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            assert!(err.to_string().contains("waves::read"));
        }
        let full = read(&path).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
        assert_eq!(
            full.view(&channels, 0., end, 128).unwrap().channels[0].points[0].t_s,
            0.
        );
        assert_eq!(
            full.measure(&channels, 0., end).unwrap().channels[0].average,
            Some(end / 2.)
        );
    }

    #[test]
    fn streaming_init_preserves_an_existing_file() {
        let path = std::env::temp_dir().join(format!("litzsim-collision-{}", std::process::id()));
        let init = init_staged_path(&path);
        File::create_new(&init).unwrap().write_all(b"keep").unwrap();

        let (_, error) = stream_staged(&path, |handle| {
            handle.request_flush();
            wave(|i| i as f64, 2);
            assert!(handle.has_error());
            assert_eq!(handle.written_time(), None);
        });
        assert_eq!(error.unwrap().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&init).unwrap(), b"keep");
        fs::remove_file(init).unwrap();
    }

    #[test]
    fn streaming_init_removes_its_file_on_write_error() {
        let path = std::env::temp_dir().join(format!("litzsim-init-failed-{}", std::process::id()));
        let init = init_staged_path(&path);
        let mut write_error = None;
        let error = write_initial_batch(&path, |mut file| {
            file.write_all(b"partial").unwrap();
            drop(file);
            let err = File::open(&init).unwrap().write_all(b"more").unwrap_err();
            write_error = Some(err.kind());
            Err(err)
        })
        .unwrap_err();
        assert_eq!(Some(error.kind()), write_error);
        assert!(!init.try_exists().unwrap());
        assert!(!path.try_exists().unwrap());
    }

    #[test]
    fn streaming_write_error_keeps_the_published_prefix_and_rejects_finish() {
        let dir = test_directory("failed");
        let path = dir.join("result.pending");
        let (mut w, error) = stream_staged(&path, |handle| {
            handle.request_flush();
            let mut w = wave(|i| i as f64, 2);
            assert_eq!(handle.written_time(), Some(0.));
            // Force the next write_all to fail without exhausting the disk.
            w.stream.as_mut().unwrap().file = Some(File::open(&path).unwrap());
            handle.request_flush();
            assert!(!w.push(2., [2.].into_iter()));
            assert!(handle.has_error());
            assert_eq!(handle.written_time(), Some(0.));
            assert_eq!(w.rows().len(), 2);
            w
        });
        assert!(error.is_some());
        assert!(finish_staged(&path, &mut w).is_err());
        finish_staged_until(&path, 0.).unwrap();
        assert_eq!(read(&path).unwrap().rows().len(), 1);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    fn published<'a>(
        index: &'a mut WaveIndex,
        path: &Path,
        limit: f64,
    ) -> io::Result<Recording<'a>> {
        Ok(std::mem::take(index)
            .open_partial(path, limit)?
            .cache_in(index))
    }

    fn published_points(
        index: &mut WaveIndex,
        path: &Path,
        limit: f64,
    ) -> io::Result<Vec<(f64, f64)>> {
        let recording = published(index, path, limit)?;
        let view = recording.view(&["probe".into()], 0., 3., 32)?;
        Ok(view.channels[0]
            .points
            .iter()
            .map(|p| (p.t_s, p.value))
            .collect())
    }

    #[test]
    fn streaming_writer_and_partial_reader_skip_incomplete_rows_and_match_staged_bytes() {
        let dir = test_directory("stream");
        let streamed_path = dir.join("result.pending");
        let staged_path = dir.join("result.staged");

        let (mut wave, stream_err) = stream_staged(&streamed_path, |handle| {
            let mut wave = Waveform::new([Channel {
                name: "probe".into(),
                unit: "V".into(),
            }]);
            let mut index = WaveIndex::default();
            // Flush only timestamps strictly earlier than the last row.
            wave.push(0.0, [0.0].into_iter());
            wave.push(1.0, [1.0].into_iter());
            handle.request_flush();
            // Push a discontinuity at t=2 with a replaced third row; t=1 becomes safe to flush.
            wave.push(2.0, [2.0].into_iter());
            assert_eq!(handle.written_time(), Some(1.0));
            let first = handle.written_time().unwrap();
            assert_eq!(
                published_points(&mut index, &streamed_path, first).unwrap(),
                [(0., 0.), (1., 1.)]
            );
            assert!(read(&streamed_path).is_err());

            // Push temporary and final right limits at t=2; flushing must NOT expose half-pair at t=2.
            wave.push(2.0, [99.0].into_iter());
            assert!(!wave.push(2.0, [f64::NAN].into_iter()));
            assert_eq!(wave.rows().last().unwrap(), &[2.0, 99.0]);
            handle.request_flush();
            wave.withdraw(2.0);
            // A pair is stored as a whole or not at all.
            assert!(!wave.push_pair(2.0, [2.0].into_iter(), [f64::NAN].into_iter()));
            assert_ne!(wave.last_time(), Some(2.0));
            assert!(wave.push_pair(2.0, [2.0].into_iter(), [5.0].into_iter()));
            assert_eq!(handle.written_time(), Some(1.0));

            // Advance to t=3 so both rows of t=2 become immutable and flush together.
            wave.push(3.0, [6.0].into_iter());
            assert_eq!(handle.written_time(), Some(2.0));
            let written = handle.written_time().unwrap();
            assert!(first < written);
            let extended = published_points(&mut index, &streamed_path, written).unwrap();
            let summary = summary_partial_until(&streamed_path, written).unwrap();
            assert_eq!(summary.rows, 4);
            assert_eq!(summary.time_range, [0.0, 2.0]);
            assert_eq!(extended, [(0.0, 0.0), (1.0, 1.0), (2.0, 2.0), (2.0, 5.0)]);

            // Push trailing bytes of a half-written row to a copy and ensure readers ignore them.
            let truncated = dir.join("partial-row.pending");
            let mut bytes = fs::read(&streamed_path).unwrap();
            bytes.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef, 0x01]);
            fs::write(&truncated, &bytes).unwrap();
            let summary = summary_partial_until(&truncated, written).unwrap();
            assert_eq!(summary.rows, 4);
            assert_eq!(summary.time_range, [0., 2.]);
            assert_eq!(
                published_points(&mut index, &truncated, first).unwrap(),
                [(0., 0.), (1., 1.)]
            );
            assert_eq!(
                published_points(&mut index, &truncated, written).unwrap(),
                extended
            );
            assert_eq!(
                published_points(&mut WaveIndex::default(), &truncated, written).unwrap(),
                extended
            );
            wave
        });
        assert!(stream_err.is_none());

        finish_staged(&streamed_path, &mut wave).unwrap();
        let mut expected = Waveform::new(wave.channels()[1..].iter().cloned());
        for (t, v) in [(0., 0.), (1., 1.), (2., 2.), (2., 5.), (3., 6.)] {
            expected.push(t, [v].into_iter());
        }
        stage(&staged_path, &expected).unwrap();
        assert_eq!(
            fs::read(&streamed_path).unwrap(),
            fs::read(&staged_path).unwrap()
        );
        let final_wave = read(&streamed_path).unwrap();
        assert_eq!(final_wave.rows().len(), 5);
        fs::remove_file(streamed_path).unwrap();
        fs::remove_file(staged_path).unwrap();
        fs::remove_file(dir.join("partial-row.pending")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn write_rows_and_bounded_partial_reads_never_split_discontinuity_pairs() {
        // 1. Writer chunk alignment: 27 columns (216 B/row -> 303-row nominal chunk).
        // Put a discontinuity pair right across row 302 and row 303 (the chunk boundary).
        let width = 27;
        let mut samples = Vec::new();
        let mut row_time = 0.0;
        for row in 0..320 {
            let t = if row == 303 {
                row_time
            } else {
                row_time = row as f64;
                row_time
            };
            samples.push(t);
            for col in 1..width {
                samples.push((row * width + col) as f64);
            }
        }
        struct ChunkRecorder {
            writes: Vec<Vec<u8>>,
        }
        impl Write for ChunkRecorder {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.writes.push(buf.to_vec());
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut recorder = ChunkRecorder { writes: Vec::new() };
        let mut scratch = Vec::new();
        write_rows(&mut recorder, &samples, width, &mut scratch).unwrap();
        assert!(recorder.writes.len() >= 2);
        let row_bytes = width * 8;
        let mut offset_rows = 0;
        for chunk in &recorder.writes {
            assert_eq!(chunk.len() % row_bytes, 0);
            let count = chunk.len() / row_bytes;
            let end_row = offset_rows + count;
            if end_row < 320 {
                let last_t = samples[(end_row - 1) * width];
                let next_t = samples[end_row * width];
                assert_ne!(
                    last_t,
                    next_t,
                    "write chunk split a discontinuity pair between rows {} and {} at t={last_t}",
                    end_row - 1,
                    end_row
                );
            }
            offset_rows = end_row;
        }
        assert_eq!(offset_rows, 320);

        // 2. Reader bound: a file whose tail stops between the left and right limits of a
        // discontinuity (plus partial trailing bytes) must expose only up to `writtenTime`.
        let dir = test_directory("pair-bound");
        let path = dir.join("result.pending");
        let channels = vec![
            Channel {
                name: "time".into(),
                unit: "s".into(),
            },
            Channel {
                name: "probe".into(),
                unit: "V".into(),
            },
        ];
        let mut file = open_shared_write(&path, true).unwrap();
        write_header(&mut file, 0, &channels).unwrap();
        // Complete flush through t=1.0 (including pair at t=1.0), plus ONLY left limit at t=2.0.
        let initial_rows = [0.0, 0.0, 1.0, 10.0, 1.0, 20.0, 2.0, 30.0];
        write_rows(&mut file, &initial_rows, 2, &mut scratch).unwrap();
        file.write_all(&[0xaa, 0xbb, 0xcc, 0xdd, 0xee]).unwrap();
        file.flush().unwrap();

        let bounded = published_points(&mut WaveIndex::default(), &path, 1.).unwrap();
        assert_eq!(bounded, [(0., 0.), (1., 10.), (1., 20.)]);
        let summary = summary_partial_until(&path, 1.0).unwrap();
        assert_eq!(summary.rows, 3);
        assert_eq!(summary.time_range, [0.0, 1.0]);

        let stopped = dir.join("stopped.litzwave");
        fs::copy(&path, &stopped).unwrap();
        finish_staged_until(&stopped, 1.0).unwrap();
        assert_eq!(super::summary(&stopped).unwrap().rows, 3);
        assert_eq!(read(&stopped).unwrap().samples, initial_rows[..6]);
        assert_eq!(
            fs::metadata(&stopped).unwrap().len() + 16 + 5,
            fs::metadata(&path).unwrap().len()
        );

        let mut index = WaveIndex::default();
        assert_eq!(published_points(&mut index, &path, 0.).unwrap(), [(0., 0.)]);
        assert_eq!(published_points(&mut index, &path, 1.).unwrap(), bounded);

        // A failed extension consumes the index. The previous publication must still be readable.
        let prefix_len = fs::metadata(&stopped).unwrap().len();
        file.set_len(prefix_len).unwrap();
        file.seek(SeekFrom::End(0)).unwrap();
        write_rows(&mut file, &[2.0, 30.0, 2.0, f64::NAN], 2, &mut scratch).unwrap();
        file.flush().unwrap();
        assert_eq!(
            published_points(&mut index, &path, 2.).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(published_points(&mut index, &path, 1.).unwrap(), bounded);

        // Once the right limit at t=2.0 is flushed and writtenTime advances to 2.0, both rows appear.
        drop(file);
        let mut complete_file = open_shared_write(&path, false).unwrap();
        complete_file.set_len(0).unwrap();
        write_header(&mut complete_file, 0, &channels).unwrap();
        let next_rows = [0.0, 0.0, 1.0, 10.0, 1.0, 20.0, 2.0, 30.0, 2.0, 40.0];
        write_rows(&mut complete_file, &next_rows, 2, &mut scratch).unwrap();
        complete_file.flush().unwrap();

        assert_eq!(
            published_points(&mut index, &path, 2.).unwrap(),
            [
                (0.0, 0.0),
                (1.0, 10.0),
                (1.0, 20.0),
                (2.0, 30.0),
                (2.0, 40.0)
            ]
        );
        let summary2 = summary_partial_until(&path, 2.0).unwrap();
        assert_eq!(summary2.rows, 5);
        assert_eq!(summary2.time_range, [0.0, 2.0]);
        complete_file.set_len(prefix_len).unwrap();
        assert_eq!(published_points(&mut index, &path, 2.).unwrap(), bounded);
        drop(complete_file);
        fs::remove_file(path).unwrap();
        fs::remove_file(stopped).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

/// Publish a complete result at a new path. An existing file is preserved.
pub fn write(path: &Path, wave: &Waveform) -> io::Result<()> {
    let staged = StagedFile::write(path, |file| encode(file, wave))?;
    fs::hard_link(&staged.0, path)
}

/// Write to a private staging path whose owner will publish or remove it.
pub fn stage(path: &Path, wave: &Waveform) -> io::Result<()> {
    let mut file = open_shared_write(path, true)?;
    encode(&mut file, wave)?;
    file.sync_all()
}

/// Finalize a staged waveform file. If rows were already streamed to `path`,
/// appends the remaining rows, writes the final row count in the header, and
/// syncs the file; otherwise writes the complete file at once. Private streams
/// publish by hard link only after sync, preserving any existing destination.
pub fn finish_staged(path: &Path, wave: &mut Waveform) -> io::Result<()> {
    let Some(mut stream) = wave.stream.take() else {
        return stage(path, wave);
    };
    if stream.failed {
        let err = stream
            .shared
            .error
            .lock()
            .expect("stream lock")
            .take()
            .unwrap_or_else(|| io::Error::other("waveform stream failed"));
        return Err(err);
    }
    let Some(mut file) = stream.file.take() else {
        return if stream.private {
            write(path, wave)
        } else {
            stage(path, wave)
        };
    };
    let width = wave.channels.len();
    let total_rows = wave.row_count();
    write_rows(&mut file, &wave.samples, width, &mut stream.buffer)?;
    file.seek(SeekFrom::Start(MAGIC.len() as u64))?;
    file.write_all(&(total_rows as u64).to_le_bytes())?;
    file.flush()?;
    file.sync_all()?;
    if let Some(temporary) = &stream.temporary {
        fs::hard_link(&temporary.0, path)?;
    }
    Ok(())
}

/// Seal the published prefix after the writer exits. The published time is
/// always at the end of a complete timestamp group, including both limits.
pub fn finish_staged_until(path: &Path, written_time: f64) -> io::Result<()> {
    let mut file = open_shared_write(path, false)?;
    let mut reader = open_shared_read(path)?;
    let file_size = reader.metadata()?.len();
    let PartialHeader {
        rows,
        header_size,
        channels,
    } = read_header_partial(&mut reader, file_size)?;
    let row_size = channels.len() as u64 * 8;
    let rows = bounded_row_count(&mut reader, header_size, rows, row_size, written_time)?;
    let end = header_size + rows * row_size;
    reader.seek(SeekFrom::Start(end - row_size))?;
    if f64::from_le_bytes(read_bytes(&mut reader)?) != written_time {
        return Err(invalid("waveform is missing its published last timestamp"));
    }
    drop(reader);
    file.set_len(end)?;
    file.seek(SeekFrom::Start(MAGIC.len() as u64))?;
    file.write_all(&rows.to_le_bytes())?;
    file.sync_all()
}

fn write_initial_batch(path: &Path, write: impl FnOnce(File) -> io::Result<()>) -> io::Result<()> {
    let init_path = init_staged_path(path);
    let file = open_shared_write(&init_path, true)?;
    write(file)
        .and_then(|()| fs::rename(&init_path, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&init_path);
        })
}

fn init_staged_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".init");
    PathBuf::from(name)
}

fn open_shared_read(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
        options.share_mode(0x1 | 0x2 | 0x4);
    }
    options.open(path)
}

fn open_shared_write(path: &Path, create_new: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true);
    if create_new {
        options.create_new(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Allow concurrent readers and supervisor rename/cleanup while writing.
        options.share_mode(0x1 | 0x2 | 0x4);
    }
    options.open(path)
}

fn write_header(out: &mut impl Write, rows: u64, channels: &[Channel]) -> io::Result<()> {
    let encoded = serde_json::to_vec(channels)?;
    let length = u32::try_from(encoded.len()).map_err(|_| invalid("channel header too large"))?;
    let mut header = Vec::with_capacity(HEADER_SIZE as usize + encoded.len());
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&rows.to_le_bytes());
    header.extend_from_slice(&length.to_le_bytes());
    header.extend_from_slice(&encoded);
    out.write_all(&header)
}

fn write_rows(
    out: &mut impl Write,
    samples: &[f64],
    width: usize,
    buffer: &mut Vec<u8>,
) -> io::Result<()> {
    write_row_batches(out, samples, width, WRITE_BUFFER_TARGET, buffer)
}

fn write_row_batches(
    out: &mut impl Write,
    samples: &[f64],
    width: usize,
    batch_bytes: usize,
    _buffer: &mut Vec<u8>,
) -> io::Result<()> {
    let row_bytes = width * 8;
    let total_rows = samples.len() / width;
    let chunk_rows = (batch_bytes / row_bytes).max(1);
    let mut start = 0;
    while start < total_rows {
        let mut end = (start + chunk_rows).min(total_rows);
        // Never split a same-time discontinuity pair across two write_all calls.
        if end < total_rows && samples[(end - 1) * width] == samples[end * width] {
            end += 1;
        }
        let chunk = &samples[start * width..end * width];
        #[cfg(target_endian = "little")]
        {
            // SAFETY: The initialized f64 slice has no padding and already has
            // the on-disk byte order. A byte view needs no extra alignment and
            // lives only as long as the shared sample borrow.
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    chunk.as_ptr().cast::<u8>(),
                    std::mem::size_of_val(chunk),
                )
            };
            out.write_all(bytes)?;
        }
        #[cfg(target_endian = "big")]
        {
            _buffer.resize(chunk.len() * 8, 0);
            for (dst, &sample) in _buffer.chunks_exact_mut(8).zip(chunk) {
                dst.copy_from_slice(&sample.to_le_bytes());
            }
            out.write_all(_buffer)?;
        }
        start = end;
    }
    Ok(())
}

fn encode(file: &mut File, wave: &Waveform) -> io::Result<()> {
    wave.require_resident_prefix()?;
    let rows = wave.rows().len() as u64;
    write_header(file, rows, wave.channels())?;
    let mut buffer = Vec::new();
    write_row_batches(
        file,
        &wave.samples,
        wave.channels().len(),
        FILE_BATCH_BYTES,
        &mut buffer,
    )?;
    file.flush()
}

struct Header {
    rows: u64,
    channels: Vec<Channel>,
}

struct PartialHeader {
    rows: u64,
    header_size: u64,
    channels: Vec<Channel>,
}

/// Check the signature, sizes and time channel, leaving `input` at the first sample.
fn read_header(input: &mut impl Read, file_size: u64) -> io::Result<Header> {
    if &read_bytes::<8>(input)? != MAGIC {
        return Err(invalid("invalid waveform signature"));
    }
    let rows = u64::from_le_bytes(read_bytes(input)?);
    let length = u32::from_le_bytes(read_bytes(input)?) as u64;
    let data_size = file_size
        .checked_sub(HEADER_SIZE + length)
        .filter(|size| rows > 0 && *size / 8 >= rows)
        .ok_or_else(|| invalid("invalid waveform length"))?;
    let channels: Vec<Channel> = serde_json::from_reader(input.take(length))?;
    if !channels
        .first()
        .is_some_and(|time| time.name == "time" && time.unit == "s")
    {
        return Err(invalid("invalid time channel"));
    }
    rows.checked_mul(channels.len() as u64)
        .filter(|count| count.checked_mul(8) == Some(data_size))
        .ok_or_else(|| invalid("invalid waveform row size"))?;
    Ok(Header { rows, channels })
}

/// Check the signature and channel header of a streaming or finalized waveform,
/// flooring the available data to complete rows so a partial trailing row is never read.
fn read_header_partial(input: &mut impl Read, file_size: u64) -> io::Result<PartialHeader> {
    if &read_bytes::<8>(input)? != MAGIC {
        return Err(invalid("invalid waveform signature"));
    }
    let declared_rows = u64::from_le_bytes(read_bytes(input)?);
    let length = u32::from_le_bytes(read_bytes(input)?) as u64;
    let header_size = HEADER_SIZE
        .checked_add(length)
        .ok_or_else(|| invalid("invalid waveform length"))?;
    let data_size = file_size
        .checked_sub(header_size)
        .ok_or_else(|| invalid("invalid waveform length"))?;
    let channels: Vec<Channel> = serde_json::from_reader(input.take(length))?;
    if !channels
        .first()
        .is_some_and(|time| time.name == "time" && time.unit == "s")
    {
        return Err(invalid("invalid time channel"));
    }
    let row_size = (channels.len() as u64)
        .checked_mul(8)
        .ok_or_else(|| invalid("invalid waveform row size"))?;
    let complete_rows = data_size / row_size;
    let rows = if declared_rows > 0 {
        complete_rows.min(declared_rows)
    } else {
        complete_rows
    };
    if rows == 0 {
        return Err(invalid("waveform has no complete rows"));
    }
    Ok(PartialHeader {
        rows,
        header_size,
        channels,
    })
}

fn read_values(
    added: &mut [f64],
    read: impl FnOnce(&mut [u8]) -> io::Result<()>,
) -> io::Result<()> {
    #[cfg(target_endian = "little")]
    {
        // SAFETY: The destination is initialized and exclusively borrowed.
        // u8 is less strictly aligned than f64, all bit patterns are valid
        // f64, and on little-endian hosts the file has native byte order.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                added.as_mut_ptr().cast::<u8>(),
                std::mem::size_of_val(added),
            )
        };
        read(bytes)?;
    }
    #[cfg(target_endian = "big")]
    {
        let mut buffer = vec![0u8; std::mem::size_of_val(added)];
        let bytes = &mut buffer[..];
        read(bytes)?;
        for (value, cell) in added.iter_mut().zip(bytes.chunks_exact(8)) {
            *value = f64::from_le_bytes(cell.try_into().unwrap());
        }
    }
    Ok(())
}

fn read_rows_into(
    input: &mut impl Read,
    samples: &mut Vec<f64>,
    width: usize,
    row_count: u64,
    mut last: (f64, bool),
) -> io::Result<(f64, bool)> {
    let total_values = usize::try_from(
        row_count
            .checked_mul(width as u64)
            .ok_or_else(|| invalid("waveform too large to read into memory"))?,
    )
    .map_err(|_| invalid("waveform too large to read into memory"))?;
    samples
        .try_reserve_exact(total_values)
        .map_err(|_| invalid("waveform too large to read into memory"))?;
    let row_bytes = width * 8;
    let chunk_rows = (FILE_BATCH_BYTES / row_bytes).max(1);
    let mut remaining = row_count as usize;
    while remaining > 0 {
        let batch = remaining.min(chunk_rows);
        let start = samples.len();
        samples.resize(start + batch * width, 0.0);
        last = read_batch(input, &mut samples[start..], width, last)?;
        remaining -= batch;
    }
    Ok(last)
}

fn read_batch(
    input: &mut impl Read,
    added: &mut [f64],
    width: usize,
    mut last: (f64, bool),
) -> io::Result<(f64, bool)> {
    read_values(added, |bytes| input.read_exact(bytes))?;
    for row in added.chunks_exact(width) {
        let time = row[0];
        if !time.is_finite() {
            return Err(invalid("non-finite waveform value"));
        }
        // Two rows at the same time are the left and right limits of a discontinuity.
        let repeated = time == last.0;
        if time < last.0 || (repeated && last.1) {
            return Err(invalid(
                "waveform time must increase, with at most two rows at one time",
            ));
        }
        last = (time, repeated);
        if row[1..].iter().any(|value| !value.is_finite()) {
            return Err(invalid("non-finite waveform value"));
        }
    }
    Ok(last)
}

/// Read all original rows. Signal values remain in their stored order.
pub fn read(path: &Path) -> io::Result<Waveform> {
    let file = open_shared_read(path)?;
    let file_size = file.metadata()?.len();
    let mut input = BufReader::new(file);
    let Header { rows, channels } = read_header(&mut input, file_size)?;
    let mut samples = Vec::new();
    read_rows_into(
        &mut input,
        &mut samples,
        channels.len(),
        rows,
        (f64::NEG_INFINITY, false),
    )?;
    Ok(Waveform {
        channels,
        samples,
        kept: None,
        stream: None,
        flushed_rows: 0,
        summaries: Some(Mutex::default()),
    })
}

/// Count complete rows in `file` whose timestamp is `<= max_time`.
/// Assumes row timestamps are non-decreasing and uses an O(1) check on the last
/// row before falling back to binary search.
fn bounded_row_count(
    file: &mut File,
    header_size: u64,
    complete_rows: u64,
    row_size: u64,
    max_time: f64,
) -> io::Result<u64> {
    if !max_time.is_finite() {
        return Err(invalid("invalid written time bound"));
    }
    let read_time = |file: &mut File, row: u64| -> io::Result<f64> {
        file.seek(SeekFrom::Start(header_size + row * row_size))?;
        let t = f64::from_le_bytes(read_bytes(file)?);
        if !t.is_finite() {
            return Err(invalid("non-finite waveform value"));
        }
        Ok(t)
    };
    if read_time(file, complete_rows - 1)? <= max_time {
        return Ok(complete_rows);
    }
    let (mut low, mut high) = (0_u64, complete_rows);
    while low < high {
        let mid = low + (high - low) / 2;
        if read_time(file, mid)? <= max_time {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    if low == 0 {
        return Err(invalid("waveform has no rows within written time"));
    }
    Ok(low)
}

/// Rows, time range and signals of a result, read from its header and first and last rows only.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub rows: u64,
    pub time_range: [f64; 2],
    pub channels: Vec<Channel>,
}

pub fn summary(path: &Path) -> io::Result<Summary> {
    let mut file = open_shared_read(path)?;
    let file_size = file.metadata()?.len();
    let mut input = BufReader::new(&mut file);
    let Header { rows, mut channels } = read_header(&mut input, file_size)?;
    let first = f64::from_le_bytes(read_bytes(&mut input)?);
    drop(input);
    let row_size = channels.len() as u64 * 8;
    // The last row ends the file.
    file.seek(SeekFrom::Start(file_size - row_size))?;
    let last = f64::from_le_bytes(read_bytes(&mut file)?);
    channels.remove(0);
    Ok(Summary {
        rows,
        time_range: [first, last],
        channels,
    })
}

/// Rows, time range and signals of complete rows up to and including `max_time`
/// in a streaming (or finalized) waveform file.
pub fn summary_partial_until(path: &Path, max_time: f64) -> io::Result<Summary> {
    let mut file = open_shared_read(path)?;
    let file_size = file.metadata()?.len();
    let mut input = BufReader::new(&mut file);
    let PartialHeader {
        rows,
        header_size,
        mut channels,
    } = read_header_partial(&mut input, file_size)?;
    let first = f64::from_le_bytes(read_bytes(&mut input)?);
    drop(input);
    let row_size = channels.len() as u64 * 8;
    let rows = bounded_row_count(&mut file, header_size, rows, row_size, max_time)?;
    let last_offset = header_size + (rows - 1) * row_size;
    file.seek(SeekFrom::Start(last_offset))?;
    let last = f64::from_le_bytes(read_bytes(&mut file)?);
    if !first.is_finite() || !last.is_finite() || last < first {
        return Err(invalid("invalid waveform time range"));
    }
    channels.remove(0);
    Ok(Summary {
        rows,
        time_range: [first, last],
        channels,
    })
}

fn read_bytes<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View<'a> {
    pub time_range: [f64; 2],
    pub channels: Vec<Series<'a>>,
}

#[derive(Serialize)]
pub struct Series<'a> {
    pub name: &'a str,
    pub unit: &'a str,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub points: Vec<Point>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measurement<'a> {
    pub time_range: [f64; 2],
    /// `to - from`; negative when the second cursor is earlier.
    #[serde(rename = "deltaTime_s")]
    pub delta_time: f64,
    /// `1 / |to - from|`, null when the cursors coincide.
    #[serde(rename = "frequency_Hz")]
    pub frequency: Option<f64>,
    #[serde(
        rename = "fundamentalFrequency_Hz",
        skip_serializing_if = "Option::is_none"
    )]
    pub fundamental_frequency: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fundamental_reason: Option<&'static str>,
    /// Second channel divided by the first, for a two-channel frequency request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<FrequencyRatio>,
    pub channels: Vec<Statistics<'a>>,
}

/// Cursor rows and interval statistics; the statistics are null when the
/// interval lies outside the result.
#[derive(Serialize)]
pub struct Statistics<'a> {
    pub name: &'a str,
    pub unit: &'a str,
    pub from: Point,
    pub to: Point,
    /// `to.value - from.value`.
    pub delta: f64,
    pub average: Option<f64>,
    pub rms: Option<f64>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    /// Omitted unless requested, null for an incomplete window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fundamental: Option<Option<Fundamental>>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Fundamental {
    pub re: f64,
    pub im: f64,
}

#[derive(Debug, Serialize)]
pub struct FrequencyRatio {
    #[serde(rename = "gain_dB")]
    pub gain_db: Option<f64>,
    pub phase_deg: Option<f64>,
    pub status: &'static str,
}

impl FrequencyRatio {
    fn unavailable(status: &'static str) -> Self {
        Self {
            gain_db: None,
            phase_deg: None,
            status,
        }
    }

    pub fn new(reference: Fundamental, response: Fundamental) -> Self {
        let input = reference.re.hypot(reference.im);
        let output = response.re.hypot(response.im);
        if input == 0.0 {
            return Self::unavailable("noReference");
        }
        if output == 0.0 {
            return Self::unavailable("noResponse");
        }
        let phase =
            (response.im.atan2(response.re) - reference.im.atan2(reference.re)).to_degrees();
        let phase = if phase <= -180.0 {
            phase + 360.0
        } else if phase > 180.0 {
            phase - 360.0
        } else {
            phase
        };
        Self {
            gain_db: Some(20.0 * (output.log10() - input.log10())),
            phase_deg: Some(phase),
            status: "completed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Point {
    pub row: usize,
    pub t_s: f64,
    pub value: f64,
}

const BLOCK_ROWS: usize = 64;
const BLOCKS_PER_GROUP: usize = 16;
const GROUP_ROWS: usize = BLOCK_ROWS * BLOCKS_PER_GROUP;
// Keep the per-channel vector overhead small relative to short waveforms.
const SUMMARY_MIN_ROWS: usize = 4 * BLOCK_ROWS;

#[derive(Clone, Copy, Debug)]
struct Extremes {
    low: (usize, f64),
    high: (usize, f64),
}

impl Extremes {
    fn at(row: usize, value: f64) -> Self {
        Self {
            low: (row, value),
            high: (row, value),
        }
    }

    fn merge(&mut self, later: Self) {
        // Strict comparisons keep the earliest row on a tie, as in the
        // original sweep (including equal values with different zero signs).
        if later.low.1 < self.low.1 {
            self.low = later.low;
        }
        if later.high.1 > self.high.1 {
            self.high = later.high;
        }
    }
}

#[derive(Debug, Default)]
struct ChannelSummary {
    blocks: Vec<Extremes>,
    groups: Vec<Extremes>,
}

impl ChannelSummary {
    fn extend_groups(&mut self) {
        let total_groups = self.blocks.len() / BLOCKS_PER_GROUP;
        self.groups.reserve_exact(total_groups - self.groups.len());
        for group in self.groups.len()..total_groups {
            let start = group * BLOCKS_PER_GROUP;
            let mut extremes = self.blocks[start];
            for &block in &self.blocks[start + 1..start + BLOCKS_PER_GROUP] {
                extremes.merge(block);
            }
            self.groups.push(extremes);
        }
    }
}

/// Exact weights for a straight segment, common to all requested channels.
/// Around its midpoint the mean multiplies sinc(z), and the half-difference
/// multiplies i * sinc'(z), where z is half the phase swept by the segment.
pub(crate) struct FourierWeights {
    cos: f64,
    sin: f64,
    sinc: f64,
    derivative: f64,
}

impl FourierWeights {
    pub(crate) fn basis(hz: f64, start: f64, h: f64) -> [[f64; 2]; 2] {
        let w = Self::new(hz, start, h);
        let (x, y) = (w.sinc * w.cos, w.sinc * w.sin);
        let (dx, dy) = (w.derivative * w.cos, w.derivative * w.sin);
        [[x + dy, y - dx], [x - dy, y + dx]]
    }

    pub(crate) fn segment(hz: f64, start: f64, h: f64, a: f64, b: f64) -> [f64; 2] {
        let w = Self::new(hz, start, h);
        let real = (a + b) * w.sinc;
        let imag = (b - a) * w.derivative;
        [real * w.cos - imag * w.sin, real * w.sin + imag * w.cos]
    }
    fn new(hz: f64, start: f64, h: f64) -> Self {
        use std::f64::consts::{PI, TAU};
        let z = PI * hz * h;
        let (sin, cos) = (-TAU * hz * (start + h / 2.0)).sin_cos();
        // Avoid cancellation in (cos(z) - sinc(z)) / z for short segments.
        let (sinc, derivative) = if z.abs() < 1e-3 {
            let z2 = z * z;
            (
                1.0 - z2 / 6.0 + z2 * z2 / 120.0,
                z * (z2 / 30.0 - 1.0 / 3.0),
            )
        } else {
            let (s, c) = z.sin_cos();
            (s / z, (c - s / z) / z)
        };
        Self {
            cos: h * cos,
            sin: h * sin,
            sinc,
            derivative,
        }
    }
}

fn interpolate(a: (f64, f64), b: (f64, f64), time: f64) -> f64 {
    a.1 + (b.1 - a.1) * (time - a.0) / (b.0 - a.0)
}

#[derive(Clone)]
struct Interval {
    previous: f64,
    area: f64,
    square: f64,
    minimum: f64,
    maximum: f64,
    integral: Fundamental,
}

impl Interval {
    fn new(first: f64) -> Self {
        Self {
            previous: first,
            area: 0.0,
            square: 0.0,
            minimum: first,
            maximum: first,
            integral: Fundamental::default(),
        }
    }

    fn add(&mut self, h: f64, value: f64, weights: Option<&FourierWeights>) {
        let (a, b) = (self.previous, value);
        if let Some(w) = weights {
            let real = (a + b) * w.sinc;
            let imag = (b - a) * w.derivative;
            self.integral.re += real * w.cos - imag * w.sin;
            self.integral.im += real * w.sin + imag * w.cos;
        }
        self.area += h * (a + b) / 2.0;
        self.square += h * (a * a + a * b + b * b) / 3.0;
        self.minimum = self.minimum.min(b);
        self.maximum = self.maximum.max(b);
        self.previous = b;
    }

    fn fundamental(&self, width: f64) -> Fundamental {
        let re = self.integral.re / width;
        let im = self.integral.im / width;
        // Discard roundoff from cancellation (e.g. DC over whole cycles).
        let scale = self.minimum.abs().max(self.maximum.abs());
        if re.hypot(im) <= 32.0 * f64::EPSILON * scale {
            Fundamental::default()
        } else {
            Fundamental { re, im }
        }
    }
}

impl Waveform {
    fn extend_summaries(&self, cache: &mut Vec<Option<ChannelSummary>>, columns: &[usize]) {
        // A partial file's trailing incomplete block stays raw until it fills.
        let total_blocks = self.rows().len() / BLOCK_ROWS;
        cache.resize_with(self.channels.len(), || None);
        let mut pending = Vec::new();
        for &column in columns {
            let summary = cache[column].get_or_insert_with(ChannelSummary::default);
            let start = summary.blocks.len();
            if start < total_blocks {
                summary.blocks.reserve_exact(total_blocks - start);
                pending.push((start, column));
            }
        }
        pending.sort_unstable();
        let Some(&(first, _)) = pending.first() else {
            return;
        };
        let mut extremes = vec![Extremes::at(0, 0.0); pending.len()];
        let stride = self.channels.len();
        let mut active = 0;
        for block in first..total_blocks {
            // Start each channel at its own cached boundary.
            active += pending[active..].partition_point(|&(start, _)| start <= block);
            let start = block * BLOCK_ROWS;
            let (first, rest) =
                self.samples[start * stride..(start + BLOCK_ROWS) * stride].split_at(stride);
            let columns = &pending[..active];
            for (extreme, &(_, column)) in extremes.iter_mut().zip(columns) {
                *extreme = Extremes::at(start, first[column]);
            }
            for (offset, row) in rest.chunks_exact(stride).enumerate() {
                for (extreme, &(_, column)) in extremes.iter_mut().zip(columns) {
                    extreme.merge(Extremes::at(start + 1 + offset, row[column]));
                }
            }
            for (&extreme, &(_, column)) in extremes.iter().zip(columns) {
                cache[column].as_mut().unwrap().blocks.push(extreme);
            }
        }
        for (_, column) in pending {
            cache[column].as_mut().unwrap().extend_groups();
        }
    }

    pub fn view(
        &self,
        channels: &[String],
        from: f64,
        to: f64,
        pixels: u32,
    ) -> io::Result<View<'_>> {
        self.require_resident_prefix()?;
        Query::resident(self).view(channels, from, to, pixels)
    }

    /// Values at two cursor times, in either order, their differences and
    /// statistics of the interval between them.
    ///
    /// Each cursor reports the original row nearest to its time (the earlier
    /// row on a tie). The statistics treat the signal as the straight lines
    /// joining original rows, as the plot draws it, over the part of
    /// `from..=to` covered by the result: the time average, RMS, minimum and
    /// maximum, with interpolated values at both ends of the interval.
    pub fn measure(&self, channels: &[String], from: f64, to: f64) -> io::Result<Measurement<'_>> {
        self.measure_with_frequency(channels, from, to, None)
    }

    /// Optionally integrate 2/T * x(t) * exp(-i 2π f t) over the full window.
    /// The caller chooses a whole number of cycles to reject DC.
    pub fn measure_with_frequency(
        &self,
        channels: &[String],
        from: f64,
        to: f64,
        frequency_hz: Option<f64>,
    ) -> io::Result<Measurement<'_>> {
        self.require_resident_prefix()?;
        Query::resident(self).measure_with_frequency(channels, from, to, frequency_hz)
    }

    fn row(&self, row: usize) -> &[f64] {
        let width = self.channels.len();
        &self.samples[row * width..][..width]
    }
}

// Inclusive window boundaries use the same clock as the recorder.
fn before(a: f64, b: f64) -> bool {
    a < b && !crate::same_clock_time(a, b)
}

impl<'a> Query<'a, '_> {
    fn view(
        mut self,
        channels: &[String],
        from: f64,
        to: f64,
        pixels: u32,
    ) -> io::Result<View<'a>> {
        let width = to - from;
        if !width.is_finite() || width < 0.0 || pixels == 0 || channels.is_empty() {
            return Err(invalid(
                "Expected a finite time range, positive pixels and channels",
            ));
        }
        let start = self.time_bound(|t| before(t, from))?;
        let end = self.time_bound(|t| !before(to, t))?;
        let columns = self.columns(channels)?;
        let memory = self.memory();
        let mut cached = memory
            .and_then(|wave| wave.summaries.as_ref())
            .filter(|_| start < end && self.count >= SUMMARY_MIN_ROWS)
            .map(|cache| cache.lock().unwrap());
        let summaries = cached.as_mut().map(|cache| {
            memory.unwrap().extend_summaries(cache, &columns);
            cache.as_slice()
        });
        let mut series: Vec<_> = columns
            .iter()
            .map(|&column| Series {
                name: &self.channels[column].name,
                unit: &self.channels[column].unit,
                minimum: None,
                maximum: None,
                points: Vec::new(),
            })
            .collect();

        let pixel_width = width / f64::from(pixels);
        let edge = |pixel| from + f64::from(pixel) * pixel_width;
        let bucket = |t| {
            // Compare against actual split times so rounding a normalized
            // fraction cannot move a sample on an edge into an earlier bucket.
            let (mut first, mut last) = (0, pixels - 1);
            while first < last {
                let middle = first + (last - first) / 2 + 1;
                if t < edge(middle) {
                    last = middle - 1;
                } else {
                    first = middle;
                }
            }
            first
        };
        let mut peaks = self
            .view_window(end - start, pixels)
            .then(|| Vec::with_capacity(2 * columns.len()));
        let mut begin = start;
        let mut next_edge = f64::NEG_INFINITY;
        let mut extremes = vec![Extremes::at(start, 0.0); columns.len()];
        let mut row = start;
        while row < end {
            let block = self.block(row, end);
            let time = match block {
                Some(block) => block[0].low.1,
                None => self.row(row)?[0],
            };
            if time >= next_edge {
                if row > begin {
                    self.emit(start..end, &columns, &extremes, &mut series, peaks.as_mut())?;
                }
                begin = row;
                let next = bucket(time) + 1;
                next_edge = if next < pixels {
                    edge(next)
                } else {
                    f64::INFINITY
                };
                for (&column, extremes) in columns.iter().zip(&mut extremes) {
                    *extremes = match block {
                        Some(b) if b[0].high.1 < next_edge => b[column],
                        _ => Extremes::at(row, self.row(row)?[column]),
                    };
                }
            }
            if let Some(block) = block
                && block[0].high.1 < next_edge
            {
                for (&column, extremes) in columns.iter().zip(&mut extremes) {
                    extremes.merge(block[column]);
                }
                row += self.block_rows();
                continue;
            }
            // Timestamps are nondecreasing. The last row suffices to check
            // that the entire aligned block stays in this pixel bucket.
            if let Some(summaries) = summaries
                && row.is_multiple_of(BLOCK_ROWS)
            {
                let fits =
                    |size| end - row >= size && memory.unwrap().row(row + size - 1)[0] < next_edge;
                let size = if row.is_multiple_of(GROUP_ROWS) && fits(GROUP_ROWS) {
                    GROUP_ROWS
                } else if fits(BLOCK_ROWS) {
                    BLOCK_ROWS
                } else {
                    0
                };
                if size != 0 {
                    for (&column, extremes) in columns.iter().zip(&mut extremes) {
                        let summary = summaries[column].as_ref().unwrap();
                        let block = if size == GROUP_ROWS {
                            summary.groups[row / GROUP_ROWS]
                        } else {
                            summary.blocks[row / BLOCK_ROWS]
                        };
                        extremes.merge(block);
                    }
                    row += size;
                    continue;
                }
            }
            let values = self.row(row)?;
            for (&column, extremes) in columns.iter().zip(&mut extremes) {
                extremes.merge(Extremes::at(row, values[column]));
            }
            row += 1;
        }
        if begin < end {
            self.emit(start..end, &columns, &extremes, &mut series, peaks.as_mut())?;
            for (&column, series) in columns.iter().zip(&mut series) {
                self.push_point(series, end - 1, column)?;
            }
        }
        Ok(View {
            time_range: [from, to],
            channels: series,
        })
    }

    fn measure_with_frequency(
        mut self,
        channels: &[String],
        from: f64,
        to: f64,
        frequency_hz: Option<f64>,
    ) -> io::Result<Measurement<'a>> {
        if !from.is_finite() || !to.is_finite() || channels.is_empty() {
            return Err(invalid("Expected finite cursor times and channels"));
        }
        if frequency_hz.is_some_and(|hz| hz <= 0.0 || !hz.is_finite()) {
            return Err(invalid("Expected a positive finite frequency in Hz"));
        }
        let last = self.count - 1;
        let (from_row, to_row) = (self.nearest(from)?, self.nearest(to)?);
        // A rounded endpoint must not put the other side of a jump inside
        // the interval. Keep the requested cursor times in the response.
        let endpoint = |time, sample| {
            if crate::same_clock_time(time, sample) {
                sample
            } else {
                time
            }
        };
        let start = endpoint(from, self.row(from_row)?[0]);
        let end = endpoint(to, self.row(to_row)?[0]);
        let (low, high) = (
            start.min(end).max(self.row(0)?[0]),
            start.max(end).min(self.row(last)?[0]),
        );
        let columns = self.columns(channels)?;
        let full = low < high && low == start.min(end) && high == start.max(end);
        let hz = frequency_hz.filter(|_| full);
        let width = high - low;
        let intervals = (low <= high)
            .then(|| self.intervals(&columns, low, high, hz))
            .transpose()?;
        let channels_ref = self.channels;
        let a = self.row(from_row)?.to_vec();
        let b = self.row(to_row)?;

        let channels: Vec<_> = columns
            .into_iter()
            .enumerate()
            .map(|(slot, column)| {
                let point = |row, values: &[f64]| Point {
                    row,
                    t_s: values[0],
                    value: values[column],
                };
                let interval = intervals.as_ref().map(|stats| &stats[slot]);
                let (from, to) = (point(from_row, &a), point(to_row, b));
                Statistics {
                    name: &channels_ref[column].name,
                    unit: &channels_ref[column].unit,
                    delta: to.value - from.value,
                    from,
                    to,
                    average: interval.map(|s| {
                        if width == 0.0 {
                            s.previous
                        } else {
                            s.area / width
                        }
                    }),
                    rms: interval.map(|s| {
                        if width == 0.0 {
                            s.previous.abs()
                        } else {
                            (s.square / width).max(0.0).sqrt()
                        }
                    }),
                    minimum: interval.map(|s| s.minimum),
                    maximum: interval.map(|s| s.maximum),
                    fundamental: frequency_hz
                        .map(|_| hz.zip(interval).map(|(_, s)| s.fundamental(width))),
                }
            })
            .collect();
        if hz.is_some()
            && channels
                .iter()
                .filter_map(|c| c.fundamental.flatten())
                .any(|x| !x.re.hypot(x.im).is_finite())
        {
            return Err(invalid("Frequency component exceeds numeric range"));
        }
        let delta_time = to - from;
        let ratio = match channels.as_slice() {
            [input, output] if frequency_hz.is_some() => Some(
                match (input.fundamental.flatten(), output.fundamental.flatten()) {
                    (Some(a), Some(b)) => FrequencyRatio::new(a, b),
                    _ => FrequencyRatio::unavailable("incompleteWindow"),
                },
            ),
            _ => None,
        };
        Ok(Measurement {
            time_range: [from, to],
            delta_time,
            frequency: (delta_time != 0.0).then(|| 1.0 / delta_time.abs()),
            fundamental_frequency: frequency_hz,
            fundamental_reason: (frequency_hz.is_some() && !full).then_some("incompleteWindow"),
            ratio,
            channels,
        })
    }

    fn columns(&self, names: &[String]) -> io::Result<Vec<usize>> {
        let mut columns = Vec::with_capacity(names.len());
        for name in names {
            let column = self
                .channels
                .iter()
                .position(|ch| &ch.name == name)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, UnknownChannel(name.clone()))
                })?;
            if columns.contains(&column) {
                return Err(invalid("Duplicate waveform channel"));
            }
            columns.push(column);
        }
        Ok(columns)
    }

    fn nearest(&mut self, time: f64) -> io::Result<usize> {
        let after = self.time_bound(|t| t < time)?;
        if after == 0 {
            return Ok(0);
        }
        if after == self.count {
            return Ok(after - 1);
        }
        let before = after - 1;
        Ok(
            if time - self.row(before)?[0] <= self.row(after)?[0] - time {
                before
            } else {
                after
            },
        )
    }

    /// The value on the line between the original rows around `time`, inside
    /// the result. At a discontinuity (two rows at `time`) `after` picks the
    /// right limit and otherwise the left limit.
    fn value_at(&mut self, column: usize, time: f64, after: bool) -> io::Result<f64> {
        let next = if after {
            self.time_bound(|t| t <= time)?
        } else {
            self.time_bound(|t| t < time)?
        };
        if next == self.count {
            return Ok(self.row(next - 1)?[column]);
        }
        if next == 0 || self.row(next)?[0] == time {
            return Ok(self.row(next)?[column]);
        }
        let a = self.row(next - 1)?;
        let a = (a[0], a[column]);
        let b = self.row(next)?;
        Ok(interpolate(a, (b[0], b[column]), time))
    }

    /// Average, RMS, minimum and maximum of the joined rows over `low..=high`.
    /// The interval starts with the right limit and ends with the left limit
    /// of a discontinuity; its two rows add no area. A zero-width interval at
    /// a discontinuity takes the left limit, as the cursor rows do.
    fn intervals(
        &mut self,
        columns: &[usize],
        low: f64,
        high: f64,
        hz: Option<f64>,
    ) -> io::Result<Vec<Interval>> {
        if hz.is_none()
            && let Some(full) = self.full(low, high)
        {
            return Ok(columns.iter().map(|&c| full[c].clone()).collect());
        }
        let mut intervals: Vec<_> = columns
            .iter()
            .map(|&column| self.value_at(column, low, low < high).map(Interval::new))
            .collect::<io::Result<_>>()?;
        if low == high {
            return Ok(intervals);
        }
        let start = self.time_bound(|t| t <= low)?;
        let end = self.time_bound(|t| t < high)?;
        let mut previous = low;
        self.window(FILE_BATCH_BYTES);
        for index in start..end {
            let row = self.row(index)?;
            let h = row[0] - previous;
            let weights = hz.map(|f| FourierWeights::new(f, previous, h));
            for (interval, &column) in intervals.iter_mut().zip(columns) {
                interval.add(h, row[column], weights.as_ref());
            }
            previous = row[0];
        }
        self.window(0);
        let h = high - previous;
        let weights = hz.map(|f| FourierWeights::new(f, previous, h));
        for (interval, &column) in intervals.iter_mut().zip(columns) {
            interval.add(h, self.value_at(column, high, false)?, weights.as_ref());
        }
        Ok(intervals)
    }

    fn time_bound(&mut self, before: impl Fn(f64) -> bool) -> io::Result<usize> {
        let (mut low, mut high) = self.search_range(&before);
        while low < high {
            let mid = low + (high - low) / 2;
            if before(self.row(mid)?[0]) {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        Ok(low)
    }

    fn emit(
        &mut self,
        visible: Range<usize>,
        columns: &[usize],
        extremes: &[Extremes],
        series: &mut [Series<'_>],
        mut peaks: Option<&mut Vec<(usize, usize)>>,
    ) -> io::Result<()> {
        for (slot, ((&column, extremes), series)) in columns
            .iter()
            .zip(extremes)
            .zip(series.iter_mut())
            .enumerate()
        {
            let Extremes {
                low: (low, minimum),
                high: (high, maximum),
            } = *extremes;
            series.minimum = Some(series.minimum.map_or(minimum, |old| old.min(minimum)));
            series.maximum = Some(series.maximum.map_or(maximum, |old| old.max(maximum)));
            if series.points.is_empty() {
                self.push_point(series, visible.start, column)?;
            }
            // A flat or single-row bucket selects the same original row twice.
            for row in [low.min(high), low.max(high)] {
                if let Some(pending) = &mut peaks {
                    pending.push((row, slot));
                } else {
                    self.emit_peak(&visible, series, row, column)?;
                }
                if low == high {
                    break;
                }
            }
        }
        if let Some(pending) = peaks {
            // Interleave channels in file order. Within each series the two
            // extrema still arrive in the original order, including ties.
            pending.sort_unstable();
            for (i, &(row, slot)) in pending.iter().enumerate() {
                self.prefetch_peaks(&pending[i..])?;
                self.emit_peak(&visible, &mut series[slot], row, columns[slot])?;
            }
            pending.clear();
        }
        Ok(())
    }

    fn emit_peak(
        &mut self,
        visible: &Range<usize>,
        series: &mut Series<'_>,
        row: usize,
        column: usize,
    ) -> io::Result<()> {
        // Include the immediate neighbors of a sharp peak, even when
        // one of the neighbors belongs to a different pixel bucket.
        // Two rows at one time are both sides of a discontinuity; a
        // peak there is judged against the rows around the pair.
        let rows = self.count;
        let time = self.row(row)?[0];
        let start = if row > 0 && self.row(row - 1)?[0] == time {
            row - 1
        } else {
            row
        };
        let end = if row + 1 < rows && self.row(row + 1)?[0] == time {
            row + 1
        } else {
            row
        };
        if start > 0 && end + 1 < rows {
            let before = self.row(start - 1)?[column];
            let value = self.row(row)?[column];
            let after = self.row(end + 1)?[column];
            let level = self.row(start)?[column] == self.row(end)?[column];
            if level && ((value > before && value > after) || (value < before && value < after)) {
                let first = (start - 1).max(visible.start);
                let last = (end + 1).min(visible.end - 1);
                for sample in first..=last {
                    self.push_point(series, sample, column)?;
                }
                return Ok(());
            }
        }
        self.push_point(series, row, column)
    }

    fn push_point(&mut self, series: &mut Series<'_>, row: usize, column: usize) -> io::Result<()> {
        // Keep the other side of a selected step, even if it tied an earlier
        // extremum. Equal timestamps always belong to the same visible bucket.
        let values = self.row(row)?;
        let (time, value) = (values[0], values[column]);
        let count = self.count;
        let mut other_limit = |i| -> io::Result<bool> {
            let other = self.row(i)?;
            Ok(time == other[0] && value != other[column])
        };
        let first = row - usize::from(row > 0 && other_limit(row - 1)?);
        let last = row + usize::from(row + 1 < count && other_limit(row + 1)?);
        for row in first..=last {
            if series.points.last().is_some_and(|point| point.row >= row) {
                continue;
            }
            let values = self.row(row)?;
            series.points.push(Point {
                row,
                t_s: values[0],
                value: values[column],
            });
        }
        Ok(())
    }
}

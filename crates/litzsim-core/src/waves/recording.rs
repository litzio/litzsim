use super::*;

const INDEX_BYTES: usize = 96 * 1024 * 1024;

#[derive(PartialEq)]
struct Stamp {
    length: u64,
    modified: Option<std::time::SystemTime>,
}

/// One recording per cache. Check the stamp on the same handle used for reads.
/// No handle survives between requests. Blocks include the time column, so a
/// whole block can be located and merged without reading any original rows.
#[derive(Default)]
pub struct WaveIndex {
    path: PathBuf,
    stamp: Option<Stamp>,
    channels: Vec<Channel>,
    offset: u64,
    rows: usize,
    first: f64,
    last: (f64, bool),
    block_rows: usize,
    blocks: Vec<Extremes>,
    full: Vec<Interval>,
}

impl WaveIndex {
    pub fn open(&mut self, path: &Path) -> io::Result<Recording<'_>> {
        self.load(path, INDEX_BYTES)
    }

    /// Batch workers validate the recording but do not need a display index.
    pub fn for_measurement(&mut self, path: &Path) -> io::Result<Recording<'_>> {
        self.load(path, 0)
    }

    fn load(&mut self, path: &Path, budget: usize) -> io::Result<Recording<'_>> {
        let mut file = open_shared_read(path)?;
        let metadata = file.metadata()?;
        let stamp = Stamp {
            length: metadata.len(),
            modified: metadata.modified().ok(),
        };
        if self.path != path || self.stamp.as_ref() != Some(&stamp) {
            *self = Self::default();
            let mut input = BufReader::new(&mut file);
            let Header { rows, channels } = read_header(&mut input, stamp.length)?;
            let offset = stamp.length - rows * channels.len() as u64 * 8;
            self.extend(&mut file, channels, offset, rows, true, budget)?;
            self.path = path.into();
            self.stamp = Some(stamp);
        }
        Ok(Recording { index: self, file })
    }

    /// Take the previous index out of the cache while extending it. On failure
    /// the caller can recover the run without keeping a partially updated index.
    pub fn open_partial(self, path: &Path, limit: f64) -> io::Result<Published> {
        self.partial(path, limit, INDEX_BYTES)
    }

    fn partial(mut self, path: &Path, limit: f64, budget: usize) -> io::Result<Published> {
        let mut file = open_shared_read(path)?;
        let size = file.metadata()?.len();
        let PartialHeader {
            rows,
            channels,
            header_size,
        } = read_header_partial(&mut BufReader::new(&mut file), size)?;
        let rows = bounded_row_count(
            &mut file,
            header_size,
            rows,
            channels.len() as u64 * 8,
            limit,
        )?;
        if self.path != path || self.stamp.is_some() {
            self = Self::default();
        }
        self.extend(&mut file, channels, header_size, rows, false, budget)?;
        self.path = path.into();
        Ok(Published { index: self, file })
    }

    fn prepare_blocks(&mut self, rows: usize, max_blocks: usize) {
        let width = self.channels.len();
        // Merge adjacent blocks in place as a live recording grows.
        while rows.div_ceil(self.block_rows) > max_blocks {
            self.block_rows *= 2;
            for i in 0..self.rows.div_ceil(self.block_rows) {
                for col in 0..width {
                    let src = 2 * i * width + col;
                    let mut pair = self.blocks[src];
                    if let Some(&next) = self.blocks.get(src + width) {
                        pair.merge(next)
                    }
                    self.blocks[i * width + col] = pair;
                }
            }
            self.blocks
                .truncate(self.rows.div_ceil(self.block_rows) * width);
        }
        let total = rows.div_ceil(self.block_rows) * width;
        if total > self.blocks.capacity() {
            let capacity = total.max((self.blocks.capacity() * 2).min(max_blocks * width));
            self.blocks.reserve_exact(capacity - self.blocks.len());
        }
    }

    fn extend(
        &mut self,
        file: &mut File,
        channels: Vec<Channel>,
        offset: u64,
        rows: u64,
        complete: bool,
        budget: usize,
    ) -> io::Result<()> {
        let rows =
            usize::try_from(rows).map_err(|_| invalid("waveform too large to read into memory"))?;
        let width = channels.len();
        if self.channels != channels || self.offset != offset || rows < self.rows {
            *self = Self {
                channels,
                offset,
                last: (f64::NEG_INFINITY, false),
                block_rows: BLOCK_ROWS / 2,
                ..Self::default()
            };
        }
        if self.rows == rows {
            return Ok(());
        }
        let stride = width * 8;
        file.seek(SeekFrom::Start(offset + (self.rows * stride) as u64))?;
        let batch = (FILE_BATCH_BYTES / stride).max(1);
        let stats_bytes = size_of::<Interval>() * width;
        let precompute = complete && rows >= 8 * batch && budget >= stats_bytes;
        let available = if precompute {
            budget - stats_bytes
        } else {
            budget
        };
        let max_blocks = available / size_of::<Extremes>() / width;
        if max_blocks > 0 {
            self.prepare_blocks(rows, max_blocks);
        }
        let block_rows = self.block_rows;
        let blocks = &mut self.blocks;
        let mut next = self.rows;
        let mut summarize = |samples: &[f64]| {
            if max_blocks == 0 {
                return;
            }
            // A batch can start or end inside a block.
            let mut rest = samples;
            while !rest.is_empty() {
                let offset = next % block_rows;
                let count = (block_rows - offset).min(rest.len() / width);
                let (part, tail) = rest.split_at(count * width);
                if offset == 0 {
                    blocks.extend(part[..width].iter().map(|&v| Extremes::at(next, v)));
                }
                let start = blocks.len() - width;
                let skip = usize::from(offset == 0);
                let block = &mut blocks[start..];
                if stride >= 4 * 1024 {
                    // Avoid jumping a page or more per sample on wide rows.
                    for (i, row) in part.chunks_exact(width).enumerate().skip(skip) {
                        for (extreme, &v) in block.iter_mut().zip(row) {
                            extreme.merge(Extremes::at(next + i, v));
                        }
                    }
                } else {
                    // Keep one column's extrema local, still in row order.
                    for (column, extreme) in block.iter_mut().enumerate() {
                        let mut bounds = *extreme;
                        for (i, &v) in part[column..].iter().step_by(width).enumerate().skip(skip) {
                            bounds.merge(Extremes::at(next + i, v));
                        }
                        *extreme = bounds;
                    }
                }
                next += count;
                rest = tail;
            }
        };
        let mut read = |samples: &mut Vec<f64>| -> io::Result<bool> {
            if self.rows == rows {
                return Ok(false);
            }
            let n = (rows - self.rows).min(batch);
            // Retain initialized values between batches. read_exact overwrites
            // the whole slice before validation, including a shorter last batch.
            let len = n * width;
            samples
                .try_reserve_exact(len.saturating_sub(samples.len()))
                .map_err(|_| invalid("waveform too large to read into memory"))?;
            samples.resize(len, 0.);
            self.last = read_batch(file, samples, width, self.last)?;
            if self.rows == 0 {
                self.first = samples[0];
            }
            self.rows += n;
            Ok(true)
        };
        if !precompute {
            let mut samples = Vec::new();
            while read(&mut samples)? {
                summarize(&samples);
            }
            return Ok(());
        }

        // Pipeline validation, block extrema and whole-record statistics. Reuse
        // four buffers. Each stage observes rows in exactly their original order.
        std::thread::scope(|scope| {
            let (input, raw) = std::sync::mpsc::channel::<Vec<f64>>();
            let (output, ready) = std::sync::mpsc::channel::<Vec<f64>>();
            let (recycle, free) = std::sync::mpsc::channel();
            for _ in 0..4 {
                recycle.send(Vec::new()).unwrap();
            }
            scope.spawn(move || {
                for samples in raw {
                    summarize(&samples);
                    if output.send(samples).is_err() {
                        break;
                    }
                }
            });
            let full = &mut self.full;
            full.reserve_exact(width);
            scope.spawn(move || {
                let mut previous = Vec::new();
                let mut i = 0;
                for samples in ready {
                    let mut batch = samples.chunks_exact(width);
                    while let Some(row) = batch.next() {
                        if i == 0 || (full.is_empty() && row[0] == previous[0]) {
                            previous.clear();
                            previous.extend_from_slice(row);
                        } else {
                            if full.is_empty() {
                                // Same right limit and interpolation as value_at(low, true).
                                full.extend(previous.iter().zip(row).map(|(&a, &b)| {
                                    Interval::new(interpolate(
                                        (previous[0], a),
                                        (row[0], b),
                                        previous[0],
                                    ))
                                }));
                            }
                            let h = row[0] - previous[0];
                            // Use each accumulator twice before writing it back.
                            // Leave the final row separate for the left-limit check.
                            if i + 2 < rows
                                && let Some(second) = batch.next()
                            {
                                let h2 = second[0] - row[0];
                                for ((stat, &a), &b) in full.iter_mut().zip(row).zip(second) {
                                    stat.add(h, a, None);
                                    stat.add(h2, b, None);
                                }
                                previous[0] = second[0];
                                i += 1;
                            } else {
                                // Stop at the left limit of the final timestamp.
                                if i + 1 < rows || h != 0. {
                                    for (stat, &value) in full.iter_mut().zip(row) {
                                        stat.add(h, value, None)
                                    }
                                }
                                previous[0] = row[0];
                            }
                        }
                        i += 1;
                    }
                    let _ = recycle.send(samples);
                }
            });
            // Drop the input before joining, also on a read failure.
            let mut pump = move || -> io::Result<()> {
                while let Ok(mut samples) = free.recv() {
                    if !read(&mut samples)? {
                        break;
                    }
                    input.send(samples).unwrap();
                }
                Ok(())
            };
            pump()
        })
    }
}

/// The staged file may be renamed before the query. Keep using the same handle.
pub struct Published {
    index: WaveIndex,
    file: File,
}

impl Published {
    pub fn cache_in(self, index: &mut WaveIndex) -> Recording<'_> {
        *index = self.index;
        Recording {
            index,
            file: self.file,
        }
    }
}

/// A snapshot of the validated prefix, with one open handle for the request.
pub struct Recording<'a> {
    index: &'a WaveIndex,
    file: File,
}

impl<'a> Recording<'a> {
    pub fn channels(&self) -> &'a [Channel] {
        &self.index.channels
    }
    pub fn first_time(&self) -> f64 {
        self.index.first
    }
    pub fn last_time(&self) -> f64 {
        self.index.last.0
    }

    /// Whether both measurement cursors lie within the recorded times.
    pub fn covers_interval(&self, from: f64, to: f64) -> bool {
        !super::before(from.min(to), self.first_time())
            && !super::before(self.last_time(), from.max(to))
    }

    fn query(&self) -> Query<'a, '_> {
        Query {
            channels: self.channels(),
            count: self.index.rows,
            source: Source::File(self, ReadWindows::default()),
        }
    }

    pub fn view(
        &self,
        channels: &[String],
        from: f64,
        to: f64,
        pixels: u32,
    ) -> io::Result<View<'a>> {
        let query = self.query();
        query.view(channels, from, to, pixels)
    }

    pub fn measure_with_frequency(
        &self,
        channels: &[String],
        from: f64,
        to: f64,
        hz: Option<f64>,
    ) -> io::Result<Measurement<'a>> {
        self.query().measure_with_frequency(channels, from, to, hz)
    }

    pub fn has_sparse_interval(&self, start: f64, end: f64, hz: f64) -> io::Result<bool> {
        let mut q = self.query();
        let mut i = q.time_bound(|t| t <= start)?.max(1);
        q.window(FILE_BATCH_BYTES);
        let mut a = q.row(i - 1)?[0];
        while i < q.count && a < end {
            let b = q.row(i)?[0];
            if (b - a) * hz >= 0.5 {
                return Ok(true);
            }
            a = b;
            i += 1;
        }
        Ok(false)
    }
}

#[derive(Default)]
struct Window {
    start: usize,
    end: usize,
    samples: Vec<f64>,
}

impl Window {
    fn contains(&self, row: usize) -> bool {
        self.start <= row && row < self.end
    }

    fn fill(&mut self, recording: &Recording<'_>, start: usize, rows: usize) -> io::Result<()> {
        let width = recording.channels().len();
        self.start = start;
        self.end = start + rows.min(recording.index.rows - start);
        let len = (self.end - start) * width;
        if len > self.samples.capacity() {
            self.samples.reserve_exact(len - self.samples.len());
        }
        self.samples.resize(len, 0.);
        let offset = recording.index.offset + (start * width * 8) as u64;
        read_values(&mut self.samples, |bytes| {
            read_at(&recording.file, offset, bytes)
        })
    }
}

// A tied timestamp and the opposite limit of an adjacent step can
// extend a peak lookup by three rows on either side.
const PEAK_RADIUS_ROWS: usize = 3;
const PEAK_WINDOW_ROWS: usize = 2 * PEAK_RADIUS_ROWS + 1;

#[derive(Default)]
struct ReadWindows {
    main: Window,
    neighbor: Window,
    scan_rows: usize,
    keep_previous: bool,
}

enum Source<'a> {
    Memory(&'a Waveform),
    File(&'a Recording<'a>, ReadWindows),
}

pub(super) struct Query<'a, 'b> {
    pub(super) channels: &'a [Channel],
    pub(super) count: usize,
    source: Source<'b>,
}

impl<'a, 'b> Query<'a, 'b> {
    pub(super) fn resident(wave: &'a Waveform) -> Self
    where
        'a: 'b,
    {
        Self {
            channels: wave.channels(),
            count: wave.rows().len(),
            source: Source::Memory(wave),
        }
    }

    pub(super) fn memory(&self) -> Option<&'b Waveform> {
        match self.source {
            Source::Memory(wave) => Some(wave),
            _ => None,
        }
    }

    pub(super) fn full(&self, low: f64, high: f64) -> Option<&[Interval]> {
        let Source::File(r, ..) = &self.source else {
            return None;
        };
        (r.first_time() == low && r.last_time() == high && !r.index.full.is_empty())
            .then_some(&r.index.full)
    }
    pub(super) fn window(&mut self, bytes: usize) {
        if let Source::File(_, w) = &mut self.source {
            w.main = Window::default();
            w.scan_rows = if bytes == 0 {
                0
            } else {
                (bytes / (8 * self.channels.len())).max(1)
            };
        }
    }

    // Only sparse views need to gather extrema across channels. At high
    // zoom the sequential scan already brings the peaks into memory.
    pub(super) fn view_window(&mut self, rows: usize, pixels: u32) -> bool {
        let Source::File(r, w) = &mut self.source else {
            return false;
        };
        let n = r.index.block_rows;
        let sparse = rows / pixels as usize > 2 * n;
        let stride = 8 * self.channels.len();
        const SCAN_WINDOW_BYTES: usize = 128 * 1024;
        let bytes = if sparse {
            (n + 2 * PEAK_RADIUS_ROWS)
                .saturating_mul(stride)
                .min(FILE_BATCH_BYTES)
        } else {
            SCAN_WINDOW_BYTES
        };
        // Two interchangeable buffers share the existing batch budget.
        // Keep the original single scan window for exceptionally wide rows
        // or blocks. The peak order takes at most four rows of storage.
        w.main = Window::default();
        w.scan_rows = (bytes / stride).max(1);
        let fits_two_windows = bytes <= FILE_BATCH_BYTES / 2;
        w.keep_previous = fits_two_windows && w.scan_rows >= PEAK_WINDOW_ROWS;
        sparse && w.keep_previous
    }

    pub(super) fn prefetch_peaks(&mut self, peaks: &[(usize, usize)]) -> io::Result<()> {
        let Source::File(r, w) = &mut self.source else {
            return Ok(());
        };
        let first = peaks[0].0;
        if first >= w.main.start || w.neighbor.contains(first) {
            return Ok(());
        }
        // Bound both the gap we read through and the total span,
        // independent of pixel width.
        const MAX_GAP_BYTES: usize = 4 * 1024;
        const MAX_SPAN_BYTES: usize = 32 * 1024;
        let stride = self.channels.len() * 8;
        let mut last = first;
        for &(row, _) in &peaks[1..] {
            if row >= w.main.start
                || row - last > PEAK_WINDOW_ROWS + MAX_GAP_BYTES / stride
                || row - first + PEAK_WINDOW_ROWS > MAX_SPAN_BYTES / stride
            {
                break;
            }
            last = row;
        }
        w.neighbor.fill(
            r,
            first.saturating_sub(PEAK_RADIUS_ROWS),
            last - first + PEAK_WINDOW_ROWS,
        )
    }

    pub(super) fn search_range(&self, before: &impl Fn(f64) -> bool) -> (usize, usize) {
        if let Source::File(r, ..) = self.source
            && !r.index.blocks.is_empty()
        {
            let index = r.index;
            let width = self.channels.len();
            let mut low = 0;
            let mut high = index.blocks.len() / width;
            while low < high {
                let mid = (low + high) / 2;
                if before(index.blocks[mid * width].high.1) {
                    low = mid + 1
                } else {
                    high = mid
                }
            }
            let start = (low * index.block_rows).min(self.count);
            return (start, (start + index.block_rows).min(self.count));
        }
        (0, self.count)
    }

    pub(super) fn block_rows(&self) -> usize {
        match self.source {
            Source::File(r, ..) => r.index.block_rows,
            _ => 0,
        }
    }

    pub(super) fn block(&self, row: usize, end: usize) -> Option<&'b [Extremes]> {
        let Source::File(r, ..) = self.source else {
            return None;
        };
        let n = r.index.block_rows;
        if !row.is_multiple_of(n) || end - row < n {
            return None;
        }
        let start = row / n * self.channels.len();
        r.index.blocks.get(start..start + self.channels.len())
    }

    pub(super) fn row(&mut self, row: usize) -> io::Result<&[f64]> {
        let (recording, w) = match &mut self.source {
            Source::Memory(wave) => return Ok(wave.row(row)),
            Source::File(r, w) => (r, w),
        };
        let width = self.channels.len();
        let window = if row < w.main.start {
            if !w.neighbor.contains(row) {
                w.neighbor.fill(
                    recording,
                    row.saturating_sub(PEAK_RADIUS_ROWS),
                    PEAK_WINDOW_ROWS,
                )?;
            }
            &w.neighbor
        } else {
            if row >= w.main.end {
                // The next pixel may still need peaks from the previous
                // boundary. Reuse its storage without copying sample data.
                if w.keep_previous {
                    std::mem::swap(&mut w.main, &mut w.neighbor);
                }
                let n = if w.scan_rows == 0 {
                    PEAK_WINDOW_ROWS
                } else {
                    w.scan_rows
                };
                let start = row.saturating_sub(PEAK_RADIUS_ROWS.min(n / 2));
                w.main.fill(recording, start, n)?;
            }
            &w.main
        };
        Ok(&window.samples[(row - window.start) * width..][..width])
    }
}

#[cfg(windows)]
fn read_at(file: &File, mut offset: u64, mut bytes: &mut [u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !bytes.is_empty() {
        let n = file.seek_read(bytes, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        bytes = &mut bytes[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn read_at(file: &File, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.read_exact_at(bytes, offset)
}

#[cfg(not(any(unix, windows)))]
fn read_at(mut file: &File, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_file_queries_match_original_rows_across_batches_and_discontinuities() {
        let names = ["a", "b"].map(String::from);
        let mut wave = Waveform::new(names.iter().map(|name| Channel {
            name: name.clone(),
            unit: "V".into(),
        }));
        let batch = FILE_BATCH_BYTES / 24;
        let rows = 8 * batch + 1;
        for i in 0..rows {
            let twin = i == 1 || i == batch || i == rows - 1 || i == BLOCK_ROWS;
            let time = (i - usize::from(twin)) as f64 * 1e-7;
            let v = if twin { 1234. } else { (i % 151) as f64 };
            wave.push(time, [v, (time * 1e4).sin()].into_iter());
        }
        let dir = std::env::temp_dir().join(format!("litzsim-file-query-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wave");
        stage(&path, &wave).unwrap();
        let end = wave.last_time().unwrap();
        let jump = wave.row(batch)[0];
        let mut index = WaveIndex::default();
        let file = index.open(&path).unwrap();
        assert_eq!(file.index.full.len(), 3);
        for (a, b) in [
            (0., end),
            (0., 0.),
            (jump, jump),
            (jump - 1.1e-5, jump + 1.7e-5),
            (jump, end),
            (end + 1., end + 2.),
        ] {
            let view = serde_json::to_vec(&file.view(&names, a, b, 73).unwrap()).unwrap();
            assert_eq!(
                view,
                serde_json::to_vec(&wave.view(&names, a, b, 73).unwrap()).unwrap()
            );
            for hz in [None, Some(123.)] {
                let measured =
                    serde_json::to_vec(&file.measure_with_frequency(&names, b, a, hz).unwrap())
                        .unwrap();
                assert_eq!(
                    measured,
                    serde_json::to_vec(&wave.measure_with_frequency(&names, b, a, hz).unwrap())
                        .unwrap()
                );
            }
        }
        // Reverse the channel order and straddle the sparse/scan threshold.
        // Both paths must emit the same peaks as a direct row sweep.
        let reversed = [names[1].clone(), names[0].clone()];
        for pixels in [800, 8192] {
            assert_eq!(
                serde_json::to_vec(&file.view(&reversed, jump, end, pixels).unwrap()).unwrap(),
                serde_json::to_vec(&wave.view(&reversed, jump, end, pixels).unwrap()).unwrap()
            );
        }
        assert!(
            file.index.blocks.capacity() * size_of::<Extremes>()
                + file.index.full.capacity() * size_of::<Interval>()
                <= INDEX_BYTES
        );
        drop(file);
        // Make the live prefix cross the limit several times with a partial
        // block at the join, then rewind it. The file need not be gigabytes.
        const LIMIT: usize = 128 * 3 * size_of::<Extremes>();
        let mut prefix = Waveform::new(wave.channels()[1..].iter().cloned());
        prefix
            .samples
            .extend_from_slice(&wave.samples[..(batch + 1) * 3]);
        let mut index = WaveIndex::default();
        for limit in [jump, end, jump] {
            let published = index.partial(&path, limit, LIMIT).unwrap();
            index = WaveIndex::default();
            let recording = published.cache_in(&mut index);
            assert!(recording.index.blocks.capacity() * size_of::<Extremes>() <= LIMIT);
            assert!(recording.index.block_rows > BLOCK_ROWS);
            let original = if limit == jump { &prefix } else { &wave };
            let view = serde_json::to_vec(&recording.view(&names, 0., end, 17).unwrap()).unwrap();
            assert_eq!(
                view,
                serde_json::to_vec(&original.view(&names, 0., end, 17).unwrap()).unwrap()
            );
        }
        fs::remove_file(&path).unwrap();

        // Now the final pair falls together in a four-row tail. Only its
        // left limit belongs to the integral, but the view must show both.
        wave.push(end + 1., [0., 0.].into_iter());
        wave.push(end + 2., [2000., 0.].into_iter());
        wave.push(end + 2., [3000., 0.].into_iter());
        stage(&path, &wave).unwrap();
        let file = index.open(&path).unwrap();
        let measured = file
            .measure_with_frequency(&names, 0., end + 2., None)
            .unwrap();
        assert_eq!(measured.channels[0].maximum, Some(2000.));
        let view = file.view(&names, 0., end + 2., 1).unwrap();
        assert_eq!(view.channels[0].maximum, Some(3000.));
        drop(file);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

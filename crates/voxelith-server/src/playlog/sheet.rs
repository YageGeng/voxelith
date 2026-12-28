//! Append the rows of one player to a file that any spreadsheet opens.
use std::{
    fmt, fs,
    io::{self, BufRead as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use bevy::math::DVec3;
use typed_builder::TypedBuilder;
use voxelith_climate::CalendarDate;

/// What a row is about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Event {
    First,
    Stuck,
    Death,
    Day,
    Join,
    Leave,
}

impl Event {
    /// Name the event in the file.
    const fn name(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Stuck => "stuck",
            Self::Death => "death",
            Self::Day => "day",
            Self::Join => "join",
            Self::Leave => "leave",
        }
    }
}

/// When in the world and where something happened.
#[derive(Clone, Copy)]
pub(super) struct Moment {
    pub date: CalendarDate,
    pub pos: DVec3,
}

/// A real instant in UTC, which `Display` writes by the ISO rules.
struct Stamp(u64);

impl From<SystemTime> for Stamp {
    /// Count whole seconds. A clock before 1970 is broken anyway.
    fn from(time: SystemTime) -> Self {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        Self(since.as_secs())
    }
}

impl fmt::Display for Stamp {
    /// Convert days to a Gregorian date, with years that start in March.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.0 / 86_400 + 719_468;
        // Every 400 years have the same number of days.
        let (era, day) = (days / 146_097, days % 146_097);
        let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        let march = (5 * day + 2) / 153;
        let day = day - (153 * march + 2) / 5 + 1;
        let month = if march < 10 { march + 3 } else { march - 9 };
        let year = era * 400 + year + u64::from(month <= 2);
        let [hour, minute, second] =
            [self.0 / 3_600 % 24, self.0 / 60 % 60, self.0 % 60];
        write!(
            f,
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
        )
    }
}

/// The file of one player, with the rows that are not written yet.
#[derive(TypedBuilder)]
pub(super) struct Sheet {
    path: PathBuf,
    #[builder(default)]
    rows: Vec<u8>,
    /// Seconds of play over all sessions.
    #[builder(default)]
    pub online: f64,
}

impl Sheet {
    const HEADER: &str =
        "time,online_seconds,game_date,event,detail,x,y,z,value\n";

    /// How much of the end of a file is enough to go on with it. No row is nearly that long.
    const TAIL: u64 = 1 << 14;

    /// Continue a file. Only its own rows tell how long the player has been online.
    pub(super) fn open(path: PathBuf) -> Self {
        let mut sheet = Self::builder().path(path).build();
        let start = sheet.recall().unwrap_or_else(|err| {
            if err.kind() != io::ErrorKind::NotFound {
                tracing::warn!("cannot read {}: {err}", sheet.path.display());
            }
            Self::HEADER
        });
        sheet.rows.extend(start.bytes());
        sheet
    }

    /// Read the seconds of one line. The header and a row that a crash cut short have none.
    fn seconds(line: &str) -> Option<f64> {
        let mut quoted = false;
        let cells: Vec<_> = line
            .split(|c| {
                quoted ^= c == '"';
                c == ',' && !quoted
            })
            .collect();
        let [_, online, _, _, _, _, _, _, _] = cells[..] else {
            return None;
        };
        online.parse().ok()
    }

    /// Look at the last rows, and tell what the file needs before the next one.
    ///
    /// The seconds only ever grow, so no earlier row can tell more. Only where the end has no
    /// whole row, the search goes on from the beginning.
    fn recall(&mut self) -> io::Result<&'static str> {
        let mut file = io::BufReader::new(fs::File::open(&self.path)?);
        let size = file.get_ref().metadata()?.len();
        if let Some(skipped) = size.checked_sub(Self::TAIL) {
            file.seek(SeekFrom::Start(skipped))?;
            // This row has begun before.
            file.skip_until(b'\n')?;
            let start = self.read_rows(&mut file)?;
            if self.online > 0. {
                return Ok(start);
            }
            file.rewind()?;
        }
        self.read_rows(&mut file)
    }

    /// Go through all rows from here on, and tell what the file needs behind the last one.
    fn read_rows(
        &mut self,
        file: &mut impl io::BufRead,
    ) -> io::Result<&'static str> {
        let mut start = Self::HEADER;
        let mut line = Vec::new();
        while file.read_until(b'\n', &mut line)? > 0 {
            // A crash can cut the last row short, even within a quoted reason, which
            // would swallow all that follows.
            let quotes = line.iter().filter(|&&byte| byte == b'"').count();
            start = match (line.ends_with(b"\n"), quotes % 2) {
                (true, _) => "",
                (false, 0) => "\n",
                (false, _) => "\"\n",
            };
            let text = String::from_utf8_lossy(&line);
            if let Some(online) = Self::seconds(text.trim_end()) {
                self.online = self.online.max(online);
            }
            line.clear();
        }
        Ok(start)
    }

    /// Add one row. An absent value leaves its cell empty.
    pub(super) fn add(
        &mut self,
        event: Event,
        detail: &str,
        value: Option<f64>,
        Moment { date, pos }: Moment,
    ) {
        let now = Stamp::from(SystemTime::now());
        let name = event.name();
        // Reasons are free text, unlike everything that is read back.
        let detail = if detail.contains([',', '"']) {
            format!("\"{}\"", detail.replace('"', "\"\""))
        } else {
            detail.to_owned()
        };
        let value = value
            .map(|value| ((value * 100.).round() / 100.).to_string())
            .unwrap_or_default();
        let CalendarDate {
            year,
            month,
            day,
            hour,
            minute,
        } = date;
        writeln!(
            self.rows,
            "{now},{:.0},{year}-{month:02}-{day:02} {hour:02}:{minute:02},\
             {name},{detail},{:.1},{:.1},{:.1},{value}",
            self.online, pos.x, pos.y, pos.z
        )
        .expect("memory takes every row");
    }

    /// Append the new rows, or keep them for the next save.
    ///
    /// These are a few hundred bytes a minute for the page cache, so no worker is needed.
    pub(super) fn save(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        let file = self
            .path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| self.check_place())
            .and_then(|()| {
                let mut options = fs::File::options();
                options.create(true).append(true).open(&self.path)
            });
        if let Err(err) = file.and_then(|file| self.hand_over(file)) {
            tracing::warn!("cannot write {}: {err}", self.path.display());
        }
    }

    /// Refuse to follow a link, behind which the rows would go into a file outside the world.
    fn check_place(&self) -> io::Result<()> {
        let is_link = |path: &Path| {
            path.symlink_metadata().is_ok_and(|it| it.is_symlink())
        };
        if self.path.ancestors().take(2).any(is_link) {
            return Err(io::Error::other("a link leads out of the world"));
        }
        Ok(())
    }

    /// Write the rows, and forget only what the file has taken.
    fn hand_over(&mut self, mut file: impl io::Write) -> io::Result<()> {
        while !self.rows.is_empty() {
            match file.write(&self.rows) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => drop(self.rows.drain(..count)),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {},
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{mem, time::Duration};

    /// A disk that takes a few bytes at a time and is full after some of them.
    struct SmallDisk {
        text: Vec<u8>,
        room: usize,
    }

    impl io::Write for SmallDisk {
        /// Take what still fits, or fail like a real disk.
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let count = bytes.len().min(7).min(self.room);
            if count == 0 {
                return Err(io::ErrorKind::StorageFull.into());
            }
            self.room -= count;
            self.text.extend(&bytes[..count]);
            Ok(count)
        }

        /// Nothing waits anywhere.
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// The next save goes on where a full disk has stopped the last one.
    #[test]
    fn half_written_rows_are_finished_later() {
        let mut sheet = Sheet::builder().path(PathBuf::new()).build();
        sheet.rows.extend(Sheet::HEADER.bytes());
        let mut disk = SmallDisk {
            text: Vec::new(),
            room: 20,
        };
        assert!(sheet.hand_over(&mut disk).is_err());
        assert_eq!(disk.text.len(), 20);
        disk.room = 1_000;
        sheet.hand_over(&mut disk).unwrap();
        assert_eq!(
            String::from_utf8(mem::take(&mut disk.text)).unwrap(),
            Sheet::HEADER
        );
        sheet.hand_over(&mut disk).unwrap();
        assert!(disk.text.is_empty());
    }

    /// Only whole rows count, and quoted reasons keep their commas.
    #[test]
    fn rows_are_read_whole_or_not_at_all() {
        let row = "2026-12-25T00:00:00Z,900,1-05-01 09:00,stuck,\"a, \"\"b\"\", c\",1,2,3,";
        assert_eq!(Sheet::seconds(row), Some(900.));
        for end in 0..row.len() {
            let part = row.get(..end).unwrap();
            assert_eq!(Sheet::seconds(part), None, "{part}");
        }
        assert_eq!(Sheet::seconds(Sheet::HEADER.trim_end()), None);
    }

    /// Compare with the dates that `date -u` prints, including leap days.
    #[test]
    fn stamps_follow_the_calendar() {
        for (seconds, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_709_251_199, "2024-02-29T23:59:59Z"),
            (1_798_761_599, "2026-12-31T23:59:59Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            let time = UNIX_EPOCH + Duration::from_secs(seconds);
            assert_eq!(Stamp::from(time).to_string(), text);
        }
    }
}
